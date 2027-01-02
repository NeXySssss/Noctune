use crate::auth::read_saved_auth;
use crate::config::{DEFAULT_SPEAKER_NAME, SpeakerPaths, SpeakerRelayMode, write_private_file};
use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use noctune_cache::{
    CloudSyncBackend, CloudSyncConfig, ConnectConfig, ConnectRelayMode, ConnectSecretsBlob,
    derive_room_secret_from_sync, load_connect_config, load_connect_secrets,
    load_connect_secrets_from_path, load_or_init_connect_secrets,
    load_or_init_connect_secrets_at, normalize_relay_http_base, save_connect_config,
    save_connect_secrets, save_connect_secrets_to_path,
};
use noctune_connect_proto::{
    DeviceIdentity, DeviceKind, PubKey32, RoomIdentity, RoomManifest, TrustedDeviceEntry,
    normalize_relay_ws_url, normalize_spake2_code, parse_connect_pairing_uri,
};
use noctune_core::WsRelayTransport;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairSource {
    Code(String),
    Qr(String),
    SyncKey(String),
}

#[derive(Debug, Clone)]
pub struct PairOptions {
    pub source: PairSource,
    pub name: Option<String>,
    pub relay_mode: Option<SpeakerRelayMode>,
    pub relay_url: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub coordinator_pk_override: Option<PubKey32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairOutcome {
    pub room_id: String,
    pub device_id: String,
    pub device_name: String,
    pub relay_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerStatus {
    pub auth_uid: Option<u64>,
    pub auth_login: Option<String>,
    pub connect_enabled: bool,
    pub room_id: Option<String>,
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub relay_mode: ConnectRelayMode,
    pub relay_url: Option<String>,
    pub trusted_device_count: usize,
}

fn load_config_and_secrets_for_mutation(
    data_dir: Option<&Path>,
) -> Result<(ConnectConfig, ConnectSecretsBlob)> {
    if let Some(dir) = data_dir {
        let paths = SpeakerPaths::resolve(Some(dir));
        let cfg = ConnectConfig::load_from_path(&paths.connect_config_json);
        let (secrets, _) = load_or_init_connect_secrets_at(&paths.connect_secrets_json, None)?;
        Ok((cfg, secrets))
    } else {
        let cfg = load_connect_config();
        let secrets = load_or_init_connect_secrets()?;
        Ok((cfg, secrets))
    }
}

fn save_config_and_secrets(
    data_dir: Option<&Path>,
    cfg: &ConnectConfig,
    secrets: &ConnectSecretsBlob,
) -> Result<()> {
    if let Some(dir) = data_dir {
        let paths = SpeakerPaths::resolve(Some(dir));
        cfg.save_to_path(&paths.connect_config_json)?;
        save_connect_secrets_to_path(&paths.connect_secrets_json, secrets)?;
    } else {
        save_connect_config(cfg)?;
        save_connect_secrets(secrets)?;
    }
    Ok(())
}

fn save_sync_config(data_dir: Option<&Path>, sync_cfg: &CloudSyncConfig) -> Result<()> {
    if let Some(dir) = data_dir {
        let paths = SpeakerPaths::resolve(Some(dir));
        let body = serde_json::to_vec_pretty(sync_cfg)?;
        write_private_file(&paths.sync_config_json, &body)?;
        Ok(())
    } else {
        sync_cfg.save()
    }
}

fn apply_relay_overrides(
    cfg: &mut ConnectConfig,
    relay_mode: Option<SpeakerRelayMode>,
    relay_url: Option<&str>,
) -> Result<()> {
    let prev_mode = cfg.relay_mode;
    let prev_private_url = cfg.private_relay_url.clone();
    if let Some(mode) = relay_mode {
        cfg.relay_mode = mode.to_connect_relay_mode();
        if !cfg.relay_mode.is_private() {
            cfg.pinned_relay_pk = None;
        }
    }
    if let Some(raw_url) = relay_url.map(str::trim).filter(|s| !s.is_empty()) {
        let norm_http = normalize_relay_http_base(raw_url)
            .ok_or_else(|| anyhow!("invalid relay_url '{raw_url}'"))?;
        if cfg.relay_mode.is_private() {
            cfg.set_private_relay_url(raw_url);
            if !prev_mode.is_private() || cfg.private_relay_url != prev_private_url {
                cfg.pinned_relay_pk = None;
            }
        } else {
            cfg.coordinator_url = norm_http;
        }
    }
    if cfg.relay_mode.is_private() && normalize_relay_http_base(&cfg.private_relay_url).is_none() {
        bail!("relay_mode = \"private\" requires a valid non-empty --relay-url");
    }
    Ok(())
}

fn apply_pairing_uri_relay(cfg: &mut ConnectConfig, relay_url: &str) -> Result<()> {
    let incoming_ws = normalize_relay_ws_url(relay_url)
        .map_err(|e| anyhow!("invalid relay_url '{relay_url}' in pairing URI: {e}"))?;
    let official_ws = normalize_relay_ws_url(&cfg.effective_coordinator_url()).ok();
    if official_ws.as_deref() == Some(incoming_ws.as_str()) {
        cfg.relay_mode = ConnectRelayMode::Official;
        cfg.pinned_relay_pk = None;
    } else {
        let prev_private_ws = normalize_relay_ws_url(&cfg.private_relay_url).ok();
        if cfg.relay_mode != ConnectRelayMode::Private
            || prev_private_ws.as_deref() != Some(incoming_ws.as_str())
        {
            cfg.pinned_relay_pk = None;
        }
        cfg.relay_mode = ConnectRelayMode::Private;
        cfg.set_private_relay_url(&incoming_ws);
    }
    Ok(())
}

fn apply_room_secret_for_speaker(
    secrets: &mut ConnectSecretsBlob,
    device_identity: &DeviceIdentity,
    device_name: &str,
    room_secret: [u8; 32],
) -> Result<()> {
    let room = RoomIdentity::from_secret(room_secret)?;
    let now_ms = Utc::now().timestamp_millis();
    let gk = room.initial_group_key()?;
    let cert = room.sign_device_cert(device_identity.device_pk, now_ms)?;
    let manifest = RoomManifest::new_signed(
        &room,
        vec![TrustedDeviceEntry {
            device_pk: device_identity.device_pk,
            device_name: device_name.to_string(),
            device_kind: DeviceKind::Speaker,
            cert: cert.clone(),
            added_at_ms: now_ms,
        }],
        now_ms,
    )?;

    secrets.clear_room();
    secrets.set_room_secret(&room_secret);
    secrets.device_cert = Some(cert);
    secrets.upsert_group_key(gk.key_epoch, &gk.key);
    secrets.room_manifest = Some(manifest);
    Ok(())
}

fn parse_sync_key_config(raw: &str) -> Result<CloudSyncConfig> {
    const SYNC_URI_PREFIX: &str = "noctune://sync?";
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("sync key must not be empty");
    }
    if let Some(prefix) = trimmed.get(..SYNC_URI_PREFIX.len())
        && prefix.eq_ignore_ascii_case(SYNC_URI_PREFIX)
        && let Some(rest) = trimmed.get(SYNC_URI_PREFIX.len()..)
    {
        let normalized_uri = format!("{SYNC_URI_PREFIX}{rest}");
        return CloudSyncConfig::from_pairing_input(&normalized_uri)
            .ok_or_else(|| anyhow!("invalid noctune://sync URI"));
    }
    if trimmed.chars().count() < 12 {
        bail!("sync key or passphrase must be at least 12 characters");
    }
    Ok(CloudSyncConfig {
        backend: CloudSyncBackend::Nostr,
        auto_sync: true,
        sync_profile: true,
        nostr_sync_key: trimmed.to_string(),
        ..Default::default()
    })
}

pub async fn pair_speaker(opts: PairOptions) -> Result<PairOutcome> {
    let data_dir = opts.data_dir.as_deref();
    let (mut cfg, mut secrets) = load_config_and_secrets_for_mutation(data_dir)?;
    let device_identity = secrets
        .device_identity()
        .context("invalid device identity in connect_secrets.json")?;

    if let Some(name) = opts.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        cfg.device_name = name.to_string();
    } else if cfg.device_name.trim().is_empty() {
        cfg.device_name = DEFAULT_SPEAKER_NAME.to_string();
    }

