use crate::settings::{
    config_dir, is_portable_or_override_storage, write_private_file, CloudSyncBackend,
    CloudSyncConfig,
};
use anyhow::Result;
use noctune_connect_proto::{
    hkdf_sha256_array, DeviceCert, DeviceIdentity, RoomManifest, HKDF_ROOM_SK_INFO,
    HKDF_SYNC_DERIVE_SALT,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};

const HOOK_MAGIC: &[u8] = b"NCTN_CONNECT_HOOK\x01";

#[cfg(target_os = "windows")]
const DPAPI_MAGIC: &[u8] = b"NCTN_CONNECT_DPAPI\x01";

#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "ru.nexys.noctune.connect";
#[cfg(target_os = "macos")]
const KEYCHAIN_ACCOUNT: &str = "secrets_v2";

#[cfg(target_os = "linux")]
const SECRET_TOOL_SERVICE_VAL: &str = "noctune-connect";
#[cfg(target_os = "linux")]
const SECRET_TOOL_ACCOUNT_VAL: &str = "secrets_v2";

/// Platform keystore/keychain cipher hook registered by `noctune-mobile` (Android Keystore /
/// iOS Keychain) before `PlayerCore::start()`.
pub trait ConnectVaultCipher: Send + Sync {
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>>;
    fn open(&self, ciphertext: &[u8]) -> Result<Vec<u8>>;
}

static VAULT_CIPHER_HOOK: OnceLock<Arc<dyn ConnectVaultCipher>> = OnceLock::new();
static VAULT_IO_LOCK: Mutex<()> = Mutex::new(());
static NEXT_VAULT_REV: AtomicU64 = AtomicU64::new(1);

fn lock_vault_io() -> MutexGuard<'static, ()> {
    VAULT_IO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Register a process-wide platform vault cipher (Android Keystore AES-GCM or iOS Keychain).
pub fn set_connect_vault_hooks(cipher: Arc<dyn ConnectVaultCipher>) {
    let _ = VAULT_CIPHER_HOOK.set(cipher);
}

/// Serialized device keypair persisted inside [`ConnectSecretsBlob`].
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDeviceIdentity {
    #[serde(default)]
    pub device_sk_hex: String,
    #[serde(default)]
    pub device_pk_hex: String,
}

impl Drop for StoredDeviceIdentity {
    fn drop(&mut self) {
        self.device_sk_hex.zeroize();
    }
}

impl std::fmt::Debug for StoredDeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredDeviceIdentity")
            .field(
                "device_sk_hex",
                &if self.device_sk_hex.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("device_pk_hex", &self.device_pk_hex)
            .finish()
    }
}

impl StoredDeviceIdentity {
    pub fn from_device_identity(id: &DeviceIdentity) -> Self {
        Self {
            device_sk_hex: hex::encode(id.secret_bytes()),
            device_pk_hex: hex::encode(id.device_pk.0),
        }
    }

    pub fn to_device_identity(&self) -> Result<DeviceIdentity> {
        let sk_bytes = decode_hex32(&self.device_sk_hex)?;
        let identity = DeviceIdentity::from_secret_bytes(*sk_bytes)?;
        if !self.device_pk_hex.is_empty()
            && !self
                .device_pk_hex
                .trim()
                .eq_ignore_ascii_case(&identity.device_id)
        {
            anyhow::bail!("device_pk_hex does not match device_sk_hex");
        }
        Ok(identity)
    }

    pub fn is_valid(&self) -> bool {
        self.to_device_identity().is_ok()
    }
}

/// Serialized group symmetric key epoch persisted inside [`ConnectSecretsBlob`].
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredGroupKey {
    #[serde(default)]
    pub key_epoch: u32,
    #[serde(default)]
    pub key_hex: String,
}

impl Drop for StoredGroupKey {
    fn drop(&mut self) {
        self.key_hex.zeroize();
    }
}

impl std::fmt::Debug for StoredGroupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredGroupKey")
            .field("key_epoch", &self.key_epoch)
            .field(
                "key_hex",
                &if self.key_hex.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .finish()
    }
}

/// Encrypted/protected Noctune Connect secret material stored outside `settings.json` and
/// outside `NoctuneBackup` / Cloud Sync.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ConnectSecretsBlob {
    #[serde(default)]
    pub device_identity: StoredDeviceIdentity,
    #[serde(default)]
    pub room_secret_hex: Option<String>,
    #[serde(default)]
    pub device_cert: Option<DeviceCert>,
    #[serde(default)]
    pub group_keys: Vec<StoredGroupKey>,
    #[serde(default)]
    pub room_manifest: Option<RoomManifest>,
    #[serde(default)]
    pub persisted_last_seq: u64,
}

impl Drop for ConnectSecretsBlob {
    fn drop(&mut self) {
        if let Some(ref mut secret) = self.room_secret_hex {
            secret.zeroize();
        }
    }
}

impl std::fmt::Debug for ConnectSecretsBlob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let epochs: Vec<u32> = self.group_keys.iter().map(|k| k.key_epoch).collect();
        f.debug_struct("ConnectSecretsBlob")
            .field("device_identity", &self.device_identity)
            .field("has_room_secret", &self.room_secret_hex.is_some())
            .field("has_device_cert", &self.device_cert.is_some())
            .field("group_key_epochs", &epochs)
            .field("has_room_manifest", &self.room_manifest.is_some())
            .field("persisted_last_seq", &self.persisted_last_seq)
            .finish()
    }
}

impl ConnectSecretsBlob {
    pub fn new_fresh() -> Result<Self> {
        let id = DeviceIdentity::generate()?;
        Ok(Self {
            device_identity: StoredDeviceIdentity::from_device_identity(&id),
            room_secret_hex: None,
            device_cert: None,
            group_keys: Vec::new(),
            room_manifest: None,
            persisted_last_seq: 0,
        })
    }

    pub fn device_identity(&self) -> Result<DeviceIdentity> {
        self.device_identity.to_device_identity()
    }

    pub fn device_id(&self) -> Option<String> {
        self.device_identity().ok().map(|id| id.device_id)
    }

    pub fn room_secret(&self) -> Option<Zeroizing<[u8; 32]>> {
        let raw = self.room_secret_hex.as_deref()?;
        decode_hex32(raw).ok()
    }

    pub fn set_room_secret(&mut self, secret: &[u8; 32]) {
        if let Some(ref mut prev) = self.room_secret_hex {
            prev.zeroize();
        }
        self.room_secret_hex = Some(hex::encode(secret));
    }

    pub fn clear_room(&mut self) {
        if let Some(ref mut prev) = self.room_secret_hex {
            prev.zeroize();
        }
        self.room_secret_hex = None;
        self.device_cert = None;
        self.group_keys.clear();
        self.room_manifest = None;
    }

