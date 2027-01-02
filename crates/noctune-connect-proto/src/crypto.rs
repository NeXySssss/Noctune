use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use k256::elliptic_curve::{Generate, Group};
use k256::elliptic_curve::point::AffineCoordinates;
use k256::elliptic_curve::rand_core::{Rng, UnwrapErr};
use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use k256::{ProjectivePoint, PublicKey, SecretKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::envelope::TransferProof;
use crate::state::RoomAssignment;
use crate::wire::DeviceKind;
use crate::{
    DOMAIN_AUTH_CHALLENGE, DOMAIN_DEVICE_CERT, DOMAIN_RECOVERY_CLAIM, DOMAIN_REGISTER_DEVICE,
    DOMAIN_REVOKE_DEVICE, DOMAIN_ROOM_ASSIGNMENT, DOMAIN_ROOM_MANIFEST, DOMAIN_TRANSFER_PROOF,
    HKDF_GROUP_KEY_INIT_INFO, HKDF_KEY_WRAP_INFO, HKDF_ROOM_SK_INFO, HKDF_SYNC_DERIVE_SALT,
    ProtoError, Result, serde_util,
};

type HmacSha256 = Hmac<Sha256>;

pub(crate) fn os_rng() -> UnwrapErr<rand::rngs::SysRng> {
    UnwrapErr(rand::rngs::SysRng)
}

/// Default official coordinator x-only secp256k1 public key (`https://noctune.advansednx.ru`,
/// configurable via `NOCTUNE_CONNECT_COORDINATOR_PK` env var for staging/tests).
pub const OFFICIAL_COORDINATOR_PK: PubKey32 = PubKey32([
    0x0d, 0x32, 0xb8, 0xa6, 0x35, 0x9b, 0x78, 0xcf, 0x1e, 0xa7, 0xad, 0xde, 0xb3, 0x03, 0xd9, 0x49,
    0x03, 0x3b, 0x87, 0x97, 0x0a, 0x06, 0xf3, 0xc9, 0x04, 0x8e, 0xf9, 0x76, 0xc8, 0x17, 0x95, 0x6b,
]);

/// Returns `NOCTUNE_CONNECT_COORDINATOR_PK` if set and valid 64-hex x-only key,
/// otherwise returns `OFFICIAL_COORDINATOR_PK`.
pub fn official_coordinator_pk() -> PubKey32 {
    if let Ok(raw) = std::env::var("NOCTUNE_CONNECT_COORDINATOR_PK")
        && let Ok(pk) = PubKey32::from_hex(raw.trim())
        && VerifyingKey::from_slice(&pk.0).is_ok()
    {
        return pk;
    }
    OFFICIAL_COORDINATOR_PK
}

/// BIP-340 x-only `secp256k1` public key (32 bytes, lowercase 64-char hex in JSON).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct PubKey32(pub [u8; 32]);

impl PubKey32 {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    pub fn from_hex(s: &str) -> Result<Self> {
        let bytes = hex::decode(s.trim()).map_err(|e| ProtoError::Hex(e.to_string()))?;
        let arr: [u8; 32] = bytes.try_into().map_err(|_| ProtoError::InvalidKeyLength {
            expected: 32,
            actual: s.trim().len() / 2,
        })?;
        Ok(Self(arr))
    }

    pub fn to_verifying_key(&self) -> Result<VerifyingKey> {
        VerifyingKey::from_slice(&self.0)
            .map_err(|_| ProtoError::Crypto("invalid BIP-340 x-only public key"))
    }

    /// Convert to secp256k1 `PublicKey` with even-Y prefix (`0x02 || x`).
    pub fn to_even_y_public_key(&self) -> Result<PublicKey> {
        let mut compressed = [0u8; 33];
        compressed[0] = 0x02;
        compressed[1..].copy_from_slice(&self.0);
        PublicKey::from_sec1_bytes(&compressed)
            .map_err(|_| ProtoError::Crypto("invalid secp256k1 x-only public key"))
    }
}

impl fmt::Debug for PubKey32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PubKey32({})", self.to_hex())
    }
}

impl fmt::Display for PubKey32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for PubKey32 {
    type Err = ProtoError;

    fn from_str(s: &str) -> Result<Self> {
        Self::from_hex(s)
    }
}

impl Serialize for PubKey32 {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for PubKey32 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

/// BIP-340 Schnorr signature (64 bytes, lowercase 128-char hex in JSON).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sig64(pub [u8; 64]);

impl Default for Sig64 {
    fn default() -> Self {
        Self([0u8; 64])
    }
}

impl Sig64 {
    pub fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    pub fn from_hex(s: &str) -> Result<Self> {
        let bytes = hex::decode(s.trim()).map_err(|e| ProtoError::Hex(e.to_string()))?;
        let actual = bytes.len();
        let arr: [u8; 64] = bytes.try_into().map_err(|_| ProtoError::InvalidKeyLength {
            expected: 64,
            actual,
        })?;
        Ok(Self(arr))
    }

    pub fn to_schnorr_signature(&self) -> Result<Signature> {
        Signature::try_from(self.0.as_slice())
            .map_err(|_| ProtoError::Crypto("malformed Schnorr signature"))
    }
}

impl fmt::Debug for Sig64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sig64({}..)", &self.to_hex()[..16])
    }
}

impl fmt::Display for Sig64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for Sig64 {
    type Err = ProtoError;

    fn from_str(s: &str) -> Result<Self> {
        Self::from_hex(s)
    }
}

impl Serialize for Sig64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Sig64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

/// Room identifier equal to the exact 32-byte x-only `room_pk` (lowercase 64-char hex in JSON).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RoomId(pub [u8; 32]);

impl RoomId {
    pub fn from_pubkey(pk: PubKey32) -> Self {
        Self(pk.0)
    }

    pub fn as_pubkey(&self) -> PubKey32 {
        PubKey32(self.0)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    pub fn from_hex(s: &str) -> Result<Self> {
        let pk = PubKey32::from_hex(s)?;
        Ok(Self(pk.0))
    }

    pub fn to_verifying_key(&self) -> Result<VerifyingKey> {
        self.as_pubkey().to_verifying_key()
    }
}

impl fmt::Debug for RoomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RoomId({})", self.to_hex())
    }
}

impl fmt::Display for RoomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for RoomId {
    type Err = ProtoError;

    fn from_str(s: &str) -> Result<Self> {
        Self::from_hex(s)
    }
}

