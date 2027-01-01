use hmac::{Hmac, KeyInit, Mac};
use k256::elliptic_curve::{Generate, Group};
use k256::elliptic_curve::ops::Reduce;
use k256::elliptic_curve::rand_core::Rng;
use k256::elliptic_curve::sec1::ToSec1Point;
use k256::{FieldBytes, NonZeroScalar, ProjectivePoint, PublicKey, Scalar};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{PubKey32, hkdf_sha256, hkdf_sha256_array};
use crate::wire::DeviceKind;
use crate::{HKDF_SPAKE2_KEY_INFO, ProtoError, Result, serde_util};

type HmacSha256 = Hmac<Sha256>;

/// Unambiguous 32-character alphabet for manual 8-char SPAKE2 pairing codes (`XXXX-XXXX`).
pub const SPAKE2_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

pub const SPAKE2_M_SEED: &[u8] = b"noctune-connect:v2:spake2:M";
pub const SPAKE2_N_SEED: &[u8] = b"noctune-connect:v2:spake2:N";
const SPAKE2_W_SALT: &[u8] = b"noctune-connect:v2:spake2:w";
const SPAKE2_TRANSCRIPT_VER: &[u8] = b"noctune-connect:v2:spake2:v1";
const SPAKE2_ID_INITIATOR: &[u8] = b"noctune-initiator";
const SPAKE2_ID_JOINER: &[u8] = b"noctune-joiner";

/// Deterministic `secp256k1` generator `M` derived via try-and-increment
/// `0x02 || Sha256(b"noctune-connect:v2:spake2:M" || counter_be)`.
pub const SPAKE2_M_COMPRESSED: [u8; 33] = [
    2, 125, 61, 162, 35, 151, 112, 185, 175, 199, 78, 120, 134, 177, 218, 166, 195, 156, 195, 45,
    56, 8, 57, 135, 106, 192, 88, 50, 253, 100, 150, 215, 174,
];

/// Deterministic `secp256k1` generator `N` derived via try-and-increment
/// `0x02 || Sha256(b"noctune-connect:v2:spake2:N" || counter_be)`.
pub const SPAKE2_N_COMPRESSED: [u8; 33] = [
    2, 170, 85, 23, 141, 170, 96, 155, 39, 214, 109, 115, 13, 3, 147, 124, 203, 27, 178, 35, 8,
    166, 57, 245, 78, 131, 254, 132, 82, 152, 39, 42, 249,
];

/// Derive a deterministic compressed secp256k1 point via try-and-increment SHA-256.
pub fn derive_spake2_generator(seed: &[u8]) -> Result<[u8; 33]> {
    for counter in 0u32..=100_000 {
        let mut hasher = Sha256::new();
        hasher.update(seed);
        hasher.update(counter.to_be_bytes());
        let digest: [u8; 32] = hasher.finalize().into();
        let mut candidate = [0u8; 33];
        candidate[0] = 0x02;
        candidate[1..].copy_from_slice(&digest);
        if validate_sec1_compressed_point(&candidate).is_ok() {
            return Ok(candidate);
        }
    }
    Err(ProtoError::Crypto(
        "failed to derive try-and-increment SPAKE2 generator point",
    ))
}

/// Generate a random 8-character pairing code formatted as `XXXX-XXXX`.
pub fn generate_spake2_code() -> String {
    let mut raw = [0u8; 8];
    let mut buf = [0u8; 16];
    let mut filled = 0usize;
    while filled < 8 {
        crate::crypto::os_rng().fill_bytes(&mut buf);
        for &b in &buf {
            if filled == 8 {
                break;
            }
            // 256 is an exact multiple of 32, so zero modulo bias.
            raw[filled] = SPAKE2_ALPHABET[(b & 0x1f) as usize];
            filled += 1;
        }
    }
    let left = std::str::from_utf8(&raw[..4]).unwrap_or("2345");
    let right = std::str::from_utf8(&raw[4..8]).unwrap_or("6789");
    format!("{left}-{right}")
}

/// Normalize a user-entered SPAKE2 code (strips optional `"NC-"` / `"nc-"` prefix, `-`, and whitespace, uppercases, validates 8 chars).
pub fn normalize_spake2_code(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let body = if trimmed
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("nc-"))
    {
        &trimmed[3..]
    } else {
        trimmed
    };

    let mut out = String::with_capacity(8);
    for ch in body.chars() {
        if ch == '-' || ch.is_whitespace() {
            continue;
        }
        let up = ch.to_ascii_uppercase();
        if !up.is_ascii() || !SPAKE2_ALPHABET.contains(&(up as u8)) {
            return Err(ProtoError::Validation(format!(
                "invalid character '{ch}' in SPAKE2 pairing code"
            )));
        }
        out.push(up);
    }
    if out.len() != 8 {
        return Err(ProtoError::Validation(format!(
            "SPAKE2 pairing code must be 8 characters, got {}",
            out.len()
        )));
    }
    Ok(out)
}

