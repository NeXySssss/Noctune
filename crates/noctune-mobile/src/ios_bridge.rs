//! Native iOS platform bridge (`UIKit`, `AVFoundation`, `UserNotifications`).
//!
//! Provides:
//! - Hardware QR scanner modal (`AVCaptureSession` + `AVCaptureMetadataOutput`) for Sync & Jam
//! - Runtime camera & notification permission checks, prompts, and iOS Settings deep-links
//! - `UIPasteboard` clipboard read and `UIApplication.openURL`
//! - `UIApplicationDidReceiveMemoryWarningNotification` -> `runtime::trim_memory(80)`

#![cfg(target_os = "ios")]

use crate::live_activity_wire::encode_live_activity_json;
use crate::qr_scan::{classify_qr_payload, push_platform_event, PlatformEvent};
use noctune_os_media::{mobile_bridge, LiveActivitySnapshot, MobileCommand};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::atomic::{AtomicI8, Ordering};

/// Cached `UNUserNotificationCenter` status: `-2` unknown, `-1` denied, `0` not determined, `1` granted.
static NOTIF_STATUS: AtomicI8 = AtomicI8::new(-2);

unsafe extern "C" {
    fn noctune_ios_open_url(url: *const c_char);
    fn noctune_ios_open_app_settings(notifications_only: bool);
    fn noctune_ios_read_clipboard() -> *mut c_char;
    fn noctune_ios_free_string(ptr: *mut c_char);
    fn noctune_ios_camera_permission_status() -> i32;
    fn noctune_ios_request_camera_permission(
        cb: extern "C" fn(*const c_char, bool),
        open_settings_if_denied: bool,
    );
    fn noctune_ios_refresh_notification_permission(cb: extern "C" fn(i32));
    fn noctune_ios_request_notification_permission(
        cb: extern "C" fn(*const c_char, bool),
        open_settings_if_denied: bool,
    );
    fn noctune_ios_register_memory_warning(cb: extern "C" fn());
    fn noctune_ios_open_qr_scanner(
        validate_cb: extern "C" fn(*const c_char) -> bool,
        scanned_cb: extern "C" fn(*const c_char),
        perm_cb: extern "C" fn(*const c_char, bool),
    ) -> bool;
    fn noctune_ios_live_activity_init(cb: extern "C" fn(i32));
    fn noctune_ios_live_activity_is_available() -> bool;
    fn noctune_ios_live_activity_update(json_utf8: *const c_char);
    fn noctune_ios_live_activity_end(immediate: bool);
    fn noctune_ios_live_activity_prepare_cover(
        src_path: *const c_char,
        track_id: *const c_char,
    ) -> *mut c_char;
    fn noctune_ios_live_activity_encode_cover_thumb(src_path: *const c_char) -> *mut c_char;
}

extern "C" fn on_ios_permission_result(perm: *const c_char, granted: bool) {
    if perm.is_null() {
        return;
    }
    let name = unsafe { CStr::from_ptr(perm) }
        .to_string_lossy()
        .into_owned();
    if name == "notifications" {
        NOTIF_STATUS.store(if granted { 1 } else { -1 }, Ordering::Release);
    }
    push_platform_event(PlatformEvent::PermissionResult {
        permission: name,
        granted,
    });
}

extern "C" fn on_ios_notif_status_refreshed(status: i32) {
    let clamped = status.clamp(-1, 1) as i8;
    let prev = NOTIF_STATUS.swap(clamped, Ordering::AcqRel);
    if prev != clamped {
        crate::runtime::notify_ui();
    }
}

extern "C" fn on_ios_validate_qr(payload: *const c_char) -> bool {
    if payload.is_null() {
        return false;
    }
    let Ok(raw) = unsafe { CStr::from_ptr(payload) }.to_str() else {
        return false;
    };
    classify_qr_payload(raw).is_some()
}

extern "C" fn on_ios_scanned_qr(payload: *const c_char) {
    if payload.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(payload) }
        .to_string_lossy()
        .into_owned();
    if !text.trim().is_empty() {
        push_platform_event(PlatformEvent::QrScanned(text));
    }
}

extern "C" fn on_ios_memory_warning() {
    crate::runtime::trim_memory(80);
}

extern "C" fn on_ios_live_activity_action(action: i32) {
    match action {
        1 => {
            mobile_bridge::send_command(MobileCommand::PlayPause);
        }
        2 => {
            mobile_bridge::send_command(MobileCommand::Next);
        }
        3 => {
            mobile_bridge::send_command(MobileCommand::Previous);
        }
        4 => {
            mobile_bridge::send_command(MobileCommand::ToggleLike);
        }
        5 => {
            push_platform_event(PlatformEvent::OpenPlayer);
        }
        6 => {
            push_platform_event(PlatformEvent::OpenLyrics);
        }
        _ => {}
    }
}

