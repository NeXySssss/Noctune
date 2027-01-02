use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use k256::elliptic_curve::Generate;
use k256::elliptic_curve::rand_core::{Rng, UnwrapErr};
use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// NIP-01 ephemeral event kind (20000..29999): relays route to online subscribers
/// without storing anything on disk.
pub const JAM_NOSTR_KIND: u16 = 25410;

/// Unambiguous 32-char alphabet (omits 0, O, 1, I) for human-readable room codes.
const CODE_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// Generates a fresh 80-bit room code formatted as `NOCT-<16 chars>`.
/// Uses 16 characters from the 32-char unambiguous alphabet (`32^16 = 2^80`) so passive
/// Nostr relay observers cannot brute-force the room code offline from `#t` tags while
/// remaining canonical-form compatible with v1 clients.
pub fn generate_room_code() -> String {
    let mut rnd = [0u8; 16];
    UnwrapErr(rand::rngs::SysRng).fill_bytes(&mut rnd);
    let mut chars = [0u8; 16];
    for (slot, byte) in chars.iter_mut().zip(rnd) {
        *slot = CODE_ALPHABET[(byte & 0x1f) as usize];
    }
    let body = std::str::from_utf8(&chars).unwrap_or("AAAAAAAAAAAAAAAA");
    format!("NOCT-{body}")
}

/// Returns `true` if `raw` looks like a WebSocket / LAN `host:port` address rather than a room code.
pub fn looks_like_ws_target(raw: &str) -> bool {
    let t = raw.trim();
    if t.starts_with("ws://") || t.starts_with("wss://") {
        return true;
    }
    if t.starts_with("noctune://") || t.starts_with("NOCTUNE://") {
        return false;
    }
    t.contains(':') || (t.contains('.') && !t.contains(' '))
}

/// Normalizes a user-supplied room code (`NOCT-7K4M-9P2X`, `7k4m 9p2x`, `noctune://...`)
/// into canonical display form (`NOCT-XXXX-XXXX` for 8-char codes, `NOCT-<ALNUM>` otherwise).
/// Returns `None` if input is empty, too short (< 6 chars), or looks like a WS/LAN address.
pub fn normalize_room_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || looks_like_ws_target(trimmed) {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("noctune://")
        .or_else(|| trimmed.strip_prefix("NOCTUNE://"))
        .unwrap_or(trimmed);

    let mut clean = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if ch.is_ascii_alphanumeric() {
            clean.push(ch.to_ascii_uppercase());
        }
    }
    let body = clean.strip_prefix("NOCT").unwrap_or(&clean);
    if body.len() < 6 {
        return None;
    }
    if body.len() == 8 {
        Some(format!("NOCT-{}-{}", &body[0..4], &body[4..8]))
    } else {
        Some(format!("NOCT-{body}"))
    }
}

/// Standard NIP-01 Nostr event structure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NostrEvent {
    pub id: String,
    pub pubkey: String,
    pub created_at: i64,
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub sig: String,
}

/// Per-session room cryptography (E2E ChaCha20-Poly1305 + ephemeral BIP-340 Nostr signing key).
pub struct RoomCrypto {
    room_code: String,
    room_tag: String,
    aead_key: [u8; 32],
    signing_key: SigningKey,
    pubkey_hex: String,
}

impl RoomCrypto {
    pub fn from_room_code(code: &str) -> Result<Self> {
        let canonical =
            normalize_room_code(code).ok_or_else(|| anyhow!("Неверный формат кода комнаты"))?;
        let room_tag = derive_hex_tag(&canonical);
        let aead_key = derive_aead_key(&canonical);
        let signing_key = SigningKey::generate_from_rng(&mut UnwrapErr(rand::rngs::SysRng));
        let pubkey_hex = hex::encode(signing_key.verifying_key().to_bytes());
        Ok(Self {
            room_code: canonical,
            room_tag,
            aead_key,
            signing_key,
            pubkey_hex,
        })
    }

    pub fn room_code(&self) -> &str {
        &self.room_code
    }

    /// Public `#t` tag subscribed on Nostr relays; one-way hash of room code.
    pub fn room_tag(&self) -> &str {
        &self.room_tag
    }

    /// Encrypts `plaintext` with the room's ChaCha20-Poly1305 key and wraps it into
    /// a freshly signed NIP-01 ephemeral event (`kind = 25410`).
    pub fn seal_nostr_event(&self, plaintext: &[u8]) -> Result<NostrEvent> {
        let mut nonce_bytes = [0u8; 12];
        UnwrapErr(rand::rngs::SysRng).fill_bytes(&mut nonce_bytes);

        let cipher = ChaCha20Poly1305::new(&Key::from(self.aead_key));
        let ciphertext = cipher
            .encrypt(
                &Nonce::from(nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: self.room_tag.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("AEAD encryption failed"))?;

        let mut blob = Vec::with_capacity(12 + ciphertext.len());
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&ciphertext);
        let content = BASE64.encode(&blob);

        let created_at = chrono::Utc::now().timestamp();
        let tags = vec![vec!["t".to_string(), self.room_tag.clone()]];
        let id_bytes = compute_nostr_event_id(
            &self.pubkey_hex,
            created_at,
            JAM_NOSTR_KIND,
            &tags,
            &content,
        )?;
        let id = hex::encode(id_bytes);

        let mut aux_rand = [0u8; 32];
        UnwrapErr(rand::rngs::SysRng).fill_bytes(&mut aux_rand);
        let sig = self
            .signing_key
            .sign_raw(&id_bytes, &aux_rand)
            .map_err(|_| anyhow!("BIP-340 Schnorr signing failed"))?;

        Ok(NostrEvent {
            id,
            pubkey: self.pubkey_hex.clone(),
            created_at,
            kind: JAM_NOSTR_KIND,
            tags,
            content,
            sig: hex::encode(sig.to_bytes()),
        })
    }