/// Format any valid SPAKE2 code as `XXXX-XXXX`.
pub fn format_spake2_code(raw: &str) -> Result<String> {
    let norm = normalize_spake2_code(raw)?;
    Ok(format!("{}-{}", &norm[..4], &norm[4..]))
}

/// Validate a 33-byte compressed SEC1 secp256k1 point (enforces on-curve and non-identity).
pub fn validate_sec1_compressed_point(bytes: &[u8; 33]) -> Result<ProjectivePoint> {
    if bytes[0] != 0x02 && bytes[0] != 0x03 {
        return Err(ProtoError::Crypto(
            "SEC1 point must be 33-byte compressed (0x02 or 0x03 prefix)",
        ));
    }
    let pk = PublicKey::from_sec1_bytes(bytes)
        .map_err(|_| ProtoError::Crypto("invalid secp256k1 SEC1 point"))?;
    let point: ProjectivePoint = pk.into();
    if bool::from(point.is_identity()) {
        return Err(ProtoError::Crypto("SPAKE2 point must not be identity"));
    }
    Ok(point)
}

fn encode_compressed_point(point: &ProjectivePoint) -> Result<[u8; 33]> {
    if bool::from(point.is_identity()) {
        return Err(ProtoError::Crypto("cannot encode identity point"));
    }
    let encoded = point.to_affine().to_sec1_point(true);
    let arr: [u8; 33] = encoded
        .as_bytes()
        .try_into()
        .map_err(|_| ProtoError::Crypto("encoded point is not 33 bytes"))?;
    Ok(arr)
}

/// Derive password scalar `w` via wide reduction mod `secp256k1` order `n` from 64 HKDF bytes.
pub fn derive_spake2_w(normalized_code: &str) -> Result<Scalar> {
    let okm = Zeroizing::new(hkdf_sha256(
        SPAKE2_W_SALT,
        normalized_code.as_bytes(),
        b"secp256k1",
        64,
    )?);
    let two_128 = Scalar::from(1u128 << 64) * Scalar::from(1u128 << 64);
    let two_256 = two_128 * two_128;
    let mut hi_bytes = FieldBytes::default();
    hi_bytes.copy_from_slice(&okm[..32]);
    let mut lo_bytes = FieldBytes::default();
    lo_bytes.copy_from_slice(&okm[32..64]);
    let hi = <Scalar as Reduce<FieldBytes>>::reduce(&hi_bytes);
    let lo = <Scalar as Reduce<FieldBytes>>::reduce(&lo_bytes);
    let w = hi * two_256 + lo;
    if bool::from(w.is_zero()) {
        return Err(ProtoError::Crypto("derived SPAKE2 scalar w is zero"));
    }
    Ok(w)
}

fn update_len_prefixed(hasher: &mut Sha256, data: &[u8]) {
    hasher.update((data.len() as u32).to_be_bytes());
    hasher.update(data);
}

fn compute_transcript(
    normalized_code: &str,
    p_a: &[u8; 33],
    p_b: &[u8; 33],
    z_bytes: &[u8; 33],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    update_len_prefixed(&mut hasher, SPAKE2_TRANSCRIPT_VER);
    update_len_prefixed(&mut hasher, SPAKE2_ID_INITIATOR);
    update_len_prefixed(&mut hasher, SPAKE2_ID_JOINER);
    update_len_prefixed(&mut hasher, normalized_code.as_bytes());
    update_len_prefixed(&mut hasher, p_a);
    update_len_prefixed(&mut hasher, p_b);
    update_len_prefixed(&mut hasher, z_bytes);
    hasher.finalize().into()
}

fn expand_spake2_keys(transcript: &[u8; 32]) -> Result<Spake2Keys> {
    let okm = Zeroizing::new(hkdf_sha256_array::<96>(b"", transcript, HKDF_SPAKE2_KEY_INFO)?);
    let mut ke = Zeroizing::new([0u8; 32]);
    let mut kca = Zeroizing::new([0u8; 32]);
    let mut kcb = Zeroizing::new([0u8; 32]);
    ke.copy_from_slice(&okm[0..32]);
    kca.copy_from_slice(&okm[32..64]);
    kcb.copy_from_slice(&okm[64..96]);
    Ok(Spake2Keys {
        ke,
        kca,
        kcb,
        transcript: *transcript,
    })
}