fn on_live_activity_update(snap: &LiveActivitySnapshot) {
    let cover_file_name = if !snap.cover_path.is_empty() && !snap.track_id.is_empty() {
        let src_c = CString::new(snap.cover_path.replace('\0', "")).ok();
        let tid_c = CString::new(snap.track_id.replace('\0', "")).ok();
        match (src_c, tid_c) {
            (Some(s), Some(t)) => {
                let ptr = unsafe { noctune_ios_live_activity_prepare_cover(s.as_ptr(), t.as_ptr()) };
                if ptr.is_null() {
                    None
                } else {
                    let name = unsafe { CStr::from_ptr(ptr) }
                        .to_string_lossy()
                        .into_owned();
                    unsafe {
                        noctune_ios_free_string(ptr);
                    }
                    (!name.is_empty()).then_some(name)
                }
            }
            _ => None,
        }
    } else {
        None
    };

    let cover_thumb_base64 = if cover_file_name.is_none() && !snap.cover_path.is_empty() {
        CString::new(snap.cover_path.replace('\0', "")).ok().and_then(|s| {
            let ptr = unsafe { noctune_ios_live_activity_encode_cover_thumb(s.as_ptr()) };
            if ptr.is_null() {
                None
            } else {
                let b64 = unsafe { CStr::from_ptr(ptr) }
                    .to_string_lossy()
                    .into_owned();
                unsafe {
                    noctune_ios_free_string(ptr);
                }
                (!b64.is_empty()).then_some(b64)
            }
        })
    } else {
        None
    };

    let json = encode_live_activity_json(snap, cover_file_name, cover_thumb_base64);
    if let Ok(json_c) = CString::new(json.replace('\0', "")) {
        unsafe {
            noctune_ios_live_activity_update(json_c.as_ptr());
        }
    }
}

fn on_live_activity_end(immediate: bool) {
    unsafe {
        noctune_ios_live_activity_end(immediate);
    }
}

/// Wire iOS Live Activities & Dynamic Island hooks into `noctune_os_media::mobile_bridge`.
pub fn init_live_activity_bridge() {
    unsafe {
        noctune_ios_live_activity_init(on_ios_live_activity_action);
    }
    mobile_bridge::set_live_activity_hooks(on_live_activity_update, on_live_activity_end);
}

/// Returns `true` when `NoctuneLiveActivityHost.framework` is bundled and `ActivityKit` allows Live Activities.
pub fn is_live_activity_available() -> bool {
    unsafe { noctune_ios_live_activity_is_available() }
}

/// Register the `UIApplicationDidReceiveMemoryWarningNotification` observer once at startup.
pub fn init_memory_warning_hook() {
    unsafe {
        noctune_ios_register_memory_warning(on_ios_memory_warning);
    }
}

pub fn open_url(url: &str) -> bool {
    let Ok(cstr) = CString::new(url.replace('\0', "")) else {
        return false;
    };
    unsafe {
        noctune_ios_open_url(cstr.as_ptr());
    }
    true
}

pub fn open_app_settings(notifications_only: bool) {
    unsafe {
        noctune_ios_open_app_settings(notifications_only);
    }
}

pub fn read_clipboard_text() -> Option<String> {
    let ptr = unsafe { noctune_ios_read_clipboard() };
    if ptr.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .trim()
        .to_owned();
    unsafe {
        noctune_ios_free_string(ptr);
    }
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn camera_permission_granted() -> bool {
    unsafe { noctune_ios_camera_permission_status() == 1 }
}

pub fn request_camera_permission(open_settings_if_denied: bool) {
    unsafe {
        noctune_ios_request_camera_permission(on_ios_permission_result, open_settings_if_denied);
    }
}

/// Read the last cached `UNUserNotificationCenter` authorization state without issuing a new async query.
pub fn cached_notification_permission() -> Option<bool> {
    match NOTIF_STATUS.load(Ordering::Acquire) {
        1 => Some(true),
        0 | -1 => Some(false),
        _ => None,
    }
}

/// Trigger an async refresh of `UNUserNotificationCenter` authorization status and return the
/// last known cached state (`Some(true)` if authorized, `Some(false)` if not yet/denied).
pub fn refresh_notification_permission() -> Option<bool> {
    unsafe {
        noctune_ios_refresh_notification_permission(on_ios_notif_status_refreshed);
    }
    cached_notification_permission()
}

pub fn request_notification_permission(open_settings_if_denied: bool) {
    unsafe {
        noctune_ios_request_notification_permission(
            on_ios_permission_result,
            open_settings_if_denied,
        );
    }
}

pub fn open_qr_scanner() -> bool {
    unsafe {
        noctune_ios_open_qr_scanner(
            on_ios_validate_qr,
            on_ios_scanned_qr,
            on_ios_permission_result,
        )
    }
}