    let mut pending_sync_cfg: Option<CloudSyncConfig> = None;
    match opts.source {
        PairSource::Code(raw_code) => {
            let norm_code = normalize_spake2_code(&raw_code)
                .map_err(|e| anyhow!("invalid SPAKE2 pairing code '{raw_code}': {e}"))?;
            apply_relay_overrides(&mut cfg, opts.relay_mode, opts.relay_url.as_deref())?;

            let transport = WsRelayTransport::new(cfg.clone())
                .with_coordinator_pk_override(opts.coordinator_pk_override)
                .with_persist_tofu_to_disk(false);

            let bundle = transport
                .pair_join_with_code(
                    &norm_code,
                    &device_identity,
                    &cfg.device_name,
                    DeviceKind::Speaker,
                )
                .await?;

            secrets.clear_room();
            secrets.set_room_secret(&bundle.room_secret);
            secrets.device_cert = Some(bundle.cert);
            secrets.upsert_group_key(bundle.group_key.key_epoch, &bundle.group_key.key);
            secrets.room_manifest = Some(bundle.manifest);
        }
        PairSource::Qr(raw_uri) => {
            let parsed = parse_connect_pairing_uri(&raw_uri).ok_or_else(|| {
                anyhow!("invalid Noctune Connect v2 pairing URI (expected noctune-connect://v2/pair?...)")
            })?;
            if opts.relay_mode.is_none() && opts.relay_url.is_none() {
                apply_pairing_uri_relay(&mut cfg, &parsed.relay_url)?;
            } else {
                apply_relay_overrides(&mut cfg, opts.relay_mode, opts.relay_url.as_deref())?;
            }
            apply_room_secret_for_speaker(
                &mut secrets,
                &device_identity,
                &cfg.device_name,
                *parsed.room_secret,
            )?;
        }
        PairSource::SyncKey(raw_key) => {
            apply_relay_overrides(&mut cfg, opts.relay_mode, opts.relay_url.as_deref())?;
            let sync_cfg = parse_sync_key_config(&raw_key)?;
            let derived = derive_room_secret_from_sync(&sync_cfg)
                .ok_or_else(|| anyhow!("failed to derive room_secret from sync key"))?;
            apply_room_secret_for_speaker(
                &mut secrets,
                &device_identity,
                &cfg.device_name,
                *derived,
            )?;
            pending_sync_cfg = Some(sync_cfg);
        }
    }