    pub fn upsert_group_key(&mut self, key_epoch: u32, key: &[u8; 32]) {
        let encoded = hex::encode(key);
        if let Some(existing) = self
            .group_keys
            .iter_mut()
            .find(|k| k.key_epoch == key_epoch)
        {
            existing.key_hex.zeroize();
            existing.key_hex = encoded;
        } else {
            self.group_keys.push(StoredGroupKey {
                key_epoch,
                key_hex: encoded,
            });
            self.group_keys.sort_by_key(|k| k.key_epoch);
        }
    }

    pub fn latest_group_key(&self) -> Option<(u32, Zeroizing<[u8; 32]>)> {
        self.group_keys
            .iter()
            .filter_map(|k| decode_hex32(&k.key_hex).ok().map(|bytes| (k.key_epoch, bytes)))
            .max_by_key(|(epoch, _)| *epoch)
    }

    pub fn group_key_for_epoch(&self, epoch: u32) -> Option<Zeroizing<[u8; 32]>> {
        self.group_keys
            .iter()
            .find(|k| k.key_epoch == epoch)
            .and_then(|k| decode_hex32(&k.key_hex).ok())
    }

    fn is_valid(&self) -> bool {
        if !self.device_identity.is_valid() {
            return false;
        }
        if let Some(ref room_hex) = self.room_secret_hex
            && decode_hex32(room_hex).is_err()
        {
            return false;
        }
        for gk in &self.group_keys {
            if decode_hex32(&gk.key_hex).is_err() {
                return false;
            }
        }
        true
    }
}

pub fn connect_secrets_path() -> PathBuf {
    config_dir().join("connect_secrets.json")
}

/// Derive a deterministic 256-bit `room_secret` from an active [`CloudSyncConfig`] using
/// RFC 5869 HKDF-SHA256 and [`HKDF_SYNC_DERIVE_SALT`].
///
/// Devices configured with the same Cloud Sync secret automatically compute the identical
/// `room_secret` and `room_id`, enabling zero-QR room linking.
pub fn derive_room_secret_from_sync(sync: &CloudSyncConfig) -> Option<Zeroizing<[u8; 32]>> {
    if !sync.is_configured() {
        return None;
    }

    let mut ikm = Zeroizing::new(Vec::<u8>::with_capacity(128));
    match sync.backend {
        CloudSyncBackend::Disabled => return None,
        CloudSyncBackend::Nostr => {
            let key = sync.nostr_sync_key.trim();
            if key.is_empty() {
                return None;
            }
            ikm.extend_from_slice(b"nostr");
            push_len_prefixed(&mut ikm, key.as_bytes());
        }
        CloudSyncBackend::WebDav => {
            let url = sync.webdav_url.trim().trim_end_matches('/');
            let user = sync.webdav_username.trim();
            let pass = sync.webdav_password.as_bytes();
            if url.is_empty() || user.is_empty() || pass.is_empty() {
                return None;
            }
            ikm.extend_from_slice(b"webdav");
            push_len_prefixed(&mut ikm, url.as_bytes());
            push_len_prefixed(&mut ikm, user.as_bytes());
            push_len_prefixed(&mut ikm, pass);
        }
    }

    hkdf_sha256_array::<32>(HKDF_SYNC_DERIVE_SALT, &ikm, HKDF_ROOM_SK_INFO).ok()
}

fn push_len_prefixed(buf: &mut Vec<u8>, data: &[u8]) {
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(data);
}

fn decode_hex32(raw: &str) -> Result<Zeroizing<[u8; 32]>> {
    let trimmed = raw.trim();
    let decoded = Zeroizing::new(hex::decode(trimmed)?);
    if decoded.len() != 32 {
        anyhow::bail!("expected 32 bytes, got {}", decoded.len());
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&decoded);
    Ok(out)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct VaultStamp {
    saved_at_ms: u64,
    rev: u64,
}

#[derive(Serialize)]
struct VersionedVaultRef<'a> {
    #[serde(flatten)]
    blob: &'a ConnectSecretsBlob,
    vault_saved_at_ms: u64,
    vault_rev: u64,
}

#[derive(Deserialize)]
struct VaultStampOnly {
    #[serde(default)]
    vault_saved_at_ms: u64,
    #[serde(default)]
    vault_rev: u64,
}

fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn next_vault_stamp(prev: VaultStamp) -> VaultStamp {
    let now_ms = current_unix_ms();
    let local_rev = NEXT_VAULT_REV.fetch_add(1, Ordering::Relaxed);
    let rev = local_rev.max(prev.rev.saturating_add(1));
    NEXT_VAULT_REV.fetch_max(rev.saturating_add(1), Ordering::Relaxed);
    VaultStamp {
        saved_at_ms: now_ms.max(prev.saved_at_ms),
        rev,
    }
}

fn file_starts_with_hook_magic(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; HOOK_MAGIC.len()];
    file.read_exact(&mut header).is_ok() && header.as_slice() == HOOK_MAGIC
}

enum VaultReadResult {
    Found(Box<ConnectSecretsBlob>, VaultStamp),
    Missing,
    HookUnavailable(String),
    Corrupt(String),
}

trait KeyringBackend {
    fn store(&self, bytes: &[u8]) -> bool;
    fn load(&self) -> Option<Zeroizing<Vec<u8>>>;
    fn clear(&self) -> bool;
}

struct SystemKeyring;

impl KeyringBackend for SystemKeyring {
    fn store(&self, bytes: &[u8]) -> bool {
        try_store_os_keyring(bytes)
    }

    fn load(&self) -> Option<Zeroizing<Vec<u8>>> {
        try_load_os_keyring()
    }

    fn clear(&self) -> bool {
        clear_os_keyring()
    }
}

fn keyring_for(allow_keyring: bool) -> Option<&'static dyn KeyringBackend> {
    allow_keyring.then_some(&SystemKeyring)
}

fn use_default_os_keyring(path: &Path) -> bool {
    !is_portable_or_override_storage() && path == connect_secrets_path()
}

/// Load existing Connect secrets if present and valid. Returns `None` if missing, if a
/// hook-sealed vault is encountered before [`set_connect_vault_hooks`] has been called
/// (leaving the vault untouched), or if the stored blob was corrupt (quarantining unreadable
/// blobs safely without panicking).
pub fn load_connect_secrets() -> Option<ConnectSecretsBlob> {
    let _guard = lock_vault_io();
    let path = connect_secrets_path();
    let hook = VAULT_CIPHER_HOOK.get().map(Arc::as_ref);
    let keyring = keyring_for(hook.is_none() && use_default_os_keyring(&path));
    match read_vault_at(&path, hook, keyring) {
        VaultReadResult::Found(blob, _) => Some(*blob),
        VaultReadResult::Missing => None,
        VaultReadResult::HookUnavailable(reason) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Connect vault requires registered ConnectVaultCipher; leaving vault untouched"
            );
            None
        }
        VaultReadResult::Corrupt(reason) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Connect vault corrupted or invalidated; clearing unreadable state"
            );
            quarantine_corrupt_vault(&path, keyring);
            None
        }
    }
}