    /// Validates NIP-01 event id, Schnorr signature, room tag, and AEAD tag, returning plaintext.
    pub fn open_nostr_event(&self, ev: &NostrEvent) -> Option<Vec<u8>> {
        if ev.kind != JAM_NOSTR_KIND {
            return None;
        }
        let has_tag = ev
            .tags
            .iter()
            .any(|t| t.len() >= 2 && t[0] == "t" && t[1] == self.room_tag);
        if !has_tag {
            return None;
        }

        let id_bytes =
            compute_nostr_event_id(&ev.pubkey, ev.created_at, ev.kind, &ev.tags, &ev.content)
                .ok()?;
        if hex::encode(id_bytes) != ev.id {
            return None;
        }

        let pk_bytes = hex::decode(&ev.pubkey).ok()?;
        let sig_bytes = hex::decode(&ev.sig).ok()?;
        let vk = VerifyingKey::from_slice(&pk_bytes).ok()?;
        let sig = Signature::try_from(sig_bytes.as_slice()).ok()?;
        vk.verify_raw(&id_bytes, &sig).ok()?;

        let blob = BASE64.decode(&ev.content).ok()?;
        if blob.len() < 12 + 16 {
            return None;
        }
        let (nonce_bytes, ciphertext) = blob.split_at(12);
        let nonce_arr: [u8; 12] = nonce_bytes.try_into().ok()?;
        let cipher = ChaCha20Poly1305::new(&Key::from(self.aead_key));
        cipher
            .decrypt(
                &Nonce::from(nonce_arr),
                Payload {
                    msg: ciphertext,
                    aad: self.room_tag.as_bytes(),
                },
            )
            .ok()
    }
}

fn derive_hex_tag(canonical_code: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"noctune-jam-v1:tag:");
    h.update(canonical_code.as_bytes());
    let digest = h.finalize();
    hex::encode(&digest[..16])
}

fn derive_aead_key(canonical_code: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"noctune-jam-v1:aead:");
    h.update(canonical_code.as_bytes());
    let digest = h.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn compute_nostr_event_id(
    pubkey: &str,
    created_at: i64,
    kind: u16,
    tags: &[Vec<String>],
    content: &str,
) -> Result<[u8; 32]> {
    let preimage = serde_json::to_string(&(0u8, pubkey, created_at, kind, tags, content))
        .context("Failed to serialize NIP-01 event preimage")?;
    let digest = Sha256::digest(preimage.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_code_generation_and_normalization() {
        let code = generate_room_code();
        assert!(code.starts_with("NOCT-"));
        assert_eq!(code.len(), 21);
        assert_eq!(normalize_room_code(&code).as_deref(), Some(code.as_str()));
        let crypto = RoomCrypto::from_room_code(&code).unwrap();
        assert_eq!(crypto.room_code(), code);

        assert_eq!(
            normalize_room_code("  noct 7k4m 9p2x  ").as_deref(),
            Some("NOCT-7K4M-9P2X")
        );
        assert_eq!(
            normalize_room_code("7k4m-9p2x").as_deref(),
            Some("NOCT-7K4M-9P2X")
        );
        assert_eq!(
            normalize_room_code("noctune://7k4m9p2x").as_deref(),
            Some("NOCT-7K4M-9P2X")
        );
        assert!(normalize_room_code("ws://192.168.1.10:47470").is_none());
        assert!(normalize_room_code("192.168.1.10:47470").is_none());
        assert!(normalize_room_code("abc").is_none());
    }

    #[test]
    fn nostr_e2e_seal_open_and_tamper_rejection() {
        let host = RoomCrypto::from_room_code("NOCT-7K4M-9P2X").unwrap();
        let guest = RoomCrypto::from_room_code("7k4m 9p2x").unwrap();
        let intruder = RoomCrypto::from_room_code("NOCT-AAAA-BBBB").unwrap();

        assert_eq!(host.room_tag(), guest.room_tag());
        assert_ne!(host.room_tag(), intruder.room_tag());

        let msg = br#"{"op":"guestHello","senderId":"peer-1"}"#;
        let mut ev = host.seal_nostr_event(msg).unwrap();
        assert_eq!(guest.open_nostr_event(&ev).as_deref(), Some(msg.as_slice()));
        assert!(intruder.open_nostr_event(&ev).is_none());

        // Tampering with ciphertext must fail verification.
        ev.content.push('A');
        assert!(guest.open_nostr_event(&ev).is_none());
    }
}