impl Serialize for RoomId {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for RoomId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

/// RFC 5869 HKDF-SHA256 (Extract + Expand).
pub fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], out_len: usize) -> Result<Vec<u8>> {
    if out_len == 0 || out_len > 255 * 32 {
        return Err(ProtoError::Crypto("invalid HKDF output length"));
    }
    let effective_salt = if salt.is_empty() { &[0u8; 32][..] } else { salt };
    let mut extractor = HmacSha256::new_from_slice(effective_salt)
        .map_err(|_| ProtoError::Crypto("HKDF extract init failed"))?;
    extractor.update(ikm);
    let prk = Zeroizing::new(extractor.finalize().into_bytes());

    let mut okm = Vec::with_capacity(out_len);
    let mut prev: Zeroizing<[u8; 32]> = Zeroizing::new([0u8; 32]);
    let n = out_len.div_ceil(32);
    for counter in 1..=n {
        let mut expander = HmacSha256::new_from_slice(&prk)
            .map_err(|_| ProtoError::Crypto("HKDF expand init failed"))?;
        if counter > 1 {
            expander.update(prev.as_slice());
        }
        expander.update(info);
        expander.update(&[counter as u8]);
        let block = Zeroizing::new(expander.finalize().into_bytes());
        prev.copy_from_slice(&block);
        let take = (out_len - okm.len()).min(32);
        okm.extend_from_slice(&block[..take]);
    }
    Ok(okm)
}

/// Fixed-length RFC 5869 HKDF-SHA256 helper.
pub fn hkdf_sha256_array<const N: usize>(
    salt: &[u8],
    ikm: &[u8],
    info: &[u8],
) -> Result<Zeroizing<[u8; N]>> {
    let vec = Zeroizing::new(hkdf_sha256(salt, ikm, info, N)?);
    let mut out = Zeroizing::new([0u8; N]);
    if vec.len() != N {
        return Err(ProtoError::Crypto("HKDF array length mismatch"));
    }
    out.copy_from_slice(&vec);
    Ok(out)
}

/// Derive a deterministic 32-byte `room_secret` from `CloudSyncConfig` secret material.
pub fn derive_room_secret_from_sync(sync_secret: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    if sync_secret.is_empty() {
        return Err(ProtoError::Crypto("sync secret must not be empty"));
    }
    hkdf_sha256_array::<32>(HKDF_SYNC_DERIVE_SALT, sync_secret, HKDF_ROOM_SK_INFO)
}

pub(crate) fn schnorr_sign_digest(sk: &SigningKey, digest: &[u8; 32]) -> Result<Sig64> {
    let mut aux_rand = Zeroizing::new([0u8; 32]);
    os_rng().fill_bytes(&mut *aux_rand);
    let sig = sk
        .sign_raw(digest, &aux_rand)
        .map_err(|_| ProtoError::Crypto("Schnorr signing failed"))?;
    let sig_bytes: [u8; 64] = sig.to_bytes();
    Ok(Sig64(sig_bytes))
}

pub(crate) fn schnorr_verify_digest(pk: PubKey32, digest: &[u8; 32], sig: &Sig64) -> Result<()> {
    let vk = pk.to_verifying_key()?;
    let schnorr_sig = sig.to_schnorr_signature()?;
    vk.verify_raw(digest, &schnorr_sig)
        .map_err(|_| ProtoError::InvalidSignature("Schnorr verification failed"))
}

fn derive_room_signing_key(room_secret: &[u8; 32]) -> Result<SigningKey> {
    let first = hkdf_sha256_array::<32>(b"", room_secret, HKDF_ROOM_SK_INFO)?;
    if let Ok(sk) = SigningKey::from_slice(&*first) {
        return Ok(sk);
    }
    for attempt in 1u32..=16 {
        let mut info = Vec::with_capacity(HKDF_ROOM_SK_INFO.len() + 4);
        info.extend_from_slice(HKDF_ROOM_SK_INFO);
        info.extend_from_slice(&attempt.to_be_bytes());
        let candidate = hkdf_sha256_array::<32>(b"", room_secret, &info)?;
        if let Ok(sk) = SigningKey::from_slice(&*candidate) {
            return Ok(sk);
        }
    }
    Err(ProtoError::Crypto(
        "failed to derive valid secp256k1 scalar for room signing key",
    ))
}

/// Room root identity derived from a 256-bit `room_secret`.
#[derive(Clone)]
pub struct RoomIdentity {
    room_secret: Zeroizing<[u8; 32]>,
    room_pk: PubKey32,
    room_id: RoomId,
}

impl fmt::Debug for RoomIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoomIdentity")
            .field("room_id", &self.room_id)
            .finish_non_exhaustive()
    }
}

impl RoomIdentity {
    pub fn generate() -> Result<Self> {
        let mut secret = Zeroizing::new([0u8; 32]);
        os_rng().fill_bytes(&mut *secret);
        Self::from_secret(*secret)
    }

    pub fn from_secret(room_secret: [u8; 32]) -> Result<Self> {
        let secret = Zeroizing::new(room_secret);
        let sk = derive_room_signing_key(&secret)?;
        let pk_bytes: [u8; 32] = sk.verifying_key().to_bytes().into();
        let room_pk = PubKey32(pk_bytes);
        let room_id = RoomId::from_pubkey(room_pk);
        Ok(Self {
            room_secret: secret,
            room_pk,
            room_id,
        })
    }

    pub fn from_sync_secret(sync_secret: &[u8]) -> Result<Self> {
        let secret = derive_room_secret_from_sync(sync_secret)?;
        Self::from_secret(*secret)
    }

    pub fn room_secret(&self) -> &[u8; 32] {
        &self.room_secret
    }

    pub fn signing_key(&self) -> Result<SigningKey> {
        derive_room_signing_key(&self.room_secret)
    }

    pub fn verifying_key(&self) -> Result<VerifyingKey> {
        self.room_pk.to_verifying_key()
    }

    pub fn room_pk(&self) -> PubKey32 {
        self.room_pk
    }

    pub fn room_id(&self) -> RoomId {
        self.room_id
    }

    /// Derive the deterministic initial `GroupKey(key_epoch = 1)` from `room_secret`.
    pub fn initial_group_key(&self) -> Result<GroupKey> {
        let key = hkdf_sha256_array::<32>(b"", &*self.room_secret, HKDF_GROUP_KEY_INIT_INFO)?;
        Ok(GroupKey { key_epoch: 1, key })
    }

    pub fn sign_device_cert(&self, device_pk: PubKey32, issued_at_ms: i64) -> Result<DeviceCert> {
        let sk = self.signing_key()?;
        let digest = device_cert_digest(self.room_id, device_pk, issued_at_ms);
        let sig = schnorr_sign_digest(&sk, &digest)?;
        Ok(DeviceCert {
            room_id: self.room_id,
            device_pk,
            issued_at_ms,
            sig,
        })
    }

    pub fn sign_revoke(
        &self,
        target_device_pk: PubKey32,
        new_key_epoch: u32,
        revoked_at_ms: i64,
        wrapped_keys_hash: [u8; 32],
    ) -> Result<RevokeDevice> {
        let sk = self.signing_key()?;
        let digest = revoke_device_digest(
            self.room_id,
            target_device_pk,
            revoked_at_ms,
            new_key_epoch,
            &wrapped_keys_hash,
        );
        let room_sig = schnorr_sign_digest(&sk, &digest)?;
        Ok(RevokeDevice {
            room_id: self.room_id,
            target_device_pk,
            revoked_at_ms,
            new_key_epoch,
            wrapped_keys_hash,
            room_sig,
        })
    }

