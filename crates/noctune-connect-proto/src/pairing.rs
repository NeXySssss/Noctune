use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use k256::elliptic_curve::rand_core::Rng;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{DeviceCert, GroupKey, RoomIdentity, RoomManifest};
use crate::url::normalize_relay_http_url;
use crate::{ProtoError, Result};

const PAIRING_URI_PREFIX: &str = "noctune-connect://v2/pair?";

#[derive(Clone, PartialEq, Eq)]
pub struct ConnectPairingUri {
    pub room_secret: Zeroizing<[u8; 32]>,
    pub relay_url: String,
    pub host_name: String,
}

impl std::fmt::Debug for ConnectPairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectPairingUri")
            .field("relay_url", &self.relay_url)
            .field("host_name", &self.host_name)
            .finish_non_exhaustive()
    }
}

fn pct_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn pct_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' => {
                let hi = *bytes.get(i + 1)?;
                let lo = *bytes.get(i + 2)?;
                let hex_pair = [hi, lo];
                let s = std::str::from_utf8(&hex_pair).ok()?;
                let val = u8::from_str_radix(s, 16).ok()?;
                out.push(val);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Encode a `noctune-connect://v2/pair?...` URI carrying the full 256-bit `room_secret`.
pub fn encode_connect_pairing_uri(
    room_secret: &[u8; 32],
    relay_url: &str,
    host_name: &str,
) -> String {
    let r = URL_SAFE_NO_PAD.encode(room_secret);
    let relay = pct_encode(relay_url.trim());
    let name = pct_encode(host_name.trim());
    format!("{PAIRING_URI_PREFIX}r={r}&relay={relay}&n={name}")
}

/// Parse and validate a `noctune-connect://v2/pair?...` URI.
pub fn parse_connect_pairing_uri(raw: &str) -> Option<ConnectPairingUri> {
    let trimmed = raw.trim();
    let query = trimmed.strip_prefix(PAIRING_URI_PREFIX)?;

    let mut r_val: Option<String> = None;
    let mut relay_val: Option<String> = None;
    let mut name_val: Option<String> = None;

    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=')?;
        match k {
            "r" => r_val = Some(v.to_string()),
            "relay" => relay_val = pct_decode(v),
            "n" => name_val = pct_decode(v),
            _ => {}
        }
    }

    let secret_raw = URL_SAFE_NO_PAD.decode(r_val?.trim()).ok()?;
    let secret_arr: [u8; 32] = secret_raw.try_into().ok()?;

    let relay_url = relay_val?;
    if relay_url.chars().any(|c| c.is_whitespace() || c.is_control())
        || relay_url.contains(['#', '@'])
    {
        return None;
    }
    let relay_base = relay_url.split_once('?').map_or(relay_url.as_str(), |(b, _)| b);
    if normalize_relay_http_url(relay_base).is_err() {
        return None;
    }

    let host_name = name_val
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Noctune".to_string());

    Some(ConnectPairingUri {
        room_secret: Zeroizing::new(secret_arr),
        relay_url,
        host_name,
    })
}

/// Encrypted pairing payload delivered from Host A to Joiner B at the end of SPAKE2.
#[derive(Clone)]
pub struct PairingBundle {
    pub room_secret: Zeroizing<[u8; 32]>,
    pub group_key: GroupKey,
    pub relay_url: String,
    pub cert: DeviceCert,
    pub manifest: RoomManifest,
}

impl std::fmt::Debug for PairingBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingBundle")
            .field("key_epoch", &self.group_key.key_epoch)
            .field("relay_url", &self.relay_url)
            .field("cert", &self.cert)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct PairingBundleWire {
    room_secret_hex: String,
    key_epoch: u32,
    group_key_hex: String,
    relay_url: String,
    cert: DeviceCert,
    manifest: RoomManifest,
}

impl Drop for PairingBundleWire {
    fn drop(&mut self) {
        self.room_secret_hex.zeroize();
        self.group_key_hex.zeroize();
    }
}