/// Load existing Connect secrets, recovering gracefully from corruption by regenerating a fresh
/// `DeviceIdentity` and automatically deriving `room_secret` from [`CloudSyncConfig`] when
/// configured. Returns an error without quarantining or overwriting if a hook-sealed vault is
/// present before [`set_connect_vault_hooks`] has been called.
pub fn load_or_init_connect_secrets() -> Result<ConnectSecretsBlob> {
    let sync = CloudSyncConfig::load();
    let sync_opt = sync.is_configured().then_some(&sync);
    let _guard = lock_vault_io();
    let path = connect_secrets_path();
    let hook = VAULT_CIPHER_HOOK.get().map(Arc::as_ref);
    let keyring = keyring_for(hook.is_none() && use_default_os_keyring(&path));
    let (blob, _) = load_or_init_at_with_hook(&path, sync_opt, hook, keyring)?;
    Ok(blob)
}

pub fn save_connect_secrets(blob: &ConnectSecretsBlob) -> Result<()> {
    let _guard = lock_vault_io();
    let path = connect_secrets_path();
    let hook = VAULT_CIPHER_HOOK.get().map(Arc::as_ref);
    let keyring = keyring_for(hook.is_none() && use_default_os_keyring(&path));
    save_to_path_with_hook(&path, blob, hook, keyring)
}

pub fn clear_connect_secrets() -> Result<()> {
    let _guard = lock_vault_io();
    let path = connect_secrets_path();
    if let Some(keyring) =
        keyring_for(VAULT_CIPHER_HOOK.get().is_none() && use_default_os_keyring(&path))
        && !keyring.clear()
    {
        tracing::warn!(
            path = %path.display(),
            "OS keyring clear failed during clear_connect_secrets; entry may persist"
        );
    }
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn load_connect_secrets_from_path(path: &Path) -> Option<ConnectSecretsBlob> {
    let _guard = lock_vault_io();
    let hook = VAULT_CIPHER_HOOK.get().map(Arc::as_ref);
    match read_vault_at(path, hook, None) {
        VaultReadResult::Found(blob, _) => Some(*blob),
        VaultReadResult::Missing => None,
        VaultReadResult::HookUnavailable(reason) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Connect vault file requires registered ConnectVaultCipher; leaving vault untouched"
            );
            None
        }
        VaultReadResult::Corrupt(reason) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Connect vault file corrupted or invalidated; quarantining"
            );
            quarantine_corrupt_vault(path, None);
            None
        }
    }
}

pub fn save_connect_secrets_to_path(path: &Path, blob: &ConnectSecretsBlob) -> Result<()> {
    let _guard = lock_vault_io();
    let hook = VAULT_CIPHER_HOOK.get().map(Arc::as_ref);
    save_to_path_with_hook(path, blob, hook, None)
}

/// Load or initialize a vault file at an explicit path (bypassing global OS keyrings so callers
/// and tests stay strictly isolated), returning `(blob, recovered_from_corruption)`.
pub fn load_or_init_connect_secrets_at(
    path: &Path,
    sync: Option<&CloudSyncConfig>,
) -> Result<(ConnectSecretsBlob, bool)> {
    let _guard = lock_vault_io();
    let hook = VAULT_CIPHER_HOOK.get().map(Arc::as_ref);
    load_or_init_at_with_hook(path, sync, hook, None)
}

fn load_or_init_at_with_hook(
    path: &Path,
    sync: Option<&CloudSyncConfig>,
    hook: Option<&dyn ConnectVaultCipher>,
    keyring: Option<&dyn KeyringBackend>,
) -> Result<(ConnectSecretsBlob, bool)> {
    let mut recovered = false;
    let mut dirty = false;
    let (mut blob, prev_stamp) = match read_vault_at(path, hook, keyring) {
        VaultReadResult::Found(b, stamp) => (*b, stamp),
        VaultReadResult::Missing => {
            dirty = true;
            (ConnectSecretsBlob::new_fresh()?, VaultStamp::default())
        }
        VaultReadResult::HookUnavailable(reason) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Connect vault requires registered ConnectVaultCipher; refusing to quarantine or overwrite"
            );
            anyhow::bail!("{reason}");
        }
        VaultReadResult::Corrupt(reason) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Connect secrets decryption/parse failed; regenerating fresh DeviceIdentity"
            );
            quarantine_corrupt_vault(path, keyring);
            recovered = true;
            dirty = true;
            (ConnectSecretsBlob::new_fresh()?, VaultStamp::default())
        }
    };

    if blob.room_secret_hex.is_none()
        && let Some(sync_cfg) = sync
        && let Some(derived) = derive_room_secret_from_sync(sync_cfg)
    {
        blob.set_room_secret(&derived);
        dirty = true;
    }

    if dirty {
        save_to_path_with_stamp(path, &blob, hook, keyring, prev_stamp)?;
    }

    Ok((blob, recovered))
}

fn save_to_path_with_hook(
    path: &Path,
    blob: &ConnectSecretsBlob,
    hook: Option<&dyn ConnectVaultCipher>,
    keyring: Option<&dyn KeyringBackend>,
) -> Result<()> {
    save_to_path_with_stamp(path, blob, hook, keyring, VaultStamp::default())
}