    /// Convenience helper that performs full key rotation: generates a fresh random
    /// `GroupKey(new_key_epoch)`, wraps it via ECDH+HKDF+XChaCha20Poly1305 for every
    /// remaining non-revoked trusted device, signs `RevokeDevice`, and updates & signs
    /// `manifest` in place.
    pub fn revoke_device_and_rotate(
        &self,
        manifest: &mut RoomManifest,
        target_device_pk: PubKey32,
        new_key_epoch: u32,
        now_ms: i64,
    ) -> Result<(RevokeDevice, GroupKey, Vec<WrappedGroupKey>)> {
        if manifest.room_id != self.room_id {
            return Err(ProtoError::Validation("manifest room_id mismatch".to_string()));
        }
        if new_key_epoch <= manifest.min_key_epoch {
            return Err(ProtoError::Validation(format!(
                "new_key_epoch {new_key_epoch} must strictly exceed manifest min_key_epoch {}",
                manifest.min_key_epoch
            )));
        }

        let mut recipients: Vec<PubKey32> = manifest
            .trusted_devices
            .iter()
            .map(|d| d.device_pk)
            .filter(|pk| *pk != target_device_pk && !manifest.revoked_pks.contains(pk))
            .collect();
        recipients.sort();
        recipients.dedup();

        let new_group_key = GroupKey::new_random(new_key_epoch);
        let wrapped_keys = wrap_group_key_for_devices(self.room_id, &new_group_key, &recipients)?;
        let wrapped_keys_hash = hash_wrapped_keys(&wrapped_keys);
        let revoke = self.sign_revoke(target_device_pk, new_key_epoch, now_ms, wrapped_keys_hash)?;

        manifest.trusted_devices.retain(|d| d.device_pk != target_device_pk);
        if !manifest.revoked_pks.contains(&target_device_pk) {
            manifest.revoked_pks.push(target_device_pk);
            manifest.revoked_pks.sort();
        }
        manifest.manifest_seq = manifest.manifest_seq.saturating_add(1);
        manifest.min_key_epoch = new_key_epoch;
        manifest.updated_at_ms = now_ms.max(manifest.updated_at_ms);
        self.sign_manifest(manifest)?;

        Ok((revoke, new_group_key, wrapped_keys))
    }

    pub fn sign_register_device(
        &self,
        device_pk: PubKey32,
        device_cert: DeviceCert,
        joined_at_ms: i64,
    ) -> Result<RegisterDevice> {
        if device_cert.room_id != self.room_id || device_cert.device_pk != device_pk {
            return Err(ProtoError::Validation(
                "device_cert does not match room_id or device_pk".to_string(),
            ));
        }
        device_cert.verify()?;
        let sk = self.signing_key()?;
        let digest = register_device_digest(self.room_id, device_pk, &device_cert, joined_at_ms);
        let room_sig = schnorr_sign_digest(&sk, &digest)?;
        Ok(RegisterDevice {
            room_id: self.room_id,
            device_pk,
            device_cert,
            joined_at_ms,
            room_sig,
        })
    }

    pub fn sign_manifest(&self, manifest: &mut RoomManifest) -> Result<()> {
        if manifest.room_id != self.room_id {
            return Err(ProtoError::Validation(
                "cannot sign manifest for a different room_id".to_string(),
            ));
        }
        manifest.trusted_devices.sort_by_key(|d| d.device_pk);
        manifest.revoked_pks.sort();
        manifest.revoked_pks.dedup();
        let sk = self.signing_key()?;
        let digest = room_manifest_digest(manifest);
        manifest.room_sig = schnorr_sign_digest(&sk, &digest)?;
        Ok(())
    }

    /// Sign `wrapped_keys` carried in `WireMessage::SyncManifest` using `room_sk`
    /// over `DOMAIN_ROOM_MANIFEST || room_id || manifest_seq.to_be_bytes() || hash_wrapped_keys(wrapped_keys)`.
    pub fn sign_sync_wrapped_keys(
        &self,
        manifest_seq: u64,
        wrapped_keys: &[WrappedGroupKey],
    ) -> Result<Sig64> {
        let sk = self.signing_key()?;
        let digest = sync_wrapped_keys_digest(self.room_id, manifest_seq, wrapped_keys);
        schnorr_sign_digest(&sk, &digest)
    }
}

/// Canonical digest binding `SyncManifest.wrapped_keys` to `room_id` and `manifest_seq`.
pub fn sync_wrapped_keys_digest(
    room_id: RoomId,
    manifest_seq: u64,
    wrapped_keys: &[WrappedGroupKey],
) -> [u8; 32] {
    let wrapped_hash = hash_wrapped_keys(wrapped_keys);
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_ROOM_MANIFEST);
    hasher.update(room_id.0);
    hasher.update(manifest_seq.to_be_bytes());
    hasher.update(wrapped_hash);
    hasher.finalize().into()
}

/// Verify `SyncManifest.wrapped_keys_sig` under `room_id`.
/// Empty `wrapped_keys` without a signature succeeds; non-empty `wrapped_keys` strictly
/// requires a valid `room_sk` signature over `sync_wrapped_keys_digest`.
pub fn verify_sync_wrapped_keys(
    room_id: RoomId,
    manifest_seq: u64,
    wrapped_keys: &[WrappedGroupKey],
    wrapped_keys_sig: Option<&Sig64>,
) -> Result<()> {
    match (wrapped_keys.is_empty(), wrapped_keys_sig) {
        (true, None) => Ok(()),
        (false, None) => Err(ProtoError::Validation(
            "SyncManifest with non-empty wrapped_keys requires wrapped_keys_sig".to_string(),
        )),
        (_, Some(sig)) => {
            let digest = sync_wrapped_keys_digest(room_id, manifest_seq, wrapped_keys);
            schnorr_verify_digest(room_id.as_pubkey(), &digest, sig)
        }
    }
}

/// Sign a `RoomAssignment` using a coordinator or relay Schnorr `SigningKey`.
pub fn sign_room_assignment_with_key(
    coordinator_sk: &SigningKey,
    room_id: RoomId,
    relay_url: String,
    relay_pk: PubKey32,
    relay_epoch: u64,
    lease_until_ms: i64,
) -> Result<RoomAssignment> {
    let digest = room_assignment_digest(room_id, &relay_url, relay_pk, relay_epoch, lease_until_ms);
    let coordinator_sig = schnorr_sign_digest(coordinator_sk, &digest)?;
    Ok(RoomAssignment {
        room_id,
        relay_url,
        relay_pk,
        relay_epoch,
        lease_until_ms,
        coordinator_sig,
    })
}

