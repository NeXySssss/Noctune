use crate::{MediaEvent, MediaEventReceiver, MediaEventSender, MediaStateSnapshot, PlaybackStatus};
use anyhow::Result;
use parking_lot::{Mutex, RwLock};
use std::ffi::CString;
use std::os::raw::c_char;
use std::time::Instant;
use tokio::sync::mpsc;

static EVENT_TX: RwLock<Option<MediaEventSender>> = RwLock::new(None);

unsafe extern "C" {
    fn noctune_macos_media_init(cb: extern "C" fn(i32, i64));
    fn noctune_macos_media_update(
        status: i32,
        title: *const c_char,
        artist: *const c_char,
        album: *const c_char,
        art_path: *const c_char,
        duration_secs: f64,
        position_secs: f64,
        volume: f64,
        can_next: bool,
        can_prev: bool,
        is_liked: bool,
    );
    fn noctune_macos_media_seeked(position_secs: f64);
    fn noctune_macos_media_set_menubar_visible(visible: bool);
}

extern "C" fn on_macos_media_event(kind: i32, arg: i64) {
    let Some(tx) = EVENT_TX.read().clone() else {
        return;
    };
    let ev = match kind {
        1 => MediaEvent::Play,
        2 => MediaEvent::Pause,
        3 => MediaEvent::PlayPause,
        4 => MediaEvent::Stop,
        5 => MediaEvent::Next,
        6 => MediaEvent::Previous,
        7 => MediaEvent::SetPositionUs(arg.max(0)),
        8 => MediaEvent::SetVolume((arg.clamp(0, 1000) as f64) / 1000.0),
        9 => MediaEvent::ToggleLike,
        10 => MediaEvent::Raise,
        11 => MediaEvent::Quit,
        _ => return,
    };
    let _ = tx.send(ev);
}

struct LastPushed {
    snap: MediaStateSnapshot,
    at: Instant,
}

/// Native macOS MediaPlayer + Menu Bar Mini-Player controller
/// (`MPNowPlayingInfoCenter` + `MPRemoteCommandCenter` + `NSStatusItem` + `NSPopover`).
pub struct OsMediaController {
    last: Mutex<Option<LastPushed>>,
}

impl OsMediaController {
    pub async fn start(
        _bus_suffix: Option<&str>,
        _enable_tray: bool,
    ) -> Result<(Self, MediaEventReceiver)> {
        let (tx, rx) = mpsc::unbounded_channel();
        *EVENT_TX.write() = Some(tx);
        unsafe {
            noctune_macos_media_init(on_macos_media_event);
        }
        tracing::info!(
            "Registered macOS MediaPlayer + Menu Bar Widget (NSStatusItem + NSPopover + MPNowPlayingInfoCenter)"
        );
        Ok((
            Self {
                last: Mutex::new(None),
            },
            rx,
        ))
    }

    pub fn set_menubar_widget_enabled(&self, enabled: bool) {
        unsafe {
            noctune_macos_media_set_menubar_visible(enabled);
        }
    }

    pub async fn update(&self, next: MediaStateSnapshot) {
        // Hold the mutex across the FFI call so `self.last` updates and
        // `dispatch_async(main_queue, ...)` submissions stay strictly ordered.
        let mut guard = self.last.lock();
        let next_speed = sanitize_playback_speed(next.playback_speed);
        let next_volume = sanitize_volume(next.volume);
        let should_push = match guard.as_ref() {
            None => true,
            Some(prev) => {
                let prev_speed = sanitize_playback_speed(prev.snap.playback_speed);
                let prev_volume = sanitize_volume(prev.snap.volume);
                let meta_changed = prev.snap.status != next.status
                    || prev.snap.track_id != next.track_id
                    || prev.snap.title != next.title
                    || prev.snap.artists != next.artists
                    || prev.snap.album != next.album
                    || prev.snap.art_url != next.art_url
                    || prev.snap.duration_us != next.duration_us
                    || (prev_speed - next_speed).abs() > 0.01
                    || prev.snap.can_go_next != next.can_go_next
                    || prev.snap.can_go_previous != next.can_go_previous
                    || prev.snap.is_liked != next.is_liked
                    || prev.snap.origin != next.origin
                    || (prev_volume - next_volume).abs() > 0.01;
                if meta_changed {
                    true
                } else if next.status == PlaybackStatus::Playing {
                    let expected_us = prev.snap.position_us.saturating_add(
                        (prev.at.elapsed().as_secs_f64() * next_speed * 1_000_000.0) as i64,
                    );
                    next.position_us.abs_diff(expected_us) > 1_500_000
                } else {
                    next.position_us.abs_diff(prev.snap.position_us) > 500_000
                }
            }
        };

        if !should_push {
            return;
        }

        let status_code = match next.status {
            PlaybackStatus::Stopped => 0,
            PlaybackStatus::Playing => 1,
            PlaybackStatus::Paused => 2,
        };
        let title_c = to_cstring(&next.title);
        let artist_c = to_cstring(&next.artists.join(", "));
        let album_display = if next.origin.is_youtube() {
            let trimmed = next.album.trim();
            if trimmed.is_empty() {
                next.origin.badge_str().to_string()
            } else {
                format!("{trimmed} · {}", next.origin.badge_str())
            }
        } else {
            next.album.clone()
        };
        let album_c = to_cstring(&album_display);
        let art_path = next.art_url.strip_prefix("file://").unwrap_or("");
        let art_c = to_cstring(art_path);
        let has_track = next.status != PlaybackStatus::Stopped && !next.title.is_empty();
        let can_next = has_track && next.can_go_next;
        let can_prev = has_track && next.can_go_previous;

        unsafe {
            noctune_macos_media_update(
                status_code,
                title_c.as_ptr(),
                artist_c.as_ptr(),
                album_c.as_ptr(),
                art_c.as_ptr(),
                safe_non_negative_secs(next.duration_us),
                safe_non_negative_secs(next.position_us),
                next_volume,
                can_next,
                can_prev,
                next.is_liked,
            );
        }

        *guard = Some(LastPushed {
            snap: next,
            at: Instant::now(),
        });
    }

    pub async fn emit_seeked(&self, position_us: i64) {
        let mut guard = self.last.lock();
        let clamped = position_us.max(0);
        let secs = safe_non_negative_secs(clamped);
        unsafe {
            noctune_macos_media_seeked(secs);
        }
        if let Some(ref mut prev) = *guard {
            prev.snap.position_us = clamped;
            prev.at = Instant::now();
        }
    }
}

fn sanitize_playback_speed(speed: f64) -> f64 {
    if speed.is_finite() && speed > 0.05 && speed <= 4.0 {
        speed
    } else {
        1.0
    }
}

fn sanitize_volume(volume: f64) -> f64 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn safe_non_negative_secs(us: i64) -> f64 {
    let secs = (us.max(0) as f64) / 1_000_000.0;
    if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        0.0
    }
}

fn to_cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}