/// Output keys and transcript produced by SPAKE2 key exchange.
#[derive(Clone)]
pub struct Spake2Keys {
    pub ke: Zeroizing<[u8; 32]>,
    pub kca: Zeroizing<[u8; 32]>,
    pub kcb: Zeroizing<[u8; 32]>,
    pub transcript: [u8; 32],
}

impl std::fmt::Debug for Spake2Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spake2Keys")
            .field("transcript_prefix", &hex::encode(&self.transcript[..6]))
            .finish_non_exhaustive()
    }
}

/// Host A (initiator) side of RFC 9382 SPAKE2 over `secp256k1`.
pub struct Spake2Initiator {
    normalized_code: Zeroizing<String>,
    x: Scalar,
    w: Scalar,
    p_a: [u8; 33],
}

impl Drop for Spake2Initiator {
    fn drop(&mut self) {
        self.x.zeroize();
        self.w.zeroize();
    }
}

impl Spake2Initiator {
    pub fn start(code: &str) -> Result<(Self, [u8; 33])> {
        let normalized_code = Zeroizing::new(normalize_spake2_code(code)?);
        let w = derive_spake2_w(&normalized_code)?;
        let x = *NonZeroScalar::generate_from_rng(&mut crate::crypto::os_rng());
        let m_point = validate_sec1_compressed_point(&SPAKE2_M_COMPRESSED)?;
        let p_a_point = ProjectivePoint::GENERATOR * x + m_point * w;
        let p_a = encode_compressed_point(&p_a_point)?;
        Ok((
            Self {
                normalized_code,
                x,
                w,
                p_a,
            },
            p_a,
        ))
    }

    pub fn p_a(&self) -> &[u8; 33] {
        &self.p_a
    }

    pub fn finish(self, p_b_bytes: &[u8; 33]) -> Result<Spake2Keys> {
        let p_b = validate_sec1_compressed_point(p_b_bytes)?;
        let n_point = validate_sec1_compressed_point(&SPAKE2_N_COMPRESSED)?;
        let z_point = (p_b - n_point * self.w) * self.x;
        let z_bytes = Zeroizing::new(encode_compressed_point(&z_point)?);
        let transcript = compute_transcript(&self.normalized_code, &self.p_a, p_b_bytes, &z_bytes);
        expand_spake2_keys(&transcript)
    }
}

/// Joiner B side of RFC 9382 SPAKE2 over `secp256k1`.
pub struct Spake2Joiner {
    normalized_code: Zeroizing<String>,
    y: Scalar,
    w: Scalar,
    p_b: [u8; 33],
}

impl Drop for Spake2Joiner {
    fn drop(&mut self) {
        self.y.zeroize();
        self.w.zeroize();
    }
}

impl Spake2Joiner {
    pub fn start(code: &str) -> Result<(Self, [u8; 33])> {
        let normalized_code = Zeroizing::new(normalize_spake2_code(code)?);
        let w = derive_spake2_w(&normalized_code)?;
        let y = *NonZeroScalar::generate_from_rng(&mut crate::crypto::os_rng());
        let n_point = validate_sec1_compressed_point(&SPAKE2_N_COMPRESSED)?;
        let p_b_point = ProjectivePoint::GENERATOR * y + n_point * w;
        let p_b = encode_compressed_point(&p_b_point)?;
        Ok((
            Self {
                normalized_code,
                y,
                w,
                p_b,
            },
            p_b,
        ))
    }

    pub fn p_b(&self) -> &[u8; 33] {
        &self.p_b
    }

    pub fn finish(self, p_a_bytes: &[u8; 33]) -> Result<Spake2Keys> {
        let p_a = validate_sec1_compressed_point(p_a_bytes)?;
        let m_point = validate_sec1_compressed_point(&SPAKE2_M_COMPRESSED)?;
        let z_point = (p_a - m_point * self.w) * self.y;
        let z_bytes = Zeroizing::new(encode_compressed_point(&z_point)?);
        let transcript = compute_transcript(&self.normalized_code, p_a_bytes, &self.p_b, &z_bytes);
        expand_spake2_keys(&transcript)
    }
}