pub(crate) fn room_assignment_digest(
    room_id: RoomId,
    relay_url: &str,
    relay_pk: PubKey32,
    relay_epoch: u64,
    lease_until_ms: i64,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_ROOM_ASSIGNMENT);
    hasher.update(room_id.0);
    hasher.update((relay_url.len() as u32).to_be_bytes());
    hasher.update(relay_url.as_bytes());
    hasher.update(relay_pk.0);
    hasher.update(relay_epoch.to_be_bytes());
    hasher.update(lease_until_ms.to_be_bytes());
    hasher.finalize().into()
}

/// Unique per-installation device identity (`device_sk` / `device_pk` Schnorr keypair).
#[derive(Clone)]
pub struct DeviceIdentity {
    device_sk: Zeroizing<[u8; 32]>,
    pub device_pk: PubKey32,
    pub device_id: String,
}

impl fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("device_pk", &self.device_pk)
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl DeviceIdentity {
    pub fn generate() -> Result<Self> {
        let sk = SigningKey::generate_from_rng(&mut os_rng());
        let sk_bytes: [u8; 32] = sk.to_bytes().into();
        Self::from_secret_bytes(sk_bytes)
    }

    pub fn from_secret_bytes(sk_bytes: [u8; 32]) -> Result<Self> {
        let sk = SigningKey::from_slice(&sk_bytes)
            .map_err(|_| ProtoError::Crypto("invalid device signing key bytes"))?;
        let pk_bytes: [u8; 32] = sk.verifying_key().to_bytes().into();
        let device_pk = PubKey32(pk_bytes);
        let device_id = device_pk.to_hex();
        Ok(Self {
            device_sk: Zeroizing::new(sk_bytes),
            device_pk,
            device_id,
        })
    }

    pub fn from_secret_hex(hex_str: &str) -> Result<Self> {
        let bytes = hex::decode(hex_str.trim()).map_err(|e| ProtoError::Hex(e.to_string()))?;
        let actual = bytes.len();
        let arr: [u8; 32] = bytes.try_into().map_err(|_| ProtoError::InvalidKeyLength {
            expected: 32,
            actual,
        })?;
        Self::from_secret_bytes(arr)
    }

    pub fn secret_bytes(&self) -> &[u8; 32] {
        &self.device_sk
    }

    pub fn secret_hex(&self) -> Zeroizing<String> {
        Zeroizing::new(hex::encode(*self.device_sk))
    }

    pub fn signing_key(&self) -> Result<SigningKey> {
        SigningKey::from_slice(&*self.device_sk)
            .map_err(|_| ProtoError::Crypto("invalid stored device signing key"))
    }

    pub fn sign_auth_challenge(
        &self,
        room_id: RoomId,
        nonce: &[u8; 32],
        server_gen: Uuid,
    ) -> Result<Sig64> {
        let sk = self.signing_key()?;
        let digest = auth_challenge_digest(room_id, self.device_pk, nonce, server_gen);
        schnorr_sign_digest(&sk, &digest)
    }

    pub fn sign_transfer_proof(
        &self,
        room_id: RoomId,
        signer_cert: DeviceCert,
        target_device_pk: PubKey32,
        cmd_id: [u8; 16],
        expected_playback_epoch: u64,
        is_recovery: bool,
    ) -> Result<TransferProof> {
        if signer_cert.room_id != room_id {
            return Err(ProtoError::Validation(
                "signer_cert room_id does not match requested room_id".to_string(),
            ));
        }
        self.sign_transfer_proof_with_ts(
            signer_cert,
            target_device_pk,
            cmd_id,
            expected_playback_epoch,
            chrono::Utc::now().timestamp_millis(),
            is_recovery,
        )
    }

    /// Sign a `TransferProof` with an explicit `issued_at_ms` timestamp.
    pub fn sign_transfer_proof_with_ts(
        &self,
        signer_cert: DeviceCert,
        target_device_pk: PubKey32,
        cmd_id: [u8; 16],
        expected_playback_epoch: u64,
        issued_at_ms: i64,
        is_recovery: bool,
    ) -> Result<TransferProof> {
        let room_id = signer_cert.room_id;
        let sk = self.signing_key()?;
        let digest = transfer_proof_digest(
            room_id,
            self.device_pk,
            target_device_pk,
            expected_playback_epoch,
            issued_at_ms,
            &cmd_id,
            is_recovery,
        );
        let signer_sig = schnorr_sign_digest(&sk, &digest)?;
        Ok(TransferProof {
            cmd_id,
            room_id,
            signer_device_pk: self.device_pk,
            signer_cert,
            target_device_pk,
            expected_playback_epoch,
            issued_at_ms,
            is_recovery,
            signer_sig,
        })
    }

    pub fn sign_recovery_claim(
        &self,
        room_id: RoomId,
        server_generation: Uuid,
        last_epoch: u64,
        last_user_action_ms: i64,
        is_playing: bool,
    ) -> Result<Sig64> {
        let sk = self.signing_key()?;
        let digest = recovery_claim_digest(
            room_id,
            self.device_pk,
            server_generation,
            last_epoch,
            last_user_action_ms,
            is_playing,
        );
        schnorr_sign_digest(&sk, &digest)
    }
}

pub fn verify_auth_challenge(
    room_id: RoomId,
    device_pk: PubKey32,
    nonce: &[u8; 32],
    server_gen: Uuid,
    sig: &Sig64,
) -> Result<()> {
    let digest = auth_challenge_digest(room_id, device_pk, nonce, server_gen);
    schnorr_verify_digest(device_pk, &digest, sig)
}

pub fn verify_recovery_claim(
    room_id: RoomId,
    device_pk: PubKey32,
    server_generation: Uuid,
    last_epoch: u64,
    last_user_action_ms: i64,
    is_playing: bool,
    sig: &Sig64,
) -> Result<()> {
    let digest = recovery_claim_digest(
        room_id,
        device_pk,
        server_generation,
        last_epoch,
        last_user_action_ms,
        is_playing,
    );
    schnorr_verify_digest(device_pk, &digest, sig)
}

pub(crate) fn auth_challenge_digest(
    room_id: RoomId,
    device_pk: PubKey32,
    nonce: &[u8; 32],
    server_gen: Uuid,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_AUTH_CHALLENGE);
    hasher.update(room_id.0);
    hasher.update(device_pk.0);
    hasher.update(nonce);
    hasher.update(server_gen.as_bytes());
    hasher.finalize().into()
}

pub(crate) fn recovery_claim_digest(
    room_id: RoomId,
    device_pk: PubKey32,
    server_generation: Uuid,
    last_epoch: u64,
    last_user_action_ms: i64,
    is_playing: bool,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_RECOVERY_CLAIM);
    hasher.update(room_id.0);
    hasher.update(device_pk.0);
    hasher.update(server_generation.as_bytes());
    hasher.update(last_epoch.to_be_bytes());
    hasher.update(last_user_action_ms.to_be_bytes());
    hasher.update([u8::from(is_playing)]);
    hasher.finalize().into()
}

