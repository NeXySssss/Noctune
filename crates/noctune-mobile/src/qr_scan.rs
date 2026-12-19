//! Pure-Rust QR decoder (`rqrr`) and event inbox for Android camera scanning and runtime permissions.

use noctune_cache::{parse_jam_pairing_input, CloudSyncConfig};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrPayload {
    Sync(CloudSyncConfig),
    Jam(String),
}

#[derive(Debug, Clone)]
pub enum PlatformEvent {
    QrScanned(String),
    PermissionResult { permission: String, granted: bool },
    OpenPlayer,
    OpenLyrics,
}

static PLATFORM_EVENTS: LazyLock<Mutex<VecDeque<PlatformEvent>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

pub fn push_platform_event(ev: PlatformEvent) {
    let mut q = PLATFORM_EVENTS.lock();
    if q.len() >= 16 {
        q.pop_front();
    }
    q.push_back(ev);
    crate::runtime::notify_ui();
}

pub fn drain_platform_events() -> Vec<PlatformEvent> {
    PLATFORM_EVENTS.lock().drain(..).collect()
}

/// Classify a decoded QR string into a supported Noctune action (Cloud Sync or Noctune Jam).
pub fn classify_qr_payload(raw: &str) -> Option<QrPayload> {
    let trimmed = raw.trim();
    if let Some(jam) = parse_jam_pairing_input(trimmed) {
        return Some(QrPayload::Jam(jam));
    }
    if let Some(cfg) = CloudSyncConfig::from_pairing_input(trimmed) {
        return Some(QrPayload::Sync(cfg));
    }
    None
}

/// Decode a QR code from a camera grayscale (YUV Y-plane) buffer.
/// Returns the first decoded UTF-8 string (or `None` if no QR code was found).
pub fn decode_qr_grayscale(
    y_plane: &[u8],
    width: usize,
    height: usize,
    row_stride: usize,
) -> Option<String> {
    if width < 32 || height < 32 || row_stride < width {
        return None;
    }
    let needed = row_stride.checked_mul(height.saturating_sub(1))?.checked_add(width)?;
    if y_plane.len() < needed {
        return None;
    }

    let mut img = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        y_plane[y * row_stride + x]
    });
    let grids = img.detect_grids();
    for grid in grids {
        if let Ok((_meta, content)) = grid.decode() {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_cache::CloudSyncBackend;

    fn render_qr_to_luma(payload: &str, scale: usize, quiet: usize) -> (Vec<u8>, usize, usize) {
        let (side, modules) =
            noctune_api::auth::encode_qr_matrix(payload).expect("encode_qr_matrix");
        let total = (side + quiet * 2) * scale;
        let mut buf = vec![255u8; total * total];
        for my in 0..side {
            for mx in 0..side {
                if modules[my * side + mx] {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let py = (my + quiet) * scale + dy;
                            let px = (mx + quiet) * scale + dx;
                            buf[py * total + px] = 0;
                        }
                    }
                }
            }
        }
        (buf, total, total)
    }

    #[test]
    fn decode_qr_grayscale_roundtrips_sync_and_jam_payloads() {
        let sync_cfg = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            auto_sync: true,
            sync_profile: true,
            nostr_sync_key: "noctune-sync-live-test-key-987654".into(),
            ..Default::default()
        };
        let uri = sync_cfg.to_pairing_uri().expect("sync uri");
        let (buf, w, h) = render_qr_to_luma(&uri, 4, 4);
        let decoded = decode_qr_grayscale(&buf, w, h, w).expect("decode sync QR");
        assert_eq!(decoded, uri);
        match classify_qr_payload(&decoded) {
            Some(QrPayload::Sync(parsed)) => {
                assert_eq!(parsed.backend, CloudSyncBackend::Nostr);
                assert_eq!(parsed.nostr_sync_key, sync_cfg.nostr_sync_key);
            }
            other => panic!("expected Sync payload, got {other:?}"),
        }

        let jam_uri = noctune_cache::format_jam_pairing_uri("NOCT-77AB-99CD", "").unwrap();
        let (jbuf, jw, jh) = render_qr_to_luma(&jam_uri, 4, 4);
        let jdecoded = decode_qr_grayscale(&jbuf, jw, jh, jw).expect("decode jam QR");
        assert_eq!(
            classify_qr_payload(&jdecoded),
            Some(QrPayload::Jam("NOCT-77AB-99CD".into()))
        );
    }
}
