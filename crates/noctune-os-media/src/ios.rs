use crate::{MediaEvent, MediaEventReceiver, MediaEventSender, MediaStateSnapshot, PlaybackStatus};
use anyhow::Result;
use parking_lot::RwLock;
use std::ffi::CString;
use std::os::raw::c_char;
use std::time::Instant;
use tokio::sync::{Mutex, mpsc};

static EVENT_TX: RwLock<Option<MediaEventSender>> = RwLock::new(None);

unsafe extern "C" {
    fn noctune_ios_media_init(cb: extern "C" fn(i32, i64));
    fn noctune_ios_media_update(
        status: i32,
        title: *const c_char,
        artist: *const c_char,
        album: *const c_char,
        art_path: *const c_char,
        art_changed: bool,
        duration_secs: f64,
        position_secs: f64,
        playback_speed: f64,
        can_next: bool,
        can_prev: bool,
        is_liked: bool,
    );
    fn noctune_ios_media_seeked(position_secs: f64);
}

extern "C" fn on_ios_media_event(kind: i32, arg: i64) {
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
        8 => MediaEvent::ToggleLike,
        _ => return,
    };
    let _ = tx.send(ev);
}

struct LastPushed {
    snap: MediaStateSnapshot,
    art_path: String,
    at: Instant,
}

/// Native iOS Lock Screen / Control Center / AirPods / Dynamic Island controller
/// (`MPNowPlayingInfoCenter` + `MPRemoteCommandCenter`).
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
            noctune_ios_media_init(on_ios_media_event);
        }
        tracing::info!(
            "Registered iOS MediaPlayer (MPNowPlayingInfoCenter + MPRemoteCommandCenter)"
        );
        Ok((
            Self {
                last: Mutex::new(None),
            },
            rx,
        ))
    }

    pub fn set_menubar_widget_enabled(&self, _enabled: bool) {}

    pub async fn update(&self, next: MediaStateSnapshot) {
        let art_path = next
            .art_url
            .strip_prefix("file://")
            .unwrap_or("")
            .to_string();

        // Hold the async mutex across the blocking FFI call so `self.last` updates
        // and `dispatch_async(main_queue, ...)` submissions stay strictly ordered.
        let mut guard = self.last.lock().await;
        let next_speed = sanitize_playback_speed(next.playback_speed);
        let (should_push, art_changed) = match guard.as_ref() {
            None => (true, true),
            Some(prev) => {
                let art_changed = prev.art_path != art_path;
                let prev_speed = sanitize_playback_speed(prev.snap.playback_speed);
                let meta_changed = prev.snap.status != next.status
                    || prev.snap.track_id != next.track_id
                    || prev.snap.title != next.title
                    || prev.snap.artists != next.artists
                    || prev.snap.album != next.album
                    || art_changed
                    || prev.snap.duration_us != next.duration_us
                    || (prev_speed - next_speed).abs() > 0.01
                    || prev.snap.can_go_next != next.can_go_next
                    || prev.snap.can_go_previous != next.can_go_previous
                    || prev.snap.is_liked != next.is_liked
                    || prev.snap.origin != next.origin;
                if meta_changed {
                    (true, art_changed)
                } else if next.status == PlaybackStatus::Playing {
                    let expected_us = prev.snap.position_us.saturating_add(
                        (prev.at.elapsed().as_secs_f64() * next_speed * 1_000_000.0) as i64,
                    );
                    (next.position_us.abs_diff(expected_us) > 1_500_000, false)
                } else {
                    (next.position_us.abs_diff(prev.snap.position_us) > 500_000, false)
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
        let art_c = to_cstring(&art_path);
        let duration_secs = safe_non_negative_secs(next.duration_us);
        let position_secs = safe_non_negative_secs(next.position_us);
        let can_next = next.can_go_next;
        let can_prev = next.can_go_previous;
        let is_liked = next.is_liked;

        // `noctune_ios_media_update` synchronously reads and decodes cover art from disk;
        // run it on Tokio's blocking pool so async worker threads are never stalled.
        let join_res = tokio::task::spawn_blocking(move || unsafe {
            noctune_ios_media_update(
                status_code,
                title_c.as_ptr(),
                artist_c.as_ptr(),
                album_c.as_ptr(),
                art_c.as_ptr(),
                art_changed,
                duration_secs,
                position_secs,
                next_speed,
                can_next,
                can_prev,
                is_liked,
            );
        })
        .await;
        if let Err(err) = join_res {
            tracing::warn!(error = %err, "iOS media update blocking task failed");
            return;
        }

        *guard = Some(LastPushed {
            snap: next,
            art_path,
            at: Instant::now(),
        });
    }

    pub async fn emit_seeked(&self, position_us: i64) {
        let mut guard = self.last.lock().await;
        let clamped = position_us.max(0);
        let secs = safe_non_negative_secs(clamped);
        unsafe {
            noctune_ios_media_seeked(secs);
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