pub(crate) fn transfer_proof_digest(
    room_id: RoomId,
    signer_device_pk: PubKey32,
    target_device_pk: PubKey32,
    expected_playback_epoch: u64,
    issued_at_ms: i64,
    cmd_id: &[u8; 16],
    is_recovery: bool,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_TRANSFER_PROOF);
    hasher.update(room_id.0);
    hasher.update(signer_device_pk.0);
    hasher.update(target_device_pk.0);
    hasher.update(expected_playback_epoch.to_be_bytes());
    hasher.update(issued_at_ms.to_be_bytes());
    hasher.update(cmd_id);
    hasher.update([u8::from(is_recovery)]);
    hasher.finalize().into()
}

fn device_cert_digest(room_id: RoomId, device_pk: PubKey32, issued_at_ms: i64) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_DEVICE_CERT);
    hasher.update(room_id.0);
    hasher.update(device_pk.0);
    hasher.update(issued_at_ms.to_be_bytes());
    hasher.finalize().into()
}

fn revoke_device_digest(
    room_id: RoomId,
    target_device_pk: PubKey32,
    revoked_at_ms: i64,
    new_key_epoch: u32,
    wrapped_keys_hash: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_REVOKE_DEVICE);
    hasher.update(room_id.0);
    hasher.update(target_device_pk.0);
    hasher.update(revoked_at_ms.to_be_bytes());
    hasher.update(new_key_epoch.to_be_bytes());
    hasher.update(wrapped_keys_hash);
    hasher.finalize().into()
}

fn register_device_digest(
    room_id: RoomId,
    device_pk: PubKey32,
    device_cert: &DeviceCert,
    joined_at_ms: i64,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_REGISTER_DEVICE);
    hasher.update(room_id.0);
    hasher.update(device_pk.0);
    hasher.update(device_cert.issued_at_ms.to_be_bytes());
    hasher.update(device_cert.sig.0);
    hasher.update(joined_at_ms.to_be_bytes());
    hasher.finalize().into()
}

/// Certificate binding `device_pk` to `room_id`, signed by `room_sk`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCert {
    pub room_id: RoomId,
    pub device_pk: PubKey32,
    pub issued_at_ms: i64,
    pub sig: Sig64,
}

impl DeviceCert {
    pub fn verify(&self) -> Result<()> {
        let digest = device_cert_digest(self.room_id, self.device_pk, self.issued_at_ms);
        schnorr_verify_digest(self.room_id.as_pubkey(), &digest, &self.sig)
    }
}

/// 32-byte symmetric `XChaCha20-Poly1305` group key for a specific `key_epoch`.
#[derive(Clone)]
pub struct GroupKey {
    pub key_epoch: u32,
    pub key: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for GroupKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupKey")
            .field("key_epoch", &self.key_epoch)
            .finish_non_exhaustive()
    }
}

impl GroupKey {
    pub fn new_random(key_epoch: u32) -> Self {
        let mut key = Zeroizing::new([0u8; 32]);
        os_rng().fill_bytes(&mut *key);
        Self { key_epoch, key }
    }

    pub fn from_bytes(key_epoch: u32, key: [u8; 32]) -> Self {
        Self {
            key_epoch,
            key: Zeroizing::new(key),
        }
    }
}

/// Individual ECDH + HKDF + `XChaCha20-Poly1305` wrapped `GroupKey` for one recipient device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedGroupKey {
    pub recipient_device_pk: PubKey32,
    #[serde(with = "serde_util::hex33")]
    pub ephemeral_pk: [u8; 33],
    #[serde(with = "serde_util::hex24")]
    pub nonce: [u8; 24],
    #[serde(with = "serde_util::hex_vec")]
    pub ciphertext: Vec<u8>,
}

fn key_wrap_salt(room_id: RoomId, new_key_epoch: u32) -> [u8; 36] {
    let mut salt = [0u8; 36];
    salt[..32].copy_from_slice(&room_id.0);
    salt[32..].copy_from_slice(&new_key_epoch.to_be_bytes());
    salt
}

fn key_wrap_aad(room_id: RoomId, new_key_epoch: u32, recipient_device_pk: PubKey32) -> [u8; 68] {
    let mut aad = [0u8; 68];
    aad[..32].copy_from_slice(&room_id.0);
    aad[32..36].copy_from_slice(&new_key_epoch.to_be_bytes());
    aad[36..].copy_from_slice(&recipient_device_pk.0);
    aad
}

/// Wrap `new_group_key` individually for one recipient device via ECDH on `secp256k1`.
pub fn wrap_group_key_for_device(
    room_id: RoomId,
    new_group_key: &GroupKey,
    recipient_device_pk: PubKey32,
) -> Result<WrappedGroupKey> {
    let recipient_point: ProjectivePoint = recipient_device_pk.to_even_y_public_key()?.into();
    let ephem_sk = SecretKey::generate_from_rng(&mut os_rng());
    let ephem_pk_bytes: [u8; 33] = ephem_sk
        .public_key()
        .to_sec1_bytes()
        .as_ref()
        .try_into()
        .map_err(|_| ProtoError::Crypto("unexpected compressed pubkey length"))?;

    let ephem_scalar = *ephem_sk.to_nonzero_scalar();
    let shared_point = recipient_point * ephem_scalar;
    if bool::from(shared_point.is_identity()) {
        return Err(ProtoError::Crypto("ECDH shared point is identity"));
    }
    let shared_x = shared_point.to_affine().x();

    let salt = key_wrap_salt(room_id, new_group_key.key_epoch);
    let wrap_key = hkdf_sha256_array::<32>(&salt, &shared_x, HKDF_KEY_WRAP_INFO)?;
    let cipher = XChaCha20Poly1305::new((&*wrap_key).into());

    let mut nonce = [0u8; 24];
    os_rng().fill_bytes(&mut nonce);
    let aad = key_wrap_aad(room_id, new_group_key.key_epoch, recipient_device_pk);
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &*new_group_key.key,
                aad: &aad,
            },
        )
        .map_err(|_| ProtoError::Crypto("GroupKey wrap encryption failed"))?;

    Ok(WrappedGroupKey {
        recipient_device_pk,
        ephemeral_pk: ephem_pk_bytes,
        nonce,
        ciphertext,
    })
}

/// Wrap `new_group_key` for every recipient device sorted canonically by `PubKey32`.
pub fn wrap_group_key_for_devices(
    room_id: RoomId,
    new_group_key: &GroupKey,
    recipients: &[PubKey32],
) -> Result<Vec<WrappedGroupKey>> {
    let mut sorted = recipients.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut out = Vec::with_capacity(sorted.len());
    for recipient in sorted {
        out.push(wrap_group_key_for_device(room_id, new_group_key, recipient)?);
    }
    Ok(out)
}