fn save_to_path_with_stamp(
    path: &Path,
    blob: &ConnectSecretsBlob,
    hook: Option<&dyn ConnectVaultCipher>,
    keyring: Option<&dyn KeyringBackend>,
    prev_stamp: VaultStamp,
) -> Result<()> {
    if !blob.is_valid() {
        anyhow::bail!("refusing to persist invalid ConnectSecretsBlob");
    }
    if hook.is_none() && file_starts_with_hook_magic(path) {
        anyhow::bail!(
            "refusing to overwrite hook-sealed vault file without registered ConnectVaultCipher"
        );
    }

    let stamp = next_vault_stamp(prev_stamp);
    let record = VersionedVaultRef {
        blob,
        vault_saved_at_ms: stamp.saved_at_ms,
        vault_rev: stamp.rev,
    };
    let json_bytes = Zeroizing::new(serde_json::to_vec_pretty(&record)?);

    if let Some(cipher) = hook {
        match cipher.seal(&json_bytes) {
            Ok(sealed) => {
                let mut payload = Vec::with_capacity(HOOK_MAGIC.len() + sealed.len());
                payload.extend_from_slice(HOOK_MAGIC);
                payload.extend_from_slice(&sealed);
                write_private_file(path, &payload)?;
                return Ok(());
            }
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "Platform vault cipher seal failed; falling back to 0600 local file"
                );
                write_private_file(path, &json_bytes)?;
                return Ok(());
            }
        }
    }

    if let Some(kr) = keyring {
        if kr.store(&json_bytes) {
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            return Ok(());
        }
        // Clear any stale OS keyring entry so future reads never load obsolete secrets
        // instead of the newer 0600 local fallback file.
        if !kr.clear() {
            tracing::warn!(
                path = %path.display(),
                "OS keyring clear failed after store failure; relying on vault revision stamp for local fallback"
            );
        }
    }

    #[cfg(target_os = "windows")]
    {
        match dpapi_transform(&json_bytes, true) {
            Ok(cipher) => {
                let mut payload = Vec::with_capacity(DPAPI_MAGIC.len() + cipher.len());
                payload.extend_from_slice(DPAPI_MAGIC);
                payload.extend_from_slice(&cipher);
                write_private_file(path, &payload)?;
                return Ok(());
            }
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "Windows DPAPI seal failed; falling back to local file"
                );
            }
        }
    }

    write_private_file(path, &json_bytes)?;
    Ok(())
}

fn read_vault_at(
    path: &Path,
    hook: Option<&dyn ConnectVaultCipher>,
    keyring: Option<&dyn KeyringBackend>,
) -> VaultReadResult {
    let file_res = read_vault_file(path, hook);
    let Some(kr) = keyring else {
        return file_res;
    };

    // Never ignore a hook-sealed vault file when no cipher hook is registered yet.
    if matches!(file_res, VaultReadResult::HookUnavailable(_)) {
        return file_res;
    }

    let Some(kr_bytes) = kr.load() else {
        return file_res;
    };
    let kr_res = parse_validated_blob(&kr_bytes);

    match (kr_res, file_res) {
        (VaultReadResult::Found(kr_blob, kr_stamp), VaultReadResult::Found(file_blob, file_stamp)) => {
            if file_stamp >= kr_stamp {
                tracing::warn!(
                    path = %path.display(),
                    kr_saved_at_ms = kr_stamp.saved_at_ms,
                    kr_rev = kr_stamp.rev,
                    file_saved_at_ms = file_stamp.saved_at_ms,
                    file_rev = file_stamp.rev,
                    "Local Connect vault file is newer than or equal to OS keyring entry; using local file"
                );
                VaultReadResult::Found(file_blob, file_stamp)
            } else {
                VaultReadResult::Found(kr_blob, kr_stamp)
            }
        }
        (VaultReadResult::Found(kr_blob, kr_stamp), VaultReadResult::Missing) => {
            VaultReadResult::Found(kr_blob, kr_stamp)
        }
        (VaultReadResult::Found(kr_blob, kr_stamp), VaultReadResult::Corrupt(reason)) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Ignoring corrupt local Connect vault file because OS keyring entry is valid"
            );
            VaultReadResult::Found(kr_blob, kr_stamp)
        }
        (VaultReadResult::Corrupt(reason), VaultReadResult::Found(file_blob, file_stamp)) => {
            tracing::warn!(
                path = %path.display(),
                reason = %reason,
                "Ignoring corrupt OS keyring Connect vault entry because local file is valid"
            );
            VaultReadResult::Found(file_blob, file_stamp)
        }
        (kr_err, VaultReadResult::Missing) => kr_err,
        (_, file_err) => file_err,
    }
}

fn read_vault_file(path: &Path, hook: Option<&dyn ConnectVaultCipher>) -> VaultReadResult {
    let raw = match std::fs::read(path) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return VaultReadResult::Missing,
        Err(err) => return VaultReadResult::Corrupt(format!("failed reading vault file: {err}")),
    };

    if raw.is_empty() {
        return VaultReadResult::Corrupt("vault file is empty".to_string());
    }

    if let Some(cipher) = hook {
        if let Some(ciphertext) = raw.strip_prefix(HOOK_MAGIC) {
            return match cipher.open(ciphertext) {
                Ok(plain) => parse_validated_blob(&Zeroizing::new(plain)),
                Err(err) => VaultReadResult::Corrupt(format!("platform cipher open failed: {err}")),
            };
        }
        if let VaultReadResult::Found(blob, stamp) = parse_validated_blob(&raw) {
            return VaultReadResult::Found(blob, stamp);
        }
        return match cipher.open(&raw) {
            Ok(plain) => parse_validated_blob(&Zeroizing::new(plain)),
            Err(err) => VaultReadResult::Corrupt(format!(
                "vault file neither valid plaintext fallback nor decryptable by platform cipher: {err}"
            )),
        };
    }

    if raw.starts_with(HOOK_MAGIC) {
        return VaultReadResult::HookUnavailable(
            "hook-sealed vault file found without registered ConnectVaultCipher".to_string(),
        );
    }

    #[cfg(target_os = "windows")]
    if let Some(ciphertext) = raw.strip_prefix(DPAPI_MAGIC) {
        return match dpapi_transform(ciphertext, false) {
            Ok(plain) => parse_validated_blob(&Zeroizing::new(plain)),
            Err(err) => VaultReadResult::Corrupt(format!("Windows DPAPI unprotect failed: {err}")),
        };
    }

    parse_validated_blob(&raw)
}

fn parse_validated_blob(bytes: &[u8]) -> VaultReadResult {
    let blob = match serde_json::from_slice::<ConnectSecretsBlob>(bytes) {
        Ok(blob) if blob.is_valid() => blob,
        Ok(_) => {
            return VaultReadResult::Corrupt(
                "ConnectSecretsBlob failed key validation".to_string(),
            );
        }
        Err(err) => {
            return VaultReadResult::Corrupt(format!("invalid ConnectSecretsBlob JSON: {err}"));
        }
    };
    let stamp = serde_json::from_slice::<VaultStampOnly>(bytes)
        .map(|s| VaultStamp {
            saved_at_ms: s.vault_saved_at_ms,
            rev: s.vault_rev,
        })
        .unwrap_or_default();
    VaultReadResult::Found(Box::new(blob), stamp)
}