pub fn compute_confirm_a(kca: &[u8; 32], transcript: &[u8; 32]) -> [u8; 32] {
    let mut mac = match HmacSha256::new_from_slice(kca) {
        Ok(m) => m,
        Err(_) => return [0u8; 32],
    };
    mac.update(b"A");
    mac.update(transcript);
    mac.finalize().into_bytes().into()
}

pub fn compute_confirm_b(kcb: &[u8; 32], transcript: &[u8; 32]) -> [u8; 32] {
    let mut mac = match HmacSha256::new_from_slice(kcb) {
        Ok(m) => m,
        Err(_) => return [0u8; 32],
    };
    mac.update(b"B");
    mac.update(transcript);
    mac.finalize().into_bytes().into()
}

pub fn verify_confirm_a(kca: &[u8; 32], transcript: &[u8; 32], tag: &[u8; 32]) -> bool {
    let expected = compute_confirm_a(kca, transcript);
    bool::from(expected.ct_eq(tag))
}

pub fn verify_confirm_b(kcb: &[u8; 32], transcript: &[u8; 32], tag: &[u8; 32]) -> bool {
    let expected = compute_confirm_b(kcb, transcript);
    bool::from(expected.ct_eq(tag))
}

/// Shared JSON request DTO for `POST /v1/pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PairRequest {
    Create,
    Offer {
        code: String,
        host_token: String,
        #[serde(with = "serde_util::hex33")]
        pake_msg: [u8; 33],
    },
    Join {
        code: String,
        #[serde(with = "serde_util::hex33")]
        pake_msg: [u8; 33],
    },
    Confirm {
        code: String,
        join_token: String,
        #[serde(with = "serde_util::hex32")]
        confirm_b: [u8; 32],
        device_pk: PubKey32,
        device_name: String,
        device_kind: DeviceKind,
    },
    Poll {
        code: String,
        host_token: String,
    },
    Complete {
        code: String,
        host_token: String,
        #[serde(with = "serde_util::hex24")]
        nonce: [u8; 24],
        #[serde(with = "serde_util::hex_vec")]
        bundle_ct: Vec<u8>,
        #[serde(with = "serde_util::hex32")]
        confirm_a: [u8; 32],
    },
    Abort {
        code: String,
        host_token: String,
    },
    Result {
        code: String,
        join_token: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCreateResponse {
    pub code: String,
    pub host_token: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairOkResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairJoinResponse {
    #[serde(rename = "pA", with = "serde_util::hex33")]
    pub p_a: [u8; 33],
    pub join_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairPollResponse {
    pub ready: bool,
    #[serde(
        rename = "pB",
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_hex33"
    )]
    pub p_b: Option<[u8; 33]>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_hex32"
    )]
    pub confirm_b: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_pk: Option<PubKey32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_kind: Option<DeviceKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResultResponse {
    pub ready: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_hex24"
    )]
    pub nonce: Option<[u8; 24]>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_hex_vec"
    )]
    pub bundle_ct: Option<Vec<u8>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_hex32"
    )]
    pub confirm_a: Option<[u8; 32]>,
}

mod opt_hex33 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(val: &Option<[u8; 33]>, s: S) -> Result<S::Ok, S::Error> {
        match val {
            Some(arr) => s.serialize_some(&hex::encode(arr)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 33]>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            Some(st) => {
                let bytes = hex::decode(st.trim()).map_err(serde::de::Error::custom)?;
                let arr: [u8; 33] = bytes
                    .try_into()
                    .map_err(|_| serde::de::Error::custom("expected 33 hex bytes"))?;
                Ok(Some(arr))
            }
            None => Ok(None),
        }
    }
}

mod opt_hex32 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(val: &Option<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        match val {
            Some(arr) => s.serialize_some(&hex::encode(arr)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 32]>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            Some(st) => {
                let bytes = hex::decode(st.trim()).map_err(serde::de::Error::custom)?;
                let arr: [u8; 32] = bytes
                    .try_into()
                    .map_err(|_| serde::de::Error::custom("expected 32 hex bytes"))?;
                Ok(Some(arr))
            }
            None => Ok(None),
        }
    }
}

mod opt_hex24 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(val: &Option<[u8; 24]>, s: S) -> Result<S::Ok, S::Error> {
        match val {
            Some(arr) => s.serialize_some(&hex::encode(arr)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 24]>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            Some(st) => {
                let bytes = hex::decode(st.trim()).map_err(serde::de::Error::custom)?;
                let arr: [u8; 24] = bytes
                    .try_into()
                    .map_err(|_| serde::de::Error::custom("expected 24 hex bytes"))?;
                Ok(Some(arr))
            }
            None => Ok(None),
        }
    }
}