/// Unwrap a `WrappedGroupKey` using this device's `DeviceIdentity`.
pub fn unwrap_group_key(
    room_id: RoomId,
    new_key_epoch: u32,
    device: &DeviceIdentity,
    wrapped: &WrappedGroupKey,
) -> Result<GroupKey> {
    if wrapped.recipient_device_pk != device.device_pk {
        return Err(ProtoError::Validation(
            "wrapped key recipient_device_pk does not match this device".to_string(),
        ));
    }
    let ephem_pub = PublicKey::from_sec1_bytes(&wrapped.ephemeral_pk)
        .map_err(|_| ProtoError::Crypto("invalid ephemeral public key in WrappedGroupKey"))?;
    let ephem_point: ProjectivePoint = ephem_pub.into();
    let device_secret = SecretKey::from_slice(device.secret_bytes())
        .map_err(|_| ProtoError::Crypto("invalid device secret key for ECDH"))?;
    let device_scalar = *device_secret.to_nonzero_scalar();
    let shared_point = ephem_point * device_scalar;
    if bool::from(shared_point.is_identity()) {
        return Err(ProtoError::Crypto("ECDH shared point is identity"));
    }
    let shared_x = shared_point.to_affine().x();

    let salt = key_wrap_salt(room_id, new_key_epoch);
    let wrap_key = hkdf_sha256_array::<32>(&salt, &shared_x, HKDF_KEY_WRAP_INFO)?;
    let cipher = XChaCha20Poly1305::new((&*wrap_key).into());
    let aad = key_wrap_aad(room_id, new_key_epoch, device.device_pk);
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                &XNonce::from(wrapped.nonce),
                Payload {
                    msg: &wrapped.ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| ProtoError::Crypto("WrappedGroupKey AEAD decryption failed"))?,
    );

    let key_arr: [u8; 32] = plaintext
        .as_slice()
        .try_into()
        .map_err(|_| ProtoError::Crypto("unwrapped GroupKey has invalid byte length"))?;
    Ok(GroupKey::from_bytes(new_key_epoch, key_arr))
}

/// Canonical SHA-256 hash over sorted `WrappedGroupKey` entries to prevent relay tampering.
pub fn hash_wrapped_keys(wrapped_keys: &[WrappedGroupKey]) -> [u8; 32] {
    let mut sorted: Vec<&WrappedGroupKey> = wrapped_keys.iter().collect();
    sorted.sort_by_key(|k| k.recipient_device_pk);

    let mut hasher = Sha256::new();
    hasher.update((sorted.len() as u32).to_be_bytes());
    for entry in sorted {
        hasher.update(entry.recipient_device_pk.0);
        hasher.update(entry.ephemeral_pk);
        hasher.update(entry.nonce);
        hasher.update((entry.ciphertext.len() as u32).to_be_bytes());
        hasher.update(&entry.ciphertext);
    }
    hasher.finalize().into()
}

/// Signed room-level device revocation command triggering `GroupKey` rotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeDevice {
    pub room_id: RoomId,
    pub target_device_pk: PubKey32,
    pub revoked_at_ms: i64,
    pub new_key_epoch: u32,
    #[serde(with = "serde_util::hex32")]
    pub wrapped_keys_hash: [u8; 32],
    pub room_sig: Sig64,
}

impl RevokeDevice {
    pub fn verify_signature(&self) -> Result<()> {
        let digest = revoke_device_digest(
            self.room_id,
            self.target_device_pk,
            self.revoked_at_ms,
            self.new_key_epoch,
            &self.wrapped_keys_hash,
        );
        schnorr_verify_digest(self.room_id.as_pubkey(), &digest, &self.room_sig)
    }

    pub fn verify(&self, wrapped_keys: &[WrappedGroupKey]) -> Result<()> {
        self.verify_signature()?;
        let computed = hash_wrapped_keys(wrapped_keys);
        if computed != self.wrapped_keys_hash {
            return Err(ProtoError::Validation(
                "wrapped_keys_hash mismatch on RevokeDevice".to_string(),
            ));
        }
        Ok(())
    }
}

/// Signed registration message announced when a device joins a room via Auto-Join, QR, or SPAKE2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterDevice {
    pub room_id: RoomId,
    pub device_pk: PubKey32,
    pub device_cert: DeviceCert,
    pub joined_at_ms: i64,
    pub room_sig: Sig64,
}

impl RegisterDevice {
    pub fn verify(&self) -> Result<()> {
        if self.device_cert.room_id != self.room_id || self.device_cert.device_pk != self.device_pk {
            return Err(ProtoError::Validation(
                "RegisterDevice cert mismatch".to_string(),
            ));
        }
        self.device_cert.verify()?;
        let digest = register_device_digest(
            self.room_id,
            self.device_pk,
            &self.device_cert,
            self.joined_at_ms,
        );
        schnorr_verify_digest(self.room_id.as_pubkey(), &digest, &self.room_sig)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedDeviceEntry {
    pub device_pk: PubKey32,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub cert: DeviceCert,
    pub added_at_ms: i64,
}

/// Signed E2E room membership and revocation manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomManifest {
    pub room_id: RoomId,
    pub manifest_seq: u64,
    pub min_key_epoch: u32,
    pub trusted_devices: Vec<TrustedDeviceEntry>,
    pub revoked_pks: Vec<PubKey32>,
    pub updated_at_ms: i64,
    pub room_sig: Sig64,
}

fn validate_trusted_devices(
    room_id: RoomId,
    trusted_devices: &[TrustedDeviceEntry],
    revoked_set: Option<&HashSet<PubKey32>>,
) -> Result<()> {
    let mut seen_pks = HashSet::with_capacity(trusted_devices.len());
    for entry in trusted_devices {
        if !seen_pks.insert(entry.device_pk) {
            return Err(ProtoError::Validation(
                "RoomManifest contains duplicate trusted device_pk".to_string(),
            ));
        }
        if entry.cert.room_id != room_id || entry.cert.device_pk != entry.device_pk {
            return Err(ProtoError::Validation(
                "TrustedDeviceEntry cert does not match room/device".to_string(),
            ));
        }
        if let Some(revoked) = revoked_set
            && revoked.contains(&entry.device_pk)
        {
            return Err(ProtoError::Validation(
                "RoomManifest lists a revoked key as trusted".to_string(),
            ));
        }
        entry.cert.verify()?;
    }
    Ok(())
}

impl RoomManifest {
    pub fn new_signed(
        room: &RoomIdentity,
        initial_devices: Vec<TrustedDeviceEntry>,
        updated_at_ms: i64,
    ) -> Result<Self> {
        let room_id = room.room_id();
        validate_trusted_devices(room_id, &initial_devices, None)?;
        let mut manifest = Self {
            room_id,
            manifest_seq: 1,
            min_key_epoch: 1,
            trusted_devices: initial_devices,
            revoked_pks: Vec::new(),
            updated_at_ms,
            room_sig: Sig64::default(),
        };
        room.sign_manifest(&mut manifest)?;
        Ok(manifest)
    }