impl PairingBundle {
    /// Seal `PairingBundle` using `XChaCha20-Poly1305(Ke, nonce_24, aad = TT)`.
    pub fn seal(&self, ke: &[u8; 32], transcript: &[u8; 32]) -> Result<([u8; 24], Vec<u8>)> {
        let wire = PairingBundleWire {
            room_secret_hex: hex::encode(*self.room_secret),
            key_epoch: self.group_key.key_epoch,
            group_key_hex: hex::encode(*self.group_key.key),
            relay_url: self.relay_url.clone(),
            cert: self.cert.clone(),
            manifest: self.manifest.clone(),
        };
        let plaintext = Zeroizing::new(serde_json::to_vec(&wire)?);
        let mut nonce = [0u8; 24];
        crate::crypto::os_rng().fill_bytes(&mut nonce);

        let cipher = XChaCha20Poly1305::new(ke.into());
        let ct = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &plaintext,
                    aad: transcript,
                },
            )
            .map_err(|_| ProtoError::Crypto("PairingBundle AEAD seal failed"))?;
        Ok((nonce, ct))
    }

    /// Decrypt and validate `PairingBundle` using `XChaCha20-Poly1305(Ke, nonce_24, aad = TT)`.
    pub fn open(
        ke: &[u8; 32],
        transcript: &[u8; 32],
        nonce: &[u8; 24],
        ciphertext: &[u8],
    ) -> Result<Self> {
        let cipher = XChaCha20Poly1305::new(ke.into());
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::from(*nonce),
                    Payload {
                        msg: ciphertext,
                        aad: transcript,
                    },
                )
                .map_err(|_| ProtoError::Crypto("PairingBundle AEAD open failed"))?,
        );
        let mut wire: PairingBundleWire = serde_json::from_slice(&plaintext)?;

        let rs_bytes = Zeroizing::new(
            hex::decode(wire.room_secret_hex.trim())
                .map_err(|e| ProtoError::Hex(e.to_string()))?,
        );
        let rs_len = rs_bytes.len();
        let rs_arr: [u8; 32] = rs_bytes
            .as_slice()
            .try_into()
            .map_err(|_| ProtoError::InvalidKeyLength {
                expected: 32,
                actual: rs_len,
            })?;

        let gk_bytes = Zeroizing::new(
            hex::decode(wire.group_key_hex.trim()).map_err(|e| ProtoError::Hex(e.to_string()))?,
        );
        let gk_len = gk_bytes.len();
        let gk_arr: [u8; 32] = gk_bytes
            .as_slice()
            .try_into()
            .map_err(|_| ProtoError::InvalidKeyLength {
                expected: 32,
                actual: gk_len,
            })?;

        normalize_relay_http_url(&wire.relay_url)?;
        wire.cert.verify()?;
        wire.manifest.verify()?;

        if wire.cert.room_id != wire.manifest.room_id {
            return Err(ProtoError::Validation(
                "PairingBundle cert room_id does not match manifest room_id".to_string(),
            ));
        }

        let room_secret = Zeroizing::new(rs_arr);
        let derived_room_id = RoomIdentity::from_secret(*room_secret)?.room_id();
        if derived_room_id != wire.manifest.room_id {
            return Err(ProtoError::Validation(
                "PairingBundle room_secret does not match manifest room_id".to_string(),
            ));
        }

        if wire.key_epoch < wire.manifest.min_key_epoch {
            return Err(ProtoError::Validation(format!(
                "PairingBundle key_epoch {} is below manifest min_key_epoch {}",
                wire.key_epoch, wire.manifest.min_key_epoch
            )));
        }

        Ok(Self {
            room_secret,
            group_key: GroupKey::from_bytes(wire.key_epoch, gk_arr),
            relay_url: std::mem::take(&mut wire.relay_url),
            cert: wire.cert.clone(),
            manifest: wire.manifest.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{DeviceIdentity, TrustedDeviceEntry};
    use crate::wire::DeviceKind;

    #[test]
    fn pairing_uri_roundtrip_preserves_256_bit_secret_and_utf8_name() {
        let room = RoomIdentity::generate().unwrap();
        let uri = encode_connect_pairing_uri(
            room.room_secret(),
            "wss://connect.noctune.app/v1/ws",
            "Студия MacBook Pro",
        );
        assert!(uri.starts_with("noctune-connect://v2/pair?"));

        let parsed = parse_connect_pairing_uri(&uri).unwrap();
        assert_eq!(*parsed.room_secret, *room.room_secret());
        assert_eq!(parsed.relay_url, "wss://connect.noctune.app/v1/ws");
        assert_eq!(parsed.host_name, "Студия MacBook Pro");
    }

    #[test]
    fn pairing_uri_rejects_bad_scheme_or_short_secret() {
        assert!(parse_connect_pairing_uri("https://example.com/pair").is_none());
        assert!(
            parse_connect_pairing_uri("noctune-connect://v2/pair?r=AQID&relay=wss://a.b").is_none()
        );
        assert!(
            parse_connect_pairing_uri(
                "noctune-connect://v2/pair?r=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&relay=ftp://bad"
            )
            .is_none()
        );
    }

    #[test]
    fn pairing_bundle_seal_open_roundtrip() {
        let room = RoomIdentity::generate().unwrap();
        let joiner = DeviceIdentity::generate().unwrap();
        let cert = room.sign_device_cert(joiner.device_pk, 1000).unwrap();
        let manifest = RoomManifest::new_signed(
            &room,
            vec![TrustedDeviceEntry {
                device_pk: joiner.device_pk,
                device_name: "Joiner".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert.clone(),
                added_at_ms: 1000,
            }],
            1000,
        )
        .unwrap();

        let bundle = PairingBundle {
            room_secret: Zeroizing::new(*room.room_secret()),
            group_key: room.initial_group_key().unwrap(),
            relay_url: "wss://relay.example.com/v1/ws".to_string(),
            cert,
            manifest,
        };

        let ke = [0x55u8; 32];
        let tt = [0xAAu8; 32];
        let (nonce, ct) = bundle.seal(&ke, &tt).unwrap();
        let opened = PairingBundle::open(&ke, &tt, &nonce, &ct).unwrap();
        assert_eq!(*opened.room_secret, *bundle.room_secret);
        assert_eq!(opened.group_key.key_epoch, bundle.group_key.key_epoch);
        assert_eq!(*opened.group_key.key, *bundle.group_key.key);
        assert_eq!(opened.relay_url, bundle.relay_url);

        // Wrong transcript fails AEAD
        let bad_tt = [0xABu8; 32];
        assert!(PairingBundle::open(&ke, &bad_tt, &nonce, &ct).is_err());
    }

    #[test]
    fn pairing_bundle_open_rejects_mismatched_room_epoch_and_relay_url() {
        let room = RoomIdentity::generate().unwrap();
        let other_room = RoomIdentity::generate().unwrap();
        let joiner = DeviceIdentity::generate().unwrap();
        let cert = room.sign_device_cert(joiner.device_pk, 1000).unwrap();
        let other_cert = other_room.sign_device_cert(joiner.device_pk, 1000).unwrap();
        let make_manifest = |r: &RoomIdentity, c: &DeviceCert, min_epoch: u32| {
            let mut m = RoomManifest::new_signed(
                r,
                vec![TrustedDeviceEntry {
                    device_pk: joiner.device_pk,
                    device_name: "Joiner".to_string(),
                    device_kind: DeviceKind::Desktop,
                    cert: c.clone(),
                    added_at_ms: 1000,
                }],
                1000,
            )
            .unwrap();
            m.min_key_epoch = min_epoch;
            r.sign_manifest(&mut m).unwrap();
            m
        };
        let manifest = make_manifest(&room, &cert, 1);
        let manifest_epoch2 = make_manifest(&room, &cert, 2);

        let ke = [0x55u8; 32];
        let tt = [0xAAu8; 32];

        // 1. cert.room_id != manifest.room_id
        let bad_cert_bundle = PairingBundle {
            room_secret: Zeroizing::new(*room.room_secret()),
            group_key: room.initial_group_key().unwrap(),
            relay_url: "wss://relay.example.com/v1/ws".to_string(),
            cert: other_cert,
            manifest: manifest.clone(),
        };
        let (n, ct) = bad_cert_bundle.seal(&ke, &tt).unwrap();
        assert!(PairingBundle::open(&ke, &tt, &n, &ct).is_err());

        // 2. room_secret does not derive manifest.room_id
        let bad_secret_bundle = PairingBundle {
            room_secret: Zeroizing::new(*other_room.room_secret()),
            group_key: room.initial_group_key().unwrap(),
            relay_url: "wss://relay.example.com/v1/ws".to_string(),
            cert: cert.clone(),
            manifest: manifest.clone(),
        };
        let (n, ct) = bad_secret_bundle.seal(&ke, &tt).unwrap();
        assert!(PairingBundle::open(&ke, &tt, &n, &ct).is_err());

        // 3. key_epoch < manifest.min_key_epoch
        let stale_epoch_bundle = PairingBundle {
            room_secret: Zeroizing::new(*room.room_secret()),
            group_key: room.initial_group_key().unwrap(),
            relay_url: "wss://relay.example.com/v1/ws".to_string(),
            cert: cert.clone(),
            manifest: manifest_epoch2,
        };
        let (n, ct) = stale_epoch_bundle.seal(&ke, &tt).unwrap();
        assert!(PairingBundle::open(&ke, &tt, &n, &ct).is_err());

        // 4. invalid relay_url
        let bad_url_bundle = PairingBundle {
            room_secret: Zeroizing::new(*room.room_secret()),
            group_key: room.initial_group_key().unwrap(),
            relay_url: "https://relay.example.com?token=1".to_string(),
            cert,
            manifest,
        };
        let (n, ct) = bad_url_bundle.seal(&ke, &tt).unwrap();
        assert!(PairingBundle::open(&ke, &tt, &n, &ct).is_err());
    }
}