    cfg.enabled = true;
    cfg.device_id = device_identity.device_id.clone();
    save_config_and_secrets(data_dir, &cfg, &secrets)?;
    if let Some(ref sync_cfg) = pending_sync_cfg {
        save_sync_config(data_dir, sync_cfg)?;
    }

    let room_id = secrets
        .room_secret()
        .and_then(|s| RoomIdentity::from_secret(*s).ok())
        .map(|r| r.room_id().to_hex())
        .ok_or_else(|| anyhow!("room_secret missing after pairing"))?;

    let relay_url = cfg
        .effective_ws_url()
        .unwrap_or_else(|| cfg.effective_coordinator_url());

    Ok(PairOutcome {
        room_id,
        device_id: cfg.device_id,
        device_name: cfg.device_name,
        relay_url,
    })
}

pub fn unpair_speaker(data_dir: Option<&Path>) -> Result<()> {
    let (mut cfg, mut secrets) = load_config_and_secrets_for_mutation(data_dir)?;
    secrets.clear_room();
    cfg.enabled = false;
    cfg.pinned_relay_pk = None;
    save_config_and_secrets(data_dir, &cfg, &secrets)
}

pub fn speaker_status(data_dir: Option<&Path>) -> SpeakerStatus {
    let auth = read_saved_auth(data_dir);
    let (cfg, secrets) = if let Some(dir) = data_dir {
        let paths = SpeakerPaths::resolve(Some(dir));
        (
            ConnectConfig::load_from_path(&paths.connect_config_json),
            load_connect_secrets_from_path(&paths.connect_secrets_json),
        )
    } else {
        (load_connect_config(), load_connect_secrets())
    };

    let room_id = secrets
        .as_ref()
        .and_then(|s| s.room_secret())
        .and_then(|sec| RoomIdentity::from_secret(*sec).ok())
        .map(|r| r.room_id().to_hex());

    let device_id = secrets
        .as_ref()
        .and_then(|s| s.device_id())
        .unwrap_or_else(|| cfg.device_id.clone());

    let trusted_device_count = secrets
        .as_ref()
        .and_then(|s| s.room_manifest.as_ref())
        .map(|m| {
            m.trusted_devices
                .iter()
                .filter(|d| !m.is_revoked(&d.device_pk))
                .count()
        })
        .unwrap_or(0);

    let relay_url = cfg.effective_ws_url().or_else(|| cfg.effective_base_url());

    SpeakerStatus {
        auth_uid: auth.as_ref().map(|a| a.uid),
        auth_login: auth.map(|a| a.login),
        connect_enabled: cfg.enabled,
        room_id,
        device_id,
        device_name: cfg.device_name,
        device_kind: DeviceKind::Speaker,
        relay_mode: cfg.relay_mode,
        relay_url,
        trusted_device_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_connect_proto::encode_connect_pairing_uri;
    use uuid::Uuid;

    struct TestDirGuard(PathBuf);
    impl Drop for TestDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn pair_qr_derives_official_vs_private_and_unpair_clears_state() {
        let dir = TestDirGuard(
            std::env::temp_dir().join(format!("noctune-spk-pair-{}", Uuid::new_v4())),
        );
        std::fs::create_dir_all(&dir.0).unwrap();

        let room = RoomIdentity::generate().unwrap();
        let private_uri = encode_connect_pairing_uri(
            room.room_secret(),
            "wss://my-relay.example.com/v1/ws",
            "Host PC",
        );

        let out = pair_speaker(PairOptions {
            source: PairSource::Qr(private_uri),
            name: Some("Living Room".into()),
            relay_mode: None,
            relay_url: None,
            data_dir: Some(dir.0.clone()),
            coordinator_pk_override: None,
        })
        .await
        .unwrap();

        assert_eq!(out.room_id, room.room_id().to_hex());
        assert_eq!(out.device_name, "Living Room");
        assert_eq!(out.relay_url, "wss://my-relay.example.com/v1/ws");

        let st = speaker_status(Some(&dir.0));
        assert!(st.connect_enabled);
        assert_eq!(st.relay_mode, ConnectRelayMode::Private);
        assert_eq!(st.device_kind, DeviceKind::Speaker);
        assert_eq!(st.trusted_device_count, 1);

        // Pin a relay pk and verify unpair clears room, enabled, and pinned_relay_pk
        let paths = SpeakerPaths::resolve(Some(&dir.0));
        let mut cfg = ConnectConfig::load_from_path(&paths.connect_config_json);
        cfg.pinned_relay_pk = Some("ab".repeat(32));
        cfg.save_to_path(&paths.connect_config_json).unwrap();

        unpair_speaker(Some(&dir.0)).unwrap();
        let st_after = speaker_status(Some(&dir.0));
        assert!(!st_after.connect_enabled);
        assert!(st_after.room_id.is_none());
        assert_eq!(st_after.trusted_device_count, 0);
        let cfg_after = ConnectConfig::load_from_path(&paths.connect_config_json);
        assert!(cfg_after.pinned_relay_pk.is_none());

        // Official URI derives Official mode
        let official_uri = encode_connect_pairing_uri(
            room.room_secret(),
            "https://noctune.advansednx.ru",
            "Phone",
        );
        let out_off = pair_speaker(PairOptions {
            source: PairSource::Qr(official_uri),
            name: None,
            relay_mode: None,
            relay_url: None,
            data_dir: Some(dir.0.clone()),
            coordinator_pk_override: None,
        })
        .await
        .unwrap();
        assert_eq!(out_off.relay_url, "wss://noctune.advansednx.ru/v1/ws");
        assert_eq!(
            speaker_status(Some(&dir.0)).relay_mode,
            ConnectRelayMode::Official
        );
    }

    #[tokio::test]
    async fn pair_sync_key_derives_same_room_as_nostr_sync_and_validates_length() {
        let dir = TestDirGuard(
            std::env::temp_dir().join(format!("noctune-spk-sync-{}", Uuid::new_v4())),
        );
        std::fs::create_dir_all(&dir.0).unwrap();

        let short_err = pair_speaker(PairOptions {
            source: PairSource::SyncKey("too-short".into()),
            name: None,
            relay_mode: None,
            relay_url: None,
            data_dir: Some(dir.0.clone()),
            coordinator_pk_override: None,
        })
        .await
        .unwrap_err();
        assert!(short_err.to_string().contains("12"));

        let key = "NSYNC1-test-speaker-sync-key-123456";
        let out = pair_speaker(PairOptions {
            source: PairSource::SyncKey(key.into()),
            name: Some("Sync Speaker".into()),
            relay_mode: None,
            relay_url: None,
            data_dir: Some(dir.0.clone()),
            coordinator_pk_override: None,
        })
        .await
        .unwrap();

        let expected_sync = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            auto_sync: true,
            sync_profile: true,
            nostr_sync_key: key.to_string(),
            ..Default::default()
        };
        let expected_secret = derive_room_secret_from_sync(&expected_sync).unwrap();
        let expected_room = RoomIdentity::from_secret(*expected_secret).unwrap();
        assert_eq!(out.room_id, expected_room.room_id().to_hex());

        // Mixed-case noctune://sync? URI scheme parses identically
        let mixed_uri = format!("Noctune://Sync?m=nostr&k={key}");
        let parsed_mixed = parse_sync_key_config(&mixed_uri).unwrap();
        assert_eq!(parsed_mixed.backend, CloudSyncBackend::Nostr);
        assert_eq!(parsed_mixed.nostr_sync_key, key);
    }

    #[test]
    fn relay_uri_errors_propagate_and_mode_switch_clears_pinned_pk() {
        let mut cfg = ConnectConfig {
            relay_mode: ConnectRelayMode::Private,
            pinned_relay_pk: Some("cd".repeat(32)),
            ..Default::default()
        };
        cfg.set_private_relay_url("wss://old.example.com/v1/ws");

        let before = cfg.clone();
        assert!(apply_pairing_uri_relay(&mut cfg, "ftp://invalid-relay").is_err());
        assert_eq!(cfg.relay_mode, before.relay_mode);
        assert_eq!(cfg.private_relay_url, before.private_relay_url);
        assert_eq!(cfg.pinned_relay_pk, before.pinned_relay_pk);

        apply_relay_overrides(&mut cfg, Some(SpeakerRelayMode::Official), None).unwrap();
        assert_eq!(cfg.relay_mode, ConnectRelayMode::Official);
        assert!(cfg.pinned_relay_pk.is_none());

        cfg.relay_mode = ConnectRelayMode::Private;
        cfg.pinned_relay_pk = Some("ef".repeat(32));
        apply_relay_overrides(
            &mut cfg,
            Some(SpeakerRelayMode::Private),
            Some("wss://new.example.com/v1/ws"),
        )
        .unwrap();
        assert!(cfg.pinned_relay_pk.is_none());
    }
}