mod opt_hex_vec {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(val: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_some(&hex::encode(v)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            Some(st) => hex::decode(st.trim())
                .map(Some)
                .map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generators_match_try_and_increment_and_are_distinct() {
        let m = derive_spake2_generator(SPAKE2_M_SEED).unwrap();
        let n = derive_spake2_generator(SPAKE2_N_SEED).unwrap();
        assert_eq!(m, SPAKE2_M_COMPRESSED);
        assert_eq!(n, SPAKE2_N_COMPRESSED);
        assert_ne!(m, n);
        assert_ne!(m[1..], n[1..]);
        let g = encode_compressed_point(&ProjectivePoint::GENERATOR).unwrap();
        assert_ne!(m, g);
        assert_ne!(n, g);
    }

    #[test]
    fn code_generation_and_normalization() {
        for _ in 0..50 {
            let code = generate_spake2_code();
            assert_eq!(code.len(), 9);
            assert_eq!(&code[4..5], "-");
            let norm = normalize_spake2_code(&code.to_lowercase().replace('-', " ")).unwrap();
            assert_eq!(norm.len(), 8);
            assert_eq!(format_spake2_code(&norm).unwrap(), code);
        }
        // Ambiguous characters (0, 1, O, I) must be rejected
        assert!(normalize_spake2_code("2345-678O").is_err());
        assert!(normalize_spake2_code("2345-678I").is_err());
        assert!(normalize_spake2_code("2345-6780").is_err());
        assert!(normalize_spake2_code("2345-6781").is_err());

        // Optional NC- / nc- prefix (after trimming)
        assert_eq!(normalize_spake2_code("NC-2345-6789").unwrap(), "23456789");
        assert_eq!(
            normalize_spake2_code(" nc-2345 6789 ").unwrap(),
            "23456789"
        );
        assert_eq!(normalize_spake2_code("Nc-23456789").unwrap(), "23456789");
        assert_eq!(
            format_spake2_code("NC-2345-6789").unwrap(),
            "2345-6789"
        );
        // Codes starting with "NC" without "-" must NOT strip "NC"
        assert_eq!(normalize_spake2_code("NC23-4567").unwrap(), "NC234567");
        // Prefix alone or with invalid chars must still fail
        assert!(normalize_spake2_code("NC-").is_err());
        assert!(normalize_spake2_code("NC-2345-678O").is_err());
    }

    #[test]
    fn spake2_matching_codes_derive_identical_keys_and_confirmations() {
        let code = generate_spake2_code();
        let (init, p_a) = Spake2Initiator::start(&code).unwrap();
        let (join, p_b) = Spake2Joiner::start(&code.to_lowercase()).unwrap();

        let keys_a = init.finish(&p_b).unwrap();
        let keys_b = join.finish(&p_a).unwrap();

        assert_eq!(*keys_a.ke, *keys_b.ke);
        assert_eq!(*keys_a.kca, *keys_b.kca);
        assert_eq!(*keys_a.kcb, *keys_b.kcb);
        assert_eq!(keys_a.transcript, keys_b.transcript);

        let tag_b = compute_confirm_b(&keys_b.kcb, &keys_b.transcript);
        assert!(verify_confirm_b(&keys_a.kcb, &keys_a.transcript, &tag_b));

        let tag_a = compute_confirm_a(&keys_a.kca, &keys_a.transcript);
        assert!(verify_confirm_a(&keys_b.kca, &keys_b.transcript, &tag_a));
    }

    #[test]
    fn spake2_mismatched_codes_fail_key_confirmation() {
        let (init, p_a) = Spake2Initiator::start("2345-6789").unwrap();
        let (join, p_b) = Spake2Joiner::start("2345-678A").unwrap();

        let keys_a = init.finish(&p_b).unwrap();
        let keys_b = join.finish(&p_a).unwrap();

        assert_ne!(*keys_a.ke, *keys_b.ke);
        let tag_b = compute_confirm_b(&keys_b.kcb, &keys_b.transcript);
        assert!(!verify_confirm_b(&keys_a.kcb, &keys_a.transcript, &tag_b));
    }

    #[test]
    fn invalid_sec1_points_are_rejected() {
        assert!(validate_sec1_compressed_point(&[0u8; 33]).is_err());
        let mut bad_prefix = SPAKE2_M_COMPRESSED;
        bad_prefix[0] = 0x04;
        assert!(validate_sec1_compressed_point(&bad_prefix).is_err());
    }
}
