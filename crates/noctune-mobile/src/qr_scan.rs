//! Pure-Rust QR decoder (`rqrr`) and event inbox for Android camera scanning and runtime permissions.

use noctune_cache::{parse_jam_pairing_input, CloudSyncConfig};
pub use noctune_connect_proto::{parse_connect_pairing_uri, ConnectPairingUri};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrPayload {
    Sync(CloudSyncConfig),
    Jam(String),
    Connect(ConnectPairingUri),
    YtAuth(String),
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

/// Classify a decoded QR string into a supported Noctune action (Connect, YouTube Auth, Cloud Sync, or Noctune Jam).
pub fn classify_qr_payload(raw: &str) -> Option<QrPayload> {
    let trimmed = raw.trim();
    if noctune_ytmusic::decode_yt_auth_qr_uri(trimmed).is_some() {
        return Some(QrPayload::YtAuth(trimmed.to_string()));
    }
    // Check Connect URI before CloudSyncConfig::from_pairing_input so invalid
    // `noctune-connect://...` strings are never misclassified as legacy Nostr sync keys.
    if trimmed.len() >= "noctune-connect://".len()
        && trimmed
            .get(..18)
            .is_some_and(|p| p.eq_ignore_ascii_case("noctune-connect://"))
    {
        return parse_connect_pairing_uri(trimmed).map(QrPayload::Connect);
    }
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
            sync_yt_auth: true,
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
                assert!(parsed.sync_yt_auth);
            }
            other => panic!("expected Sync payload, got {other:?}"),
        }

        let dav_cfg = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            auto_sync: true,
            sync_profile: true,
            sync_yt_auth: true,
            yt_auth_e2e_key: "NYTK1-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
            webdav_url: "https://app.koofr.net/dav/Koofr".into(),
            webdav_username: "user@example.com".into(),
            webdav_password: "app-password".into(),
            webdav_remote_dir: "NoctuneSync".into(),
            ..Default::default()
        };
        let dav_uri = dav_cfg.to_pairing_uri().expect("dav sync uri");
        let (dbuf, dw, dh) = render_qr_to_luma(&dav_uri, 4, 4);
        let ddecoded = decode_qr_grayscale(&dbuf, dw, dh, dw).expect("decode dav sync QR");
        assert_eq!(ddecoded, dav_uri);
        match classify_qr_payload(&ddecoded) {
            Some(QrPayload::Sync(parsed)) => {
                assert_eq!(parsed.backend, CloudSyncBackend::WebDav);
                assert!(parsed.sync_yt_auth);
                assert_eq!(parsed.yt_auth_e2e_key, dav_cfg.yt_auth_e2e_key);
            }
            other => panic!("expected WebDav Sync payload, got {other:?}"),
        }

        let jam_uri = noctune_cache::format_jam_pairing_uri("NOCT-77AB-99CD", "").unwrap();
        let (jbuf, jw, jh) = render_qr_to_luma(&jam_uri, 4, 4);
        let jdecoded = decode_qr_grayscale(&jbuf, jw, jh, jw).expect("decode jam QR");
        assert_eq!(
            classify_qr_payload(&jdecoded),
            Some(QrPayload::Jam("NOCT-77AB-99CD".into()))
        );
    }

    #[test]
    fn decode_qr_grayscale_roundtrips_connect_v2_payload() {
        let expected: [u8; 32] = core::array::from_fn(|i| i as u8);
        let uri = noctune_connect_proto::encode_connect_pairing_uri(
            &expected,
            "wss://connect.noctune.app/v1/ws",
            "Desktop Linux",
        );
        let (buf, w, h) = render_qr_to_luma(&uri, 4, 4);
        let decoded = decode_qr_grayscale(&buf, w, h, w).expect("decode connect QR");
        assert_eq!(decoded, uri);
        match classify_qr_payload(&decoded) {
            Some(QrPayload::Connect(parsed)) => {
                assert_eq!(*parsed.room_secret, expected);
                assert_eq!(parsed.relay_url, "wss://connect.noctune.app/v1/ws");
                assert_eq!(parsed.host_name, "Desktop Linux");
            }
            other => panic!("expected Connect payload, got {other:?}"),
        }
    }

    #[test]
    fn invalid_connect_uri_is_rejected_and_not_classified_as_sync() {
        // Short secret (not 32 bytes)
        assert!(classify_qr_payload(
            "noctune-connect://v2/pair?r=AAAA&relay=wss%3A%2F%2Fconnect.noctune.app%2Fv1%2Fws"
        )
        .is_none());
        // Unsupported relay scheme
        assert!(classify_qr_payload(
            "noctune-connect://v2/pair?r=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8&relay=ftp%3A%2F%2Fevil.local"
        )
        .is_none());
        // Missing relay
        assert!(classify_qr_payload(
            "noctune-connect://v2/pair?r=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
        )
        .is_none());
        // Wrong version/path
        assert!(classify_qr_payload(
            "noctune-connect://v1/pair?r=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8&relay=wss%3A%2F%2Fconnect.noctune.app"
        )
        .is_none());
    }
}