    pub fn verify(&self) -> Result<()> {
        if self.min_key_epoch == 0 {
            return Err(ProtoError::Validation(
                "RoomManifest min_key_epoch must be >= 1".to_string(),
            ));
        }
        let revoked_set: HashSet<PubKey32> = self.revoked_pks.iter().copied().collect();
        validate_trusted_devices(self.room_id, &self.trusted_devices, Some(&revoked_set))?;
        let digest = room_manifest_digest(self);
        schnorr_verify_digest(self.room_id.as_pubkey(), &digest, &self.room_sig)
    }

    pub fn is_revoked(&self, device_pk: &PubKey32) -> bool {
        self.revoked_pks.contains(device_pk)
    }

    /// Validate an incoming `RevokeDevice` against this manifest, enforcing strictly
    /// increasing `new_key_epoch > self.min_key_epoch` and `wrapped_keys_hash` integrity.
    pub fn validate_revoke(
        &self,
        revoke: &RevokeDevice,
        wrapped_keys: &[WrappedGroupKey],
    ) -> Result<()> {
        if revoke.room_id != self.room_id {
            return Err(ProtoError::Validation(
                "RevokeDevice room_id mismatch".to_string(),
            ));
        }
        if revoke.new_key_epoch <= self.min_key_epoch {
            return Err(ProtoError::Validation(format!(
                "RevokeDevice new_key_epoch {} must strictly exceed manifest min_key_epoch {}",
                revoke.new_key_epoch, self.min_key_epoch
            )));
        }
        revoke.verify(wrapped_keys)
    }