fn quarantine_corrupt_vault(path: &Path, keyring: Option<&dyn KeyringBackend>) {
    if let Some(kr) = keyring {
        let _ = kr.clear();
    }
    if !path.exists() {
        return;
    }
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("connect_secrets.json");
    let quarantine_path = path.with_file_name(format!("{file_name}.corrupt.{ts_ms}"));
    if std::fs::rename(path, &quarantine_path).is_err() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn try_store_os_keyring(_bytes: &[u8]) -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn try_load_os_keyring() -> Option<Zeroizing<Vec<u8>>> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clear_os_keyring() -> bool {
    true
}

#[cfg(target_os = "windows")]
fn dpapi_transform(input: &[u8], protect: bool) -> std::io::Result<Vec<u8>> {
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let cb_data = u32::try_from(input.len()).map_err(std::io::Error::other)?;
    let in_blob = DataBlob {
        cb_data,
        pb_data: input.as_ptr().cast_mut(),
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &raw const in_blob,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out_blob,
            )
        } else {
            CryptUnprotectData(
                &raw const in_blob,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out_blob,
            )
        }
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if out_blob.pb_data.is_null() || out_blob.cb_data == 0 {
        if !out_blob.pb_data.is_null() {
            unsafe {
                let _ = LocalFree(out_blob.pb_data.cast::<std::ffi::c_void>());
            }
        }
        return Err(std::io::Error::other(
            "Windows DPAPI returned empty or null output buffer",
        ));
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let out = slice.to_vec();
    unsafe {
        let _ = LocalFree(out_blob.pb_data.cast::<std::ffi::c_void>());
    }
    Ok(out)
}

#[cfg(target_os = "linux")]
fn find_secret_tool() -> Option<PathBuf> {
    let dbus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS")?;
    if dbus.is_empty() {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("secret-tool");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn try_store_os_keyring(bytes: &[u8]) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let Some(tool) = find_secret_tool() else {
        return false;
    };
    let mut child = match Command::new(&tool)
        .args([
            "store",
            "--label=Noctune Connect",
            "service",
            SECRET_TOOL_SERVICE_VAL,
            "account",
            SECRET_TOOL_ACCOUNT_VAL,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!(error = %err, "Failed to spawn secret-tool; using 0600 fallback");
            return false;
        }
    };

    if let Some(mut stdin) = child.stdin.take()
        && let Err(err) = stdin.write_all(bytes)
    {
        tracing::warn!(error = %err, "Failed writing to secret-tool stdin; using 0600 fallback");
        let _ = child.wait();
        return false;
    }

    match child.wait_with_output() {
        Ok(out) if out.status.success() => true,
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            tracing::warn!(
                status = ?out.status.code(),
                stderr = %stderr.trim(),
                "secret-tool store failed; using 0600 fallback"
            );
            false
        }
        Err(err) => {
            tracing::warn!(error = %err, "secret-tool wait failed; using 0600 fallback");
            false
        }
    }
}

#[cfg(target_os = "linux")]
fn try_load_os_keyring() -> Option<Zeroizing<Vec<u8>>> {
    use std::process::{Command, Stdio};

    let tool = find_secret_tool()?;
    let output = match Command::new(&tool)
        .args([
            "lookup",
            "service",
            SECRET_TOOL_SERVICE_VAL,
            "account",
            SECRET_TOOL_ACCOUNT_VAL,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(o) => o,
        Err(err) => {
            tracing::warn!(error = %err, "secret-tool lookup failed; falling back to local file");
            return None;
        }
    };

    if output.status.success() && !output.stdout.is_empty() {
        Some(Zeroizing::new(output.stdout))
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn clear_os_keyring() -> bool {
    use std::process::{Command, Stdio};

    let Some(tool) = find_secret_tool() else {
        return false;
    };
    match Command::new(&tool)
        .args([
            "clear",
            "service",
            SECRET_TOOL_SERVICE_VAL,
            "account",
            SECRET_TOOL_ACCOUNT_VAL,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) if out.status.success() => true,
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            tracing::warn!(
                status = ?out.status.code(),
                stderr = %stderr.trim(),
                "secret-tool clear failed; keyring entry may be stale"
            );
            false
        }
        Err(err) => {
            tracing::warn!(
                error = %err,
                "Failed to run secret-tool clear; keyring entry may be stale"
            );
            false
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_keychain {
    use super::{KEYCHAIN_ACCOUNT, KEYCHAIN_SERVICE};
    use std::ffi::c_void;
    use zeroize::Zeroizing;

    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFTypeID = usize;
    type CFIndex = isize;
    type OSStatus = i32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const ERR_SEC_SUCCESS: OSStatus = 0;
    const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        static kCFBooleanTrue: CFTypeRef;

        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFDataCreate(alloc: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
        fn CFDataGetTypeID() -> CFTypeID;
        fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
        fn CFDictionaryCreate(
            allocator: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: CFIndex,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecClass: CFTypeRef;
        static kSecClassGenericPassword: CFTypeRef;
        static kSecAttrService: CFTypeRef;
        static kSecAttrAccount: CFTypeRef;
        static kSecValueData: CFTypeRef;
        static kSecReturnData: CFTypeRef;
        static kSecMatchLimit: CFTypeRef;
        static kSecMatchLimitOne: CFTypeRef;

        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemUpdate(query: CFDictionaryRef, attributes_to_update: CFDictionaryRef) -> OSStatus;
        fn SecItemDelete(query: CFDictionaryRef) -> OSStatus;
    }

    struct CfRef(CFTypeRef);

    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(s: &str) -> Option<CfRef> {
        let len = CFIndex::try_from(s.len()).ok()?;
        let ptr = unsafe {
            CFStringCreateWithBytes(
                std::ptr::null(),
                s.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        (!ptr.is_null()).then_some(CfRef(ptr))
    }

    fn cf_data(bytes: &[u8]) -> Option<CfRef> {
        let len = CFIndex::try_from(bytes.len()).ok()?;
        let ptr = unsafe { CFDataCreate(std::ptr::null(), bytes.as_ptr(), len) };
        (!ptr.is_null()).then_some(CfRef(ptr))
    }

    fn cf_dict(pairs: &[(CFTypeRef, CFTypeRef)]) -> Option<CfRef> {
        let keys: Vec<CFTypeRef> = pairs.iter().map(|(k, _)| *k).collect();
        let vals: Vec<CFTypeRef> = pairs.iter().map(|(_, v)| *v).collect();
        let count = CFIndex::try_from(pairs.len()).ok()?;
        let ptr = unsafe {
            CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                count,
                (&raw const kCFTypeDictionaryKeyCallBacks).cast::<c_void>(),
                (&raw const kCFTypeDictionaryValueCallBacks).cast::<c_void>(),
            )
        };
        (!ptr.is_null()).then_some(CfRef(ptr))
    }

    pub fn store(bytes: &[u8]) -> bool {
        let Some(svc) = cf_string(KEYCHAIN_SERVICE) else {
            return false;
        };
        let Some(acct) = cf_string(KEYCHAIN_ACCOUNT) else {
            return false;
        };
        let Some(data) = cf_data(bytes) else {
            return false;
        };

        let query_pairs = unsafe {
            [
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, svc.0),
                (kSecAttrAccount, acct.0),
            ]
        };
        let Some(query) = cf_dict(&query_pairs) else {
            return false;
        };
        let update_pairs = unsafe { [(kSecValueData, data.0)] };
        let Some(update) = cf_dict(&update_pairs) else {
            return false;
        };

        let status = unsafe { SecItemUpdate(query.0, update.0) };
        if status == ERR_SEC_SUCCESS {
            return true;
        }
        if status != ERR_SEC_ITEM_NOT_FOUND {
            tracing::warn!(status, "macOS Keychain SecItemUpdate failed; using 0600 fallback");
            return false;
        }

        let attrs_pairs = unsafe {
            [
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, svc.0),
                (kSecAttrAccount, acct.0),
                (kSecValueData, data.0),
            ]
        };
        let Some(attrs) = cf_dict(&attrs_pairs) else {
            return false;
        };

        let add_status = unsafe { SecItemAdd(attrs.0, std::ptr::null_mut()) };
        if add_status == ERR_SEC_SUCCESS {
            true
        } else {
            tracing::warn!(
                status = add_status,
                "macOS Keychain SecItemAdd failed; using 0600 fallback"
            );
            false
        }
    }

    pub fn load() -> Option<Zeroizing<Vec<u8>>> {
        let svc = cf_string(KEYCHAIN_SERVICE)?;
        let acct = cf_string(KEYCHAIN_ACCOUNT)?;
        let query_pairs = unsafe {
            [
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, svc.0),
                (kSecAttrAccount, acct.0),
                (kSecReturnData, kCFBooleanTrue),
                (kSecMatchLimit, kSecMatchLimitOne),
            ]
        };
        let query = cf_dict(&query_pairs)?;

        let mut result: CFTypeRef = std::ptr::null();
        let status = unsafe { SecItemCopyMatching(query.0, &raw mut result) };
        if status == ERR_SEC_ITEM_NOT_FOUND {
            return None;
        }
        if status != ERR_SEC_SUCCESS || result.is_null() {
            tracing::warn!(status, "macOS Keychain SecItemCopyMatching failed");
            return None;
        }

        let result_ref = CfRef(result);
        unsafe {
            if CFGetTypeID(result_ref.0) != CFDataGetTypeID() {
                return None;
            }
            let len = CFDataGetLength(result_ref.0);
            if len <= 0 {
                return None;
            }
            let ptr = CFDataGetBytePtr(result_ref.0);
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            Some(Zeroizing::new(slice.to_vec()))
        }
    }

    pub fn clear() -> bool {
        let Some(svc) = cf_string(KEYCHAIN_SERVICE) else {
            return false;
        };
        let Some(acct) = cf_string(KEYCHAIN_ACCOUNT) else {
            return false;
        };
        let query_pairs = unsafe {
            [
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, svc.0),
                (kSecAttrAccount, acct.0),
            ]
        };
        let Some(query) = cf_dict(&query_pairs) else {
            return false;
        };
        let status = unsafe { SecItemDelete(query.0) };
        if status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND {
            true
        } else {
            tracing::warn!(
                status,
                "macOS Keychain SecItemDelete failed; keyring entry may be stale"
            );
            false
        }
    }
}

#[cfg(target_os = "macos")]
fn try_store_os_keyring(bytes: &[u8]) -> bool {
    macos_keychain::store(bytes)
}

#[cfg(target_os = "macos")]
fn try_load_os_keyring() -> Option<Zeroizing<Vec<u8>>> {
    macos_keychain::load()
}

#[cfg(target_os = "macos")]
fn clear_os_keyring() -> bool {
    macos_keychain::clear()
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_connect_proto::{DeviceKind, RoomIdentity, TrustedDeviceEntry};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct XorTestCipher {
        key: u8,
        fail_open: bool,
        fail_seal: bool,
    }

    impl ConnectVaultCipher for XorTestCipher {
        fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
            if self.fail_seal {
                anyhow::bail!("simulated seal failure");
            }
            Ok(plaintext.iter().map(|b| b ^ self.key).collect())
        }

        fn open(&self, ciphertext: &[u8]) -> Result<Vec<u8>> {
            if self.fail_open {
                anyhow::bail!("simulated invalidated keystore key");
            }
            Ok(ciphertext.iter().map(|b| b ^ self.key).collect())
        }
    }

    #[test]
    fn vault_roundtrip_permissions_and_debug_redaction() {
        let dir = TempDirGuard::new("noctune-vault-roundtrip");
        let path = dir.path().join("connect_secrets.json");

        let mut blob = ConnectSecretsBlob::new_fresh().expect("new fresh blob");
        let dev_id = blob.device_identity().expect("valid device identity");
        let room_secret = [0x42u8; 32];
        let room = RoomIdentity::from_secret(room_secret).expect("room identity");
        let cert = room
            .sign_device_cert(dev_id.device_pk, 1_700_000_000_000)
            .expect("sign device cert");

        blob.set_room_secret(&room_secret);
        blob.device_cert = Some(cert.clone());
        blob.upsert_group_key(1, &[0x11u8; 32]);
        blob.upsert_group_key(2, &[0x22u8; 32]);
        blob.persisted_last_seq = 123_456;

        let manifest = RoomManifest::new_signed(
            &room,
            vec![TrustedDeviceEntry {
                device_pk: dev_id.device_pk,
                device_name: "Test Device".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert.clone(),
                added_at_ms: 1_700_000_000_000,
            }],
            1_700_000_000_000,
        )
        .expect("sign manifest");
        blob.room_manifest = Some(manifest);

        // Debug representation must never leak raw secret material.
        let dbg = format!("{blob:?}");
        assert!(!dbg.contains(&blob.device_identity.device_sk_hex));
        assert!(!dbg.contains(&hex::encode(room_secret)));
        assert!(!dbg.contains(&hex::encode([0x11u8; 32])));
        assert!(!dbg.contains(&hex::encode([0x22u8; 32])));

        save_to_path_with_hook(&path, &blob, None, None).expect("save vault");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let (loaded, recovered) =
            load_or_init_at_with_hook(&path, None, None, None).expect("load vault");
        assert!(!recovered);
        assert_eq!(
            loaded.device_id().as_deref(),
            Some(dev_id.device_id.as_str())
        );
        assert_eq!(
            loaded.room_secret().as_deref(),
            Some(&room_secret)
        );
        assert_eq!(loaded.device_cert, Some(cert));
        assert_eq!(loaded.persisted_last_seq, 123_456);
        assert_eq!(
            loaded.latest_group_key().map(|(e, k)| (e, *k)),
            Some((2, [0x22u8; 32]))
        );
        assert_eq!(
            loaded.group_key_for_epoch(1).as_deref(),
            Some(&[0x11u8; 32])
        );
        assert!(loaded.room_manifest.is_some());
    }

    #[test]
    fn corrupt_vault_recovers_with_fresh_identity_and_rederives_sync_room() {
        let dir = TempDirGuard::new("noctune-vault-corrupt");
        let path = dir.path().join("connect_secrets.json");

        std::fs::write(&path, b"{corrupt-not-json!!!").expect("write corrupt vault");

        let sync = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            nostr_sync_key: "nsync-test-deterministic-key-001".to_string(),
            ..Default::default()
        };
        let expected_secret =
            derive_room_secret_from_sync(&sync).expect("sync room secret must derive");

        let (recovered_blob, was_recovered) =
            load_or_init_at_with_hook(&path, Some(&sync), None, None)
                .expect("recovery must never fail");
        assert!(was_recovered);
        assert!(recovered_blob.device_identity.is_valid());
        assert_eq!(
            recovered_blob.room_secret().as_deref(),
            Some(&*expected_secret)
        );

        // Unreadable blob was quarantined aside and replaced with a valid 0600 file.
        let corrupt_copies: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt."))
            .collect();
        assert_eq!(corrupt_copies.len(), 1);

        let (reloaded, second_recover) =
            load_or_init_at_with_hook(&path, Some(&sync), None, None)
                .expect("reload after recovery");
        assert!(!second_recover);
        assert_eq!(reloaded.device_id(), recovered_blob.device_id());
    }

    #[test]
    fn hook_cipher_roundtrip_fallback_and_invalidated_key_recovery() {
        let dir = TempDirGuard::new("noctune-vault-hook");
        let path = dir.path().join("connect_secrets.json");

        let cipher = XorTestCipher {
            key: 0xA5,
            fail_open: false,
            fail_seal: false,
        };
        let sync = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            webdav_url: "https://webdav.example.com/dav/".to_string(),
            webdav_username: "alice".to_string(),
            webdav_password: "secret-password".to_string(),
            ..Default::default()
        };

        let (blob, recovered) =
            load_or_init_at_with_hook(&path, Some(&sync), Some(&cipher), None)
                .expect("init with hook");
        assert!(!recovered);
        let raw = std::fs::read(&path).expect("read sealed vault");
        assert!(raw.starts_with(HOOK_MAGIC));

        let (reloaded, recovered2) =
            load_or_init_at_with_hook(&path, Some(&sync), Some(&cipher), None)
                .expect("load with hook");
        assert!(!recovered2);
        assert_eq!(reloaded.device_id(), blob.device_id());
        assert_eq!(
            reloaded.room_secret().as_deref(),
            blob.room_secret().as_deref()
        );

        // Simulate Android Keystore key invalidation after restore -> automatic recovery.
        let broken_cipher = XorTestCipher {
            key: 0xA5,
            fail_open: true,
            fail_seal: false,
        };
        let (mut recreated, was_recovered) =
            load_or_init_at_with_hook(&path, Some(&sync), Some(&broken_cipher), None)
                .expect("recover when hook open fails");
        assert!(was_recovered);
        assert_ne!(recreated.device_id(), blob.device_id());
        assert_eq!(
            recreated.room_secret().as_deref(),
            blob.room_secret().as_deref()
        );

        // Simulate seal failure after mutation -> falls back cleanly to 0600 plaintext JSON
        // and never serves stale sealed data under the active hook.
        recreated.persisted_last_seq = 999;
        let seal_fail_cipher = XorTestCipher {
            key: 0xA5,
            fail_open: false,
            fail_seal: true,
        };
        save_to_path_with_hook(&path, &recreated, Some(&seal_fail_cipher), None)
            .expect("fallback save must succeed");
        let (fallback_loaded, fallback_recovered) =
            load_or_init_at_with_hook(&path, Some(&sync), Some(&cipher), None)
                .expect("load plaintext fallback under active hook");
        assert!(!fallback_recovered);
        assert_eq!(fallback_loaded.device_id(), recreated.device_id());
        assert_eq!(fallback_loaded.persisted_last_seq, 999);
    }

    #[test]
    fn keyring_store_failure_clears_stale_entry_and_reads_0600_fallback() {
        use parking_lot::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct MockKeyring {
            entry: Mutex<Option<Vec<u8>>>,
            fail_store: AtomicBool,
            fail_clear: AtomicBool,
        }

        impl KeyringBackend for MockKeyring {
            fn store(&self, bytes: &[u8]) -> bool {
                if self.fail_store.load(Ordering::Acquire) {
                    return false;
                }
                *self.entry.lock() = Some(bytes.to_vec());
                true
            }

            fn load(&self) -> Option<Zeroizing<Vec<u8>>> {
                self.entry.lock().clone().map(Zeroizing::new)
            }

            fn clear(&self) -> bool {
                if self.fail_clear.load(Ordering::Acquire) {
                    return false;
                }
                *self.entry.lock() = None;
                true
            }
        }

        let dir = TempDirGuard::new("noctune-vault-keyring-fallback");
        let path = dir.path().join("connect_secrets.json");
        let keyring = MockKeyring {
            entry: Mutex::new(None),
            fail_store: AtomicBool::new(false),
            fail_clear: AtomicBool::new(false),
        };

        let mut blob_v1 = ConnectSecretsBlob::new_fresh().expect("blob v1");
        blob_v1.set_room_secret(&[0x11u8; 32]);
        blob_v1.persisted_last_seq = 10;
        save_to_path_with_hook(&path, &blob_v1, None, Some(&keyring)).expect("store in keyring");
        assert!(keyring.entry.lock().is_some());
        assert!(!path.exists());

        // Subsequent save fails in keyring and falls back to 0600 file:
        // stale keyring entry MUST be cleared so newer 0600 data is always loaded.
        keyring.fail_store.store(true, Ordering::Release);
        let mut blob_v2 = blob_v1.clone();
        blob_v2.set_room_secret(&[0x22u8; 32]);
        blob_v2.persisted_last_seq = 200;
        save_to_path_with_hook(&path, &blob_v2, None, Some(&keyring))
            .expect("fallback save must succeed");

        assert!(keyring.entry.lock().is_none());
        assert!(path.exists());

        let (loaded, recovered) =
            load_or_init_at_with_hook(&path, None, None, Some(&keyring)).expect("load fallback");
        assert!(!recovered);
        assert_eq!(loaded.persisted_last_seq, 200);
        assert_eq!(loaded.room_secret().as_deref(), Some(&[0x22u8; 32]));

        // Even if keyring store AND clear both fail (leaving stale entry in keyring),
        // revision stamps ensure the newer 0600 fallback file always wins.
        keyring.fail_store.store(false, Ordering::Release);
        save_to_path_with_hook(&path, &blob_v1, None, Some(&keyring)).expect("re-seed stale v1");
        assert!(keyring.entry.lock().is_some());
        assert!(!path.exists());

        keyring.fail_store.store(true, Ordering::Release);
        keyring.fail_clear.store(true, Ordering::Release);
        save_to_path_with_hook(&path, &blob_v2, None, Some(&keyring))
            .expect("fallback save when clear fails must succeed");
        assert!(keyring.entry.lock().is_some());
        assert!(path.exists());

        let (loaded_after_failed_clear, recovered2) =
            load_or_init_at_with_hook(&path, None, None, Some(&keyring))
                .expect("newer fallback must beat stale keyring");
        assert!(!recovered2);
        assert_eq!(loaded_after_failed_clear.persisted_last_seq, 200);
        assert_eq!(
            loaded_after_failed_clear.room_secret().as_deref(),
            Some(&[0x22u8; 32])
        );

        // Conversely, if keyring holds a newer entry and an older local file remained on disk
        // (e.g. failed remove_file), the newer keyring entry wins.
        let stale_file_bytes = std::fs::read(&path).expect("read v2 file");
        let mut blob_v3 = blob_v1.clone();
        blob_v3.set_room_secret(&[0x33u8; 32]);
        blob_v3.persisted_last_seq = 300;
        keyring.fail_store.store(false, Ordering::Release);
        save_to_path_with_hook(&path, &blob_v3, None, Some(&keyring)).expect("store v3");
        std::fs::write(&path, &stale_file_bytes).expect("restore stale v2 file");

        let (loaded_newer_kr, recovered3) =
            load_or_init_at_with_hook(&path, None, None, Some(&keyring))
                .expect("newer keyring must beat stale local file");
        assert!(!recovered3);
        assert_eq!(loaded_newer_kr.persisted_last_seq, 300);
        assert_eq!(
            loaded_newer_kr.room_secret().as_deref(),
            Some(&[0x33u8; 32])
        );
    }

    #[test]
    fn hook_sealed_vault_without_hook_is_not_quarantined_or_overwritten() {
        let dir = TempDirGuard::new("noctune-vault-hook-missing");
        let path = dir.path().join("connect_secrets.json");

        let cipher = XorTestCipher {
            key: 0x5A,
            fail_open: false,
            fail_seal: false,
        };
        let (orig, recovered) =
            load_or_init_at_with_hook(&path, None, Some(&cipher), None).expect("init with hook");
        assert!(!recovered);
        let original_bytes = std::fs::read(&path).expect("read sealed vault");
        assert!(original_bytes.starts_with(HOOK_MAGIC));

        assert!(matches!(
            read_vault_at(&path, None, None),
            VaultReadResult::HookUnavailable(_)
        ));
        assert!(load_or_init_at_with_hook(&path, None, None, None).is_err());

        let other = ConnectSecretsBlob::new_fresh().expect("other blob");
        assert!(save_to_path_with_hook(&path, &other, None, None).is_err());

        assert_eq!(std::fs::read(&path).expect("vault untouched"), original_bytes);
        let corrupt_copies: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt."))
            .collect();
        assert!(corrupt_copies.is_empty());

        let (reloaded, recovered2) =
            load_or_init_at_with_hook(&path, None, Some(&cipher), None).expect("reload with hook");
        assert!(!recovered2);
        assert_eq!(reloaded.device_id(), orig.device_id());
    }

    #[test]
    fn concurrent_load_or_init_generates_single_identity() {
        use std::sync::{Arc, Barrier};

        let dir = TempDirGuard::new("noctune-vault-concurrent");
        let path = Arc::new(dir.path().join("connect_secrets.json"));
        let barrier = Arc::new(Barrier::new(8));

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = Arc::clone(&path);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    let (blob, recovered) =
                        load_or_init_connect_secrets_at(&path, None).expect("load_or_init");
                    assert!(!recovered);
                    blob.device_id().expect("device id")
                })
            })
            .collect();

        let ids: Vec<String> = handles
            .into_iter()
            .map(|h| h.join().expect("thread join"))
            .collect();
        let first = ids.first().expect("at least one id");
        assert!(ids.iter().all(|id| id == first));
    }

    #[test]
    fn cloud_sync_room_secret_derivation_is_deterministic_and_domain_separated() {
        let disabled = CloudSyncConfig::default();
        assert!(derive_room_secret_from_sync(&disabled).is_none());

        let nostr_a = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            nostr_sync_key: "  same-key-12345  ".to_string(),
            ..Default::default()
        };
        let nostr_b = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            nostr_sync_key: "same-key-12345".to_string(),
            ..Default::default()
        };
        let k1 = derive_room_secret_from_sync(&nostr_a).expect("nostr a");
        let k2 = derive_room_secret_from_sync(&nostr_b).expect("nostr b");
        assert_eq!(*k1, *k2);

        let webdav_a = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            webdav_url: "https://cloud.example.com/dav/".to_string(),
            webdav_username: "user1".to_string(),
            webdav_password: "pw".to_string(),
            ..Default::default()
        };
        let webdav_b = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            webdav_url: "https://cloud.example.com/dav".to_string(),
            webdav_username: "user1".to_string(),
            webdav_password: "pw".to_string(),
            ..Default::default()
        };
        let w1 = derive_room_secret_from_sync(&webdav_a).expect("webdav a");
        let w2 = derive_room_secret_from_sync(&webdav_b).expect("webdav b");
        assert_eq!(*w1, *w2);
        assert_ne!(*k1, *w1);

        // Length-prefixed fields avoid boundary collisions (`ab` + `c` vs `a` + `bc`).
        let webdav_split1 = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            webdav_url: "https://cloud.example.com".to_string(),
            webdav_username: "ab".to_string(),
            webdav_password: "c".to_string(),
            ..Default::default()
        };
        let webdav_split2 = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            webdav_url: "https://cloud.example.com".to_string(),
            webdav_username: "a".to_string(),
            webdav_password: "bc".to_string(),
            ..Default::default()
        };
        assert_ne!(
            *derive_room_secret_from_sync(&webdav_split1).expect("split1"),
            *derive_room_secret_from_sync(&webdav_split2).expect("split2")
        );
    }
}
