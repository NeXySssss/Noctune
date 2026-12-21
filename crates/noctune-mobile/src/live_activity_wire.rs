//! Cross-platform camelCase JSON serializer for iOS `ActivityKit` Live Activities.
//!
//! Enforces strict UTF-8 character bounds and inline thumbnail budget so the encoded
//! `ContentState` payload always stays comfortably under Apple's 4096-byte `ActivityKit` limit.

use noctune_os_media::LiveActivitySnapshot;
use serde::Serialize;

const MAX_TITLE_CHARS: usize = 72;
const MAX_ARTIST_CHARS: usize = 64;
const MAX_NEXT_TRACK_CHARS: usize = 72;
const MAX_LYRIC_CURRENT_CHARS: usize = 96;
const MAX_LYRIC_NEXT_CHARS: usize = 80;
const MAX_BADGE_CHARS: usize = 24;
const MAX_THUMB_B64_BYTES: usize = 2700;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveActivityWirePayload {
    pub active: bool,
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub next_track: String,
    pub is_playing: bool,
    pub is_liked: bool,
    pub duration_secs: f64,
    pub elapsed_secs: f64,
    pub anchor_epoch_secs: f64,
    pub playback_speed: f64,
    pub lyric_current: String,
    pub lyric_next: String,
    pub quality_badge: String,
    pub mode_tag: String,
    pub bpm: u16,
    pub accent_hex: u32,
    pub secondary_hex: u32,
    pub cover_file_name: Option<String>,
    pub cover_thumb_base64: Option<String>,
}

fn clamp_chars(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    if max_chars <= 1 {
        return trimmed.chars().take(max_chars).collect();
    }
    let mut out: String = trimmed.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub fn build_wire_payload(
    snap: &LiveActivitySnapshot,
    cover_file_name: Option<String>,
    cover_thumb_base64: Option<String>,
) -> LiveActivityWirePayload {
    let duration_secs = if snap.duration_secs.is_finite() && snap.duration_secs > 0.0 {
        snap.duration_secs
    } else {
        0.0
    };
    let elapsed_secs = if snap.elapsed_secs.is_finite() && snap.elapsed_secs > 0.0 {
        if duration_secs > 0.0 {
            snap.elapsed_secs.min(duration_secs)
        } else {
            snap.elapsed_secs
        }
    } else {
        0.0
    };
    let playback_speed = if snap.playback_speed.is_finite() {
        snap.playback_speed.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let anchor_epoch_secs = if snap.anchor_epoch_secs.is_finite() && snap.anchor_epoch_secs > 0.0 {
        snap.anchor_epoch_secs
    } else {
        0.0
    };

    let thumb = cover_thumb_base64.filter(|s| !s.is_empty() && s.len() <= MAX_THUMB_B64_BYTES);

    LiveActivityWirePayload {
        active: snap.active,
        track_id: clamp_chars(&snap.track_id, 64),
        title: clamp_chars(&snap.title, MAX_TITLE_CHARS),
        artist: clamp_chars(&snap.artist, MAX_ARTIST_CHARS),
        next_track: clamp_chars(&snap.next_track, MAX_NEXT_TRACK_CHARS),
        is_playing: snap.is_playing,
        is_liked: snap.is_liked,
        duration_secs,
        elapsed_secs,
        anchor_epoch_secs,
        playback_speed,
        lyric_current: clamp_chars(&snap.lyric_current, MAX_LYRIC_CURRENT_CHARS),
        lyric_next: clamp_chars(&snap.lyric_next, MAX_LYRIC_NEXT_CHARS),
        quality_badge: clamp_chars(&snap.quality_badge, MAX_BADGE_CHARS),
        mode_tag: clamp_chars(&snap.mode_tag, MAX_BADGE_CHARS),
        bpm: snap.bpm,
        accent_hex: snap.accent_hex & 0x00FF_FFFF,
        secondary_hex: snap.secondary_hex & 0x00FF_FFFF,
        cover_file_name: cover_file_name.filter(|s| !s.is_empty()),
        cover_thumb_base64: thumb,
    }
}

pub fn encode_live_activity_json(
    snap: &LiveActivitySnapshot,
    cover_file_name: Option<String>,
    cover_thumb_base64: Option<String>,
) -> String {
    let mut payload = build_wire_payload(snap, cover_file_name, cover_thumb_base64);
    let mut json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());
    if json.len() > 3700 && payload.cover_thumb_base64.is_some() {
        payload.cover_thumb_base64 = None;
        json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());
    }
    json
}

#[cfg(test)]
mod tests {
    use super::encode_live_activity_json;
    use noctune_os_media::LiveActivitySnapshot;

    #[test]
    fn wire_payload_uses_camel_case_and_stays_under_activitykit_limit() {
        let long_cyrillic = "Очень длинная русская строка караоке ".repeat(20);
        let snap = LiveActivitySnapshot {
            active: true,
            track_id: "123456".into(),
            title: long_cyrillic.clone(),
            artist: long_cyrillic.clone(),
            next_track: long_cyrillic.clone(),
            is_playing: true,
            is_liked: true,
            duration_secs: 210.0,
            elapsed_secs: 999.0,
            anchor_epoch_secs: f64::NAN,
            playback_speed: 9.0,
            lyric_current: long_cyrillic.clone(),
            lyric_next: long_cyrillic,
            quality_badge: "FLAC 24/96k ultra lossless".into(),
            mode_tag: "DJ · MIX".into(),
            bpm: 132,
            accent_hex: 0xFF_FF6B2C,
            secondary_hex: 0x2A140B,
            cover_path: "/tmp/c.jpg".into(),
            origin: Default::default(),
        };
        let max_thumb = "A".repeat(2600);
        let json = encode_live_activity_json(&snap, None, Some(max_thumb.clone()));
        assert!(json.len() < 3700, "wire payload too large: {} bytes", json.len());
        let val: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(val["trackId"], "123456");
        assert_eq!(val["elapsedSecs"], 210.0);
        assert_eq!(val["anchorEpochSecs"], 0.0);
        assert_eq!(val["playbackSpeed"], 4.0);
        assert_eq!(val["accentHex"], 0xFF6B2C);
        assert_eq!(val["modeTag"], "DJ · MIX");
        assert!(val["nextTrack"].as_str().unwrap().ends_with('…'));
        assert!(val["lyricCurrent"].as_str().unwrap().ends_with('…'));

        // Oversized thumb must be rejected
        let json_over = encode_live_activity_json(&snap, None, Some("A".repeat(3000)));
        let val_over: serde_json::Value = serde_json::from_str(&json_over).expect("valid json");
        assert!(val_over["coverThumbBase64"].is_null());
    }
}