    /// Deterministically fold a verified `RegisterDevice` into this manifest and re-sign.
    /// Returns `Ok(true)` if the manifest changed, `Ok(false)` if already present.
    pub fn fold_register_device(
        &mut self,
        room: &RoomIdentity,
        reg: &RegisterDevice,
        device_name: String,
        device_kind: DeviceKind,
        now_ms: i64,
    ) -> Result<bool> {
        if reg.room_id != self.room_id {
            return Err(ProtoError::Validation(
                "RegisterDevice room_id mismatch".to_string(),
            ));
        }
        reg.verify()?;
        if self.is_revoked(&reg.device_pk) {
            return Err(ProtoError::RevokedDevice(reg.device_pk.to_hex()));
        }
        if let Some(existing) = self
            .trusted_devices
            .iter_mut()
            .find(|d| d.device_pk == reg.device_pk)
        {
            if existing.device_name == device_name && existing.device_kind == device_kind {
                return Ok(false);
            }
            existing.device_name = device_name;
            existing.device_kind = device_kind;
        } else {
            self.trusted_devices.push(TrustedDeviceEntry {
                device_pk: reg.device_pk,
                device_name,
                device_kind,
                cert: reg.device_cert.clone(),
                added_at_ms: reg.joined_at_ms,
            });
        }
        self.manifest_seq = self.manifest_seq.saturating_add(1);
        self.updated_at_ms = now_ms.max(self.updated_at_ms);
        room.sign_manifest(self)?;
        Ok(true)
    }
}

fn room_manifest_digest(manifest: &RoomManifest) -> [u8; 32] {
    let mut sorted_trusted: Vec<&TrustedDeviceEntry> = manifest.trusted_devices.iter().collect();
    sorted_trusted.sort_by_key(|d| d.device_pk);

    let mut sorted_revoked = manifest.revoked_pks.clone();
    sorted_revoked.sort();
    sorted_revoked.dedup();

    let mut hasher = Sha256::new();
    hasher.update(DOMAIN_ROOM_MANIFEST);
    hasher.update(manifest.room_id.0);
    hasher.update(manifest.manifest_seq.to_be_bytes());
    hasher.update(manifest.min_key_epoch.to_be_bytes());
    hasher.update(manifest.updated_at_ms.to_be_bytes());
    hasher.update((sorted_trusted.len() as u32).to_be_bytes());
    for entry in sorted_trusted {
        hasher.update(entry.device_pk.0);
        hasher.update((entry.device_name.len() as u32).to_be_bytes());
        hasher.update(entry.device_name.as_bytes());
        hasher.update([entry.device_kind.as_tag_byte()]);
        hasher.update(entry.cert.issued_at_ms.to_be_bytes());
        hasher.update(entry.cert.sig.0);
        hasher.update(entry.added_at_ms.to_be_bytes());
    }
    hasher.update((sorted_revoked.len() as u32).to_be_bytes());
    for pk in sorted_revoked {
        hasher.update(pk.0);
    }
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_cert_sign_verify_and_tamper_rejection() {
        let room = RoomIdentity::generate().unwrap();
        let other_room = RoomIdentity::generate().unwrap();
        let dev = DeviceIdentity::generate().unwrap();

        let cert = room.sign_device_cert(dev.device_pk, 1_700_000_000_000).unwrap();
        assert!(cert.verify().is_ok());

        let mut wrong_room = cert.clone();
        wrong_room.room_id = other_room.room_id();
        assert!(wrong_room.verify().is_err());

        let mut tampered_pk = cert.clone();
        tampered_pk.device_pk.0[0] ^= 0xff;
        assert!(tampered_pk.verify().is_err());

        let mut tampered_ts = cert;
        tampered_ts.issued_at_ms += 1;
        assert!(tampered_ts.verify().is_err());
    }

    #[test]
    fn ecdh_group_key_wrap_handles_arbitrary_random_schnorr_keys() {
        // Run across 32 random DeviceIdentity keys to exercise both even and odd Y scalar parities.
        let room = RoomIdentity::generate().unwrap();
        let mut recipients = Vec::new();
        let mut devices = Vec::new();
        for _ in 0..32 {
            let d = DeviceIdentity::generate().unwrap();
            recipients.push(d.device_pk);
            devices.push(d);
        }

        let new_key = GroupKey::new_random(2);
        let wrapped = wrap_group_key_for_devices(room.room_id(), &new_key, &recipients).unwrap();
        assert_eq!(wrapped.len(), 32);

        for d in &devices {
            let w = wrapped
                .iter()
                .find(|entry| entry.recipient_device_pk == d.device_pk)
                .unwrap();
            let unwrapped = unwrap_group_key(room.room_id(), 2, d, w).unwrap();
            assert_eq!(unwrapped.key_epoch, 2);
            assert_eq!(*unwrapped.key, *new_key.key);
        }

        // Wrong recipient must fail unwrap
        let wrong = &devices[0];
        let other_w = wrapped
            .iter()
            .find(|entry| entry.recipient_device_pk != wrong.device_pk)
            .unwrap();
        assert!(unwrap_group_key(room.room_id(), 2, wrong, other_w).is_err());
    }

    #[test]
    fn revoke_device_rotates_key_updates_manifest_and_detects_tampering() {
        let room = RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let dev_c = DeviceIdentity::generate().unwrap();

        let entries = vec![
            TrustedDeviceEntry {
                device_pk: dev_a.device_pk,
                device_name: "A".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: room.sign_device_cert(dev_a.device_pk, 100).unwrap(),
                added_at_ms: 100,
            },
            TrustedDeviceEntry {
                device_pk: dev_b.device_pk,
                device_name: "B".to_string(),
                device_kind: DeviceKind::Android,
                cert: room.sign_device_cert(dev_b.device_pk, 100).unwrap(),
                added_at_ms: 100,
            },
            TrustedDeviceEntry {
                device_pk: dev_c.device_pk,
                device_name: "C".to_string(),
                device_kind: DeviceKind::Ios,
                cert: room.sign_device_cert(dev_c.device_pk, 100).unwrap(),
                added_at_ms: 100,
            },
        ];

        let mut manifest = RoomManifest::new_signed(&room, entries, 100).unwrap();
        assert!(manifest.verify().is_ok());

        let (revoke, new_key, wrapped) = room
            .revoke_device_and_rotate(&mut manifest, dev_c.device_pk, 2, 200)
            .unwrap();
        assert!(revoke.verify(&wrapped).is_ok());
        assert!(manifest.verify().is_ok());
        assert_eq!(manifest.min_key_epoch, 2);
        assert!(manifest.is_revoked(&dev_c.device_pk));
        assert_eq!(wrapped.len(), 2);

        // Revoked C has no wrapped key and cannot unwrap A/B's entries
        assert!(wrapped.iter().all(|w| w.recipient_device_pk != dev_c.device_pk));
        for w in &wrapped {
            assert!(unwrap_group_key(room.room_id(), 2, &dev_c, w).is_err());
        }

        // A and B unwrap identical new key
        let w_a = wrapped
            .iter()
            .find(|w| w.recipient_device_pk == dev_a.device_pk)
            .unwrap();
        let k_a = unwrap_group_key(room.room_id(), 2, &dev_a, w_a).unwrap();
        assert_eq!(*k_a.key, *new_key.key);

        // Tampering wrapped_keys fails hash check
        let mut stripped = wrapped.clone();
        stripped.pop();
        assert!(revoke.verify(&stripped).is_err());

        // Folding RegisterDevice for a revoked key is rejected
        let reg_c = room
            .sign_register_device(
                dev_c.device_pk,
                room.sign_device_cert(dev_c.device_pk, 300).unwrap(),
                300,
            )
            .unwrap();
        assert!(
            manifest
                .fold_register_device(&room, &reg_c, "C".to_string(), DeviceKind::Ios, 300)
                .is_err()
        );

        // Reusing an existing or lower key_epoch must be rejected strictly (> min_key_epoch)
        assert!(
            room.revoke_device_and_rotate(&mut manifest, dev_b.device_pk, 2, 350)
                .is_err()
        );
        let stale_revoke = room
            .sign_revoke(dev_b.device_pk, 2, 350, hash_wrapped_keys(&wrapped))
            .unwrap();
        assert!(manifest.validate_revoke(&stale_revoke, &wrapped).is_err());
    }

    #[test]
    fn sync_wrapped_keys_signature_validates_and_rejects_tampering() {
        let room = RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let gk = room.initial_group_key().unwrap();

        // Empty wrapped_keys with None is allowed
        assert!(verify_sync_wrapped_keys(room.room_id(), 1, &[], None).is_ok());

        let wrapped = wrap_group_key_for_devices(room.room_id(), &gk, &[dev_a.device_pk]).unwrap();
        // Non-empty wrapped_keys without signature must be rejected
        assert!(verify_sync_wrapped_keys(room.room_id(), 2, &wrapped, None).is_err());

        let sig = room.sign_sync_wrapped_keys(2, &wrapped).unwrap();
        assert!(verify_sync_wrapped_keys(room.room_id(), 2, &wrapped, Some(&sig)).is_ok());

        // Wrong manifest_seq fails
        assert!(verify_sync_wrapped_keys(room.room_id(), 3, &wrapped, Some(&sig)).is_err());

        // Tampered wrapped key fails
        let mut tampered = wrapped.clone();
        tampered[0].ciphertext[0] ^= 0xff;
        assert!(verify_sync_wrapped_keys(room.room_id(), 2, &tampered, Some(&sig)).is_err());
    }

    #[test]
    fn sync_secret_derivation_is_deterministic() {
        let r1 = RoomIdentity::from_sync_secret(b"my-nostr-sync-secret").unwrap();
        let r2 = RoomIdentity::from_sync_secret(b"my-nostr-sync-secret").unwrap();
        assert_eq!(r1.room_id(), r2.room_id());
        assert_eq!(
            *r1.initial_group_key().unwrap().key,
            *r2.initial_group_key().unwrap().key
        );
    }

    #[test]
    fn manifest_rejects_duplicate_trusted_devices_and_keeps_monotonic_updated_at() {
        let room = RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let entry_a = TrustedDeviceEntry {
            device_pk: dev_a.device_pk,
            device_name: "A".to_string(),
            device_kind: DeviceKind::Desktop,
            cert: room.sign_device_cert(dev_a.device_pk, 500).unwrap(),
            added_at_ms: 500,
        };
        let entry_b = TrustedDeviceEntry {
            device_pk: dev_b.device_pk,
            device_name: "B".to_string(),
            device_kind: DeviceKind::Android,
            cert: room.sign_device_cert(dev_b.device_pk, 500).unwrap(),
            added_at_ms: 500,
        };

        assert!(RoomManifest::new_signed(&room, vec![entry_a.clone(), entry_a.clone()], 500).is_err());

        let mut dup_manifest = RoomManifest {
            room_id: room.room_id(),
            manifest_seq: 1,
            min_key_epoch: 1,
            trusted_devices: vec![entry_a.clone(), entry_a.clone()],
            revoked_pks: Vec::new(),
            updated_at_ms: 500,
            room_sig: Sig64::default(),
        };
        room.sign_manifest(&mut dup_manifest).unwrap();
        assert!(dup_manifest.verify().is_err());

        let mut bad_cert_entry = entry_a.clone();
        bad_cert_entry.cert.issued_at_ms += 1;
        assert!(RoomManifest::new_signed(&room, vec![bad_cert_entry], 500).is_err());

        let mut valid_manifest = RoomManifest::new_signed(&room, vec![entry_a, entry_b], 500).unwrap();
        room.revoke_device_and_rotate(&mut valid_manifest, dev_b.device_pk, 2, 100)
            .unwrap();
        assert_eq!(valid_manifest.updated_at_ms, 500);
    }
}
