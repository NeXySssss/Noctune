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
    fn noctune_ios_begin_bg_task();
    fn noctune_ios_end_bg_task();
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

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn noctune_ios_keychain_seal(data: *const u8, len: usize) -> i32;
    fn noctune_ios_keychain_open(out_len: *mut usize, out_status: *mut i32) -> *mut u8;
    fn noctune_ios_keychain_delete() -> i32;
    fn noctune_ios_free_bytes(ptr: *mut u8, len: usize);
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

fn to_cstring_sanitized(s: &str) -> Result<CString, std::ffi::NulError> {
    if !s.as_bytes().contains(&0) {
        CString::new(s)
    } else {
        CString::new(s.replace('\0', ""))
    }
}

fn into_cstring_sanitized(s: String) -> Result<CString, std::ffi::NulError> {
    if !s.as_bytes().contains(&0) {
        CString::new(s)
    } else {
        CString::new(s.replace('\0', ""))
    }
}

fn on_live_activity_update(snap: &LiveActivitySnapshot) {
    let src_c = if !snap.cover_path.is_empty() {
        to_cstring_sanitized(&snap.cover_path).ok()
    } else {
        None
    };
    let tid_c = if src_c.is_some() && !snap.track_id.is_empty() {
        to_cstring_sanitized(&snap.track_id).ok()
    } else {
        None
    };
    let cover_file_name = match (src_c.as_ref(), tid_c.as_ref()) {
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
    };

    let cover_thumb_base64 = if cover_file_name.is_none() {
        src_c.as_ref().and_then(|s| {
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
    if let Ok(json_c) = into_cstring_sanitized(json) {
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

/// Request a short iOS background execution window for audio transitions and Connect handoff.
pub fn begin_bg_task() {
    unsafe {
        noctune_ios_begin_bg_task();
    }
}

/// End the active iOS background execution window once the app returns to foreground.
pub fn end_bg_task() {
    unsafe {
        noctune_ios_end_bg_task();
    }
}

pub fn open_url(url: &str) -> bool {
    let Ok(cstr) = to_cstring_sanitized(url) else {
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

/// Cached `UNUserNotificationCenter` authorization state distinguishing `NotDetermined` from `Denied`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationPermissionStatus {
    /// Status has not been queried yet (`-2`).
    Unknown,
    /// User explicitly denied notification permission (`-1`).
    Denied,
    /// User has not yet been prompted for notification permission (`0`).
    NotDetermined,
    /// User granted notification permission (`1`).
    Authorized,
}

impl NotificationPermissionStatus {
    /// Convert to legacy `Option<bool>` where `Unknown` maps to `None`, `Authorized` to
    /// `Some(true)`, and both `NotDetermined` and `Denied` to `Some(false)`.
    pub const fn as_granted_opt(self) -> Option<bool> {
        match self {
            Self::Authorized => Some(true),
            Self::NotDetermined | Self::Denied => Some(false),
            Self::Unknown => None,
        }
    }
}

/// Read the last cached `UNUserNotificationCenter` authorization state without issuing a new
/// async query, preserving the distinction between `NotDetermined` and `Denied`.
pub fn cached_notification_permission_status() -> NotificationPermissionStatus {
    match NOTIF_STATUS.load(Ordering::Acquire) {
        1 => NotificationPermissionStatus::Authorized,
        0 => NotificationPermissionStatus::NotDetermined,
        -1 => NotificationPermissionStatus::Denied,
        _ => NotificationPermissionStatus::Unknown,
    }
}

/// Trigger an async refresh of `UNUserNotificationCenter` authorization status and return the
/// last known cached [`NotificationPermissionStatus`].
pub fn refresh_notification_permission_status() -> NotificationPermissionStatus {
    unsafe {
        noctune_ios_refresh_notification_permission(on_ios_notif_status_refreshed);
    }
    cached_notification_permission_status()
}

/// Read the last cached `UNUserNotificationCenter` authorization state without issuing a new async query.
pub fn cached_notification_permission() -> Option<bool> {
    cached_notification_permission_status().as_granted_opt()
}

/// Trigger an async refresh of `UNUserNotificationCenter` authorization status and return the
/// last known cached state (`Some(true)` if authorized, `Some(false)` if not yet/denied).
pub fn refresh_notification_permission() -> Option<bool> {
    refresh_notification_permission_status().as_granted_opt()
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

const IOS_KEYCHAIN_MARKER: &[u8] = b"NCTN_IOS_KEYCHAIN\x01";
static KEYCHAIN_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Hardware/OS-protected Keychain vault cipher for Noctune Connect v2 on iOS.
///
/// Stores the secret blob directly in the iOS Keychain under
/// `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` and writes only a non-secret
/// sentinel marker (`NCTN_IOS_KEYCHAIN\x01`) to `connect_secrets.json`.
#[derive(Debug, Default, Clone, Copy)]
pub struct IosVaultCipher;

/// Register [`IosVaultCipher`] with `noctune_cache::set_connect_vault_hooks`.
/// Call at startup before `PlayerCore::start()`.
pub fn init_connect_vault_hook() {
    noctune_cache::set_connect_vault_hooks(std::sync::Arc::new(IosVaultCipher));
}

impl noctune_cache::ConnectVaultCipher for IosVaultCipher {
    fn seal(&self, plaintext: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.seal_bytes(plaintext)
    }

    fn open(&self, ciphertext: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.open_bytes(ciphertext)
    }
}

impl IosVaultCipher {
    pub fn seal_bytes(&self, plaintext: &[u8]) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(!plaintext.is_empty(), "Cannot seal empty secret vault");
        let _guard = KEYCHAIN_LOCK.lock();
        let status = unsafe { noctune_ios_keychain_seal(plaintext.as_ptr(), plaintext.len()) };
        anyhow::ensure!(
            status == 0,
            "iOS Keychain seal failed with OSStatus {status}"
        );
        Ok(IOS_KEYCHAIN_MARKER.to_vec())
    }

    pub fn open_bytes(&self, ciphertext: &[u8]) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            ciphertext == IOS_KEYCHAIN_MARKER,
            "Unrecognized iOS Keychain vault marker"
        );
        let _guard = KEYCHAIN_LOCK.lock();
        let mut out_len: usize = 0;
        let mut status: i32 = 0;
        let ptr = unsafe { noctune_ios_keychain_open(&mut out_len, &mut status) };
        if ptr.is_null() {
            anyhow::bail!("iOS Keychain open failed with OSStatus {status}");
        }
        if out_len == 0 {
            unsafe {
                noctune_ios_free_bytes(ptr, 0);
            }
            anyhow::bail!("iOS Keychain returned empty secret item");
        }
        // SAFETY: `noctune_ios_keychain_open` allocated `out_len` readable bytes on success.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, out_len) }.to_vec();
        unsafe {
            noctune_ios_free_bytes(ptr, out_len);
        }
        Ok(bytes)
    }

    pub fn delete_keychain_item(&self) -> anyhow::Result<()> {
        let _guard = KEYCHAIN_LOCK.lock();
        let status = unsafe { noctune_ios_keychain_delete() };
        anyhow::ensure!(
            status == 0,
            "iOS Keychain delete failed with OSStatus {status}"
        );
        Ok(())
    }
}
