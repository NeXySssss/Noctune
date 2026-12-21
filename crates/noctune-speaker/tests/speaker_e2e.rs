use noctune_api::AudioQuality;
use noctune_cache::{ConnectConfig, ConnectRelayMode, ConnectSecretsBlob, StoredDeviceIdentity};
use noctune_connect_proto::{
    DeviceIdentity, DeviceKind, RoomIdentity, RoomManifest, TrustedDeviceEntry,
    encode_connect_pairing_uri,
};
use noctune_core::{
    ConnectEngine, ConnectEngineEvent, ConnectEngineOptions, PlayerCore, PlayerCoreConnectOverride,
    PlayerCoreOptions,
};
use noctune_relay::{RelayConfig, RelayHandle, spawn_relay};
use noctune_speaker::{
    PairOptions, PairSource, ResolvedRunConfig, SpeakerDaemon, SpeakerDaemonOptions,
    SpeakerQuality, SpeakerRelayMode, pair_speaker,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use uuid::Uuid;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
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

fn write_test_wav(path: &Path, secs: f64) {
    let sr = noctune_audio::OUTPUT_SAMPLE_RATE;
    let total_frames = (sr as f64 * secs).round() as usize;
    let data_bytes = (total_frames * 4) as u32;
    let mut f = std::fs::File::create(path).expect("create wav");
    f.write_all(b"RIFF").expect("write RIFF");
    f.write_all(&(36 + data_bytes).to_le_bytes())
        .expect("write wav size");
    f.write_all(b"WAVEfmt ").expect("write WAVEfmt");
    f.write_all(&16u32.to_le_bytes()).expect("write fmt len");
    f.write_all(&1u16.to_le_bytes()).expect("write pcm fmt");
    f.write_all(&2u16.to_le_bytes()).expect("write channels");
    f.write_all(&sr.to_le_bytes()).expect("write sample rate");
    f.write_all(&(sr * 4).to_le_bytes())
        .expect("write byte rate");
    f.write_all(&4u16.to_le_bytes()).expect("write block align");
    f.write_all(&16u16.to_le_bytes()).expect("write bits");
    f.write_all(b"data").expect("write data header");
    f.write_all(&data_bytes.to_le_bytes())
        .expect("write data size");
    let mut pcm = Vec::with_capacity(total_frames * 4);
    for n in 0..total_frames {
        let t = n as f32 / sr as f32;
        let sample = (0.25 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 32767.0) as i16;
        let bytes = sample.to_le_bytes();
        pcm.extend_from_slice(&bytes);
        pcm.extend_from_slice(&bytes);
    }
    f.write_all(&pcm).expect("write pcm");
}

async fn spawn_test_relay() -> RelayHandle {
    spawn_relay(RelayConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
        max_conns_per_ip: 128,
        handshake_burst: 256,
        handshake_refill_per_sec: 256.0,
        ..RelayConfig::default()
    })
    .await
    .expect("spawn local relay")
}

fn make_peer_engine(
    relay: &RelayHandle,
    room: &RoomIdentity,
    peer_id: &DeviceIdentity,
    peer_name: &str,
    extra_devices: Vec<TrustedDeviceEntry>,
) -> (
    ConnectEngine,
    tokio::sync::mpsc::UnboundedReceiver<ConnectEngineEvent>,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let cert = room
        .sign_device_cert(peer_id.device_pk, now_ms)
        .expect("sign peer cert");
    let gk = room.initial_group_key().expect("initial group key");
    let mut trusted = vec![TrustedDeviceEntry {
        device_pk: peer_id.device_pk,
        device_name: peer_name.to_string(),
        device_kind: DeviceKind::Desktop,
        cert: cert.clone(),
        added_at_ms: now_ms,
    }];
    trusted.extend(extra_devices);
    let manifest = RoomManifest::new_signed(room, trusted, now_ms).expect("sign room manifest");

    let mut secrets = ConnectSecretsBlob::default();
    secrets.device_identity = StoredDeviceIdentity::from_device_identity(peer_id);
    secrets.set_room_secret(room.room_secret());
    secrets.device_cert = Some(cert);
    secrets.upsert_group_key(gk.key_epoch, &gk.key);
    secrets.room_manifest = Some(manifest);

    let cfg = ConnectConfig {
        enabled: true,
        relay_mode: ConnectRelayMode::Private,
        private_relay_url: relay.http_url().to_string(),
        device_name: peer_name.to_string(),
        device_id: peer_id.device_id.clone(),
        ..Default::default()
    };

    ConnectEngine::start_with_options(ConnectEngineOptions {
        config: cfg,
        secrets,
        coordinator_pk_override: Some(relay.relay_pk()),
        persist_to_disk: false,
        device_kind: Some(DeviceKind::Desktop),
    })
}

async fn wait_for_condition<F>(timeout: Duration, desc: &str, mut cond: F)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if cond() {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for: {desc}");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn pairing_spake2_qr_and_sync_key_appear_as_speaker_kind() {
    let dir = TempDirGuard::new("noctune-e2e-pair");
    let relay = spawn_test_relay().await;
    let room = RoomIdentity::generate().expect("room identity");
    let host_id = DeviceIdentity::generate().expect("host identity");

    let (host, mut host_events) = make_peer_engine(&relay, &room, &host_id, "Host Desktop", vec![]);

    // Wait for host connection
    tokio::time::timeout(Duration::from_secs(5), async {
        while !host.is_connected() {
            if host_events.recv().await.is_none() {
                panic!("host events ended");
            }
        }
    })
    .await
    .expect("host connects to relay");

    // 1. SPAKE2 pairing with NC- prefix
    host.create_spake2_code();
    let raw_code = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(code) = host.snapshot().spake2_code {
                return code;
            }
            if host_events.recv().await.is_none() {
                panic!("host events ended waiting for spake2 code");
            }
        }
    })
    .await
    .expect("host generates spake2 code");
    let nc_code = if raw_code.starts_with("NC-") {
        raw_code
    } else {
        format!("NC-{raw_code}")
    };

    let spk_spake_dir = dir.path().join("spk_spake");
    std::fs::create_dir_all(&spk_spake_dir).expect("create spk_spake dir");
    let pair_spake = pair_speaker(PairOptions {
        source: PairSource::Code(nc_code),
        name: Some("Kitchen Speaker".into()),
        relay_mode: Some(SpeakerRelayMode::Private),
        relay_url: Some(relay.http_url().to_string()),
        data_dir: Some(spk_spake_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
    })
    .await
    .expect("SPAKE2 pair succeeds");

    let daemon_spake = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            headless_audio: true,
            ..Default::default()
        },
        isolated_dir: Some(spk_spake_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_spake_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start spake speaker daemon");

    wait_for_condition(Duration::from_secs(5), "host sees SPAKE2 speaker online", || {
        let _ = host_events.try_recv();
        host.snapshot().devices.iter().any(|d| {
            d.device_id == pair_spake.device_id
                && d.online
                && d.device_kind == DeviceKind::Speaker
                && d.device_kind.label_ru() == "Колонка"
                && d.device_name == "Kitchen Speaker"
        })
    })
    .await;
    daemon_spake.shutdown().await;

    // 2. QR URI pairing (auto-deriving Private mode + private_relay_url from URI)
    let qr_uri = encode_connect_pairing_uri(room.room_secret(), relay.ws_url(), "Host Desktop");
    let spk_qr_dir = dir.path().join("spk_qr");
    std::fs::create_dir_all(&spk_qr_dir).expect("create spk_qr dir");
    let pair_qr = pair_speaker(PairOptions {
        source: PairSource::Qr(qr_uri),
        name: Some("Bedroom Speaker".into()),
        relay_mode: None,
        relay_url: None,
        data_dir: Some(spk_qr_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
    })
    .await
    .expect("QR pair succeeds");
    assert_eq!(pair_qr.relay_url, relay.ws_url());

    let daemon_qr = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            headless_audio: true,
            ..Default::default()
        },
        isolated_dir: Some(spk_qr_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_qr_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start QR speaker daemon");

    wait_for_condition(
        Duration::from_secs(5),
        "host and QR speaker trusted_devices converge to include both peers",
        || {
            let _ = host_events.try_recv();
            let host_snap = host.snapshot();
            let spk_snap = daemon_qr.core().connect_snapshot();
            let host_sees_both = host_snap
                .devices
                .iter()
                .any(|d| d.device_id == pair_qr.device_id && d.online && d.device_kind == DeviceKind::Speaker && d.device_kind.label_ru() == "Колонка")
                && host_snap
                    .trusted_devices
                    .iter()
                    .any(|t| t.device_id == host_id.device_id)
                && host_snap
                    .trusted_devices
                    .iter()
                    .any(|t| t.device_id == pair_qr.device_id && t.device_kind == DeviceKind::Speaker);
            let spk_sees_both = spk_snap
                .trusted_devices
                .iter()
                .any(|t| t.device_id == host_id.device_id)
                && spk_snap
                    .trusted_devices
                    .iter()
                    .any(|t| t.device_id == pair_qr.device_id && t.device_kind == DeviceKind::Speaker);
            host_sees_both && spk_sees_both
        },
    )
    .await;
    daemon_qr.shutdown().await;

    // 3. Sync-key pairing
    let sync_key = "NSYNC1-e2e-speaker-room-secret-key-99";
    let sync_cfg = noctune_cache::CloudSyncConfig {
        backend: noctune_cache::CloudSyncBackend::Nostr,
        auto_sync: true,
        sync_profile: true,
        nostr_sync_key: sync_key.to_string(),
        ..Default::default()
    };
    let derived = noctune_cache::derive_room_secret_from_sync(&sync_cfg).expect("derive secret");
    let sync_room = RoomIdentity::from_secret(*derived).expect("sync room");
    let sync_peer_id = DeviceIdentity::generate().expect("sync peer identity");
    let (sync_peer, mut sync_peer_events) =
        make_peer_engine(&relay, &sync_room, &sync_peer_id, "Sync Peer", vec![]);

    let spk_sync_dir = dir.path().join("spk_sync");
    std::fs::create_dir_all(&spk_sync_dir).expect("create spk_sync dir");
    let pair_sync = pair_speaker(PairOptions {
        source: PairSource::SyncKey(sync_key.into()),
        name: Some("Studio Speaker".into()),
        relay_mode: Some(SpeakerRelayMode::Private),
        relay_url: Some(relay.http_url().to_string()),
        data_dir: Some(spk_sync_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
    })
    .await
    .expect("SyncKey pair succeeds");
    assert_eq!(pair_sync.room_id, sync_room.room_id().to_hex());

    let daemon_sync = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            headless_audio: true,
            ..Default::default()
        },
        isolated_dir: Some(spk_sync_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_sync_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start sync speaker daemon");

    wait_for_condition(
        Duration::from_secs(5),
        "sync peer and SyncKey speaker trusted_devices converge to include both peers",
        || {
            let _ = sync_peer_events.try_recv();
            let peer_snap = sync_peer.snapshot();
            let spk_snap = daemon_sync.core().connect_snapshot();
            let peer_sees_both = peer_snap
                .devices
                .iter()
                .any(|d| d.device_id == pair_sync.device_id && d.online && d.device_kind == DeviceKind::Speaker && d.device_kind.label_ru() == "Колонка")
                && peer_snap
                    .trusted_devices
                    .iter()
                    .any(|t| t.device_id == sync_peer_id.device_id)
                && peer_snap
                    .trusted_devices
                    .iter()
                    .any(|t| t.device_id == pair_sync.device_id && t.device_kind == DeviceKind::Speaker);
            let spk_sees_both = spk_snap
                .trusted_devices
                .iter()
                .any(|t| t.device_id == sync_peer_id.device_id)
                && spk_snap
                    .trusted_devices
                    .iter()
                    .any(|t| t.device_id == pair_sync.device_id && t.device_kind == DeviceKind::Speaker);
            peer_sees_both && spk_sees_both
        },
    )
    .await;

    daemon_sync.shutdown().await;
    sync_peer.shutdown();
    host.shutdown();
    relay.shutdown().await;
}

#[tokio::test]
async fn playback_max_volume_locked_quality_2pc_transfer_idle_release_and_shutdown() {
    let dir = TempDirGuard::new("noctune-e2e-full");
    noctune_api::set_auth_root(dir.path().to_path_buf());
    noctune_cache::set_storage_root(dir.path().to_path_buf());
    let wav_path = dir.path().join("test_tone.wav");
    write_test_wav(&wav_path, 8.0);

    let relay = spawn_test_relay().await;
    let room = RoomIdentity::generate().expect("room identity");
    let peer_id_obj = DeviceIdentity::generate().expect("peer identity");
    let spk_id_obj = DeviceIdentity::generate().expect("speaker identity");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let peer_cert = room
        .sign_device_cert(peer_id_obj.device_pk, now_ms)
        .expect("peer cert");
    let spk_cert = room
        .sign_device_cert(spk_id_obj.device_pk, now_ms)
        .expect("speaker cert");
    let gk = room.initial_group_key().expect("group key");

    let manifest = RoomManifest::new_signed(
        &room,
        vec![
            TrustedDeviceEntry {
                device_pk: peer_id_obj.device_pk,
                device_name: "Control Phone".into(),
                device_kind: DeviceKind::Android,
                cert: peer_cert.clone(),
                added_at_ms: now_ms,
            },
            TrustedDeviceEntry {
                device_pk: spk_id_obj.device_pk,
                device_name: "Main Speaker".into(),
                device_kind: DeviceKind::Speaker,
                cert: spk_cert.clone(),
                added_at_ms: now_ms,
            },
        ],
        now_ms,
    )
    .expect("room manifest");

    // Provision Peer PlayerCore
    let peer_dir = dir.path().join("peer");
    std::fs::create_dir_all(&peer_dir).expect("create peer dir");
    let mut peer_secrets = ConnectSecretsBlob::default();
    peer_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&peer_id_obj);
    peer_secrets.set_room_secret(room.room_secret());
    peer_secrets.device_cert = Some(peer_cert);
    peer_secrets.upsert_group_key(gk.key_epoch, &gk.key);
    peer_secrets.room_manifest = Some(manifest.clone());

    let (peer_core, _peer_notif_rx) = PlayerCore::start_with_options(PlayerCoreOptions {
        bus_suffix: Some(format!("peer_{}", Uuid::new_v4().simple())),
        enable_tray: false,
        device_kind: Some(DeviceKind::Android),
        headless_audio: true,
        initial_volume: Some(0.80),
        locked_quality: Some(AudioQuality::Lossless),
        connect_override: Some(PlayerCoreConnectOverride {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "Control Phone".into(),
                device_id: peer_id_obj.device_id.clone(),
                ..Default::default()
            },
            secrets: peer_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
        }),
        isolated_dir: Some(peer_dir.clone()),
        ..Default::default()
    })
    .await
    .expect("start peer core");

    // Provision Speaker files in isolated dir and start SpeakerDaemon with max_volume=60, quality=Low, idle_release_secs=1
    let spk_dir = dir.path().join("speaker");
    let spk_cfg_dir = spk_dir.join("config");
    std::fs::create_dir_all(&spk_cfg_dir).expect("create spk config dir");
    let mut spk_secrets = ConnectSecretsBlob::default();
    spk_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&spk_id_obj);
    spk_secrets.set_room_secret(room.room_secret());
    spk_secrets.device_cert = Some(spk_cert);
    spk_secrets.upsert_group_key(gk.key_epoch, &gk.key);
    spk_secrets.room_manifest = Some(manifest);
    noctune_cache::save_connect_secrets_to_path(
        &spk_cfg_dir.join("connect_secrets.json"),
        &spk_secrets,
    )
    .expect("save spk secrets");
    ConnectConfig {
        enabled: true,
        relay_mode: ConnectRelayMode::Private,
        private_relay_url: relay.http_url().to_string(),
        device_name: "Main Speaker".into(),
        device_id: spk_id_obj.device_id.clone(),
        ..Default::default()
    }
    .save_to_path(&spk_cfg_dir.join("connect_config.json"))
    .expect("save spk config");

    let spk_daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            name: Some("Main Speaker".into()),
            quality: SpeakerQuality::Low, // maps to AudioQuality::Standard
            volume: 60,
            max_volume: 60,
            idle_release_secs: 1,
            headless_audio: true,
            relay_mode: Some(SpeakerRelayMode::Private),
            relay_url: Some(relay.http_url().to_string()),
            ..Default::default()
        },
        isolated_dir: Some(spk_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start speaker daemon");

    let spk_core: Arc<PlayerCore> = Arc::clone(spk_daemon.core());
    let spk_id = spk_core.connect_engine().self_device_id().to_string();

    // Verify max_volume ceiling on local call immediately
    assert!((spk_core.max_volume() - 0.60).abs() < 1e-6);
    spk_core.set_volume(0.95);
    assert!((spk_core.state.read().volume - 0.60).abs() < 1e-6);

    // Spawn daemon idle-release & shutdown loop
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let daemon_task = tokio::spawn(async move {
        spk_daemon
            .run_until_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
    });

    // Wait for mutual presence
    wait_for_condition(Duration::from_secs(5), "peer sees speaker online", || {
        let snap = peer_core.connect_snapshot();
        snap.connected
            && snap.devices.iter().any(|d| {
                d.device_id == spk_id && d.online && d.device_kind == DeviceKind::Speaker
            })
    })
    .await;

    // Wait for idle_release_secs = 1 to release speaker's idle audio output
    wait_for_condition(
        Duration::from_secs(4),
        "idle speaker releases audio output after 1s",
        || !spk_core.is_audio_output_open(),
    )
    .await;

    // Configure local WAV override for track-e2e-1 on both Peer and Speaker
    let track = noctune_api::Track {
        id: "track-e2e-1".into(),
        title: "E2E Sine".into(),
        duration_ms: 8000,
        available: true,
        ..Default::default()
    };
    peer_core.set_local_audio_override("track-e2e-1".into(), wav_path.display().to_string());
    spk_core.set_local_audio_override("track-e2e-1".into(), wav_path.display().to_string());

    // Start playing on Peer (Lossless quality)
    peer_core.play_queue(vec![track], 0, false).await;
    wait_for_condition(Duration::from_secs(5), "peer begins playing locally", || {
        peer_core.playback_target().is_local() && peer_core.state.read().is_playing
    })
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;

    // 2PC Transfer: Peer -> Speaker (while Speaker's audio output is idle-released!)
    peer_core.connect_transfer_to(spk_id.clone());
    wait_for_condition(
        Duration::from_secs(6),
        "2PC transfer Peer -> Speaker commits and reopens audio output",
        || {
            spk_core.playback_target().is_local()
                && spk_core.state.read().is_playing
                && spk_core.is_audio_output_open()
                && peer_core.playback_target().is_remote()
        },
    )
    .await;

    // Speaker's locked_quality (Standard) MUST be preserved across 2PC transfer from Lossless peer!
    assert_eq!(spk_core.locked_quality(), Some(AudioQuality::Standard));
    assert_eq!(
        spk_core.state.read().settings.quality,
        AudioQuality::Standard
    );

    // Playback position advances on headless sink
    let pos_before = spk_core.live_position_secs();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let pos_after = spk_core.live_position_secs();
    assert!(
        pos_after > pos_before,
        "expected speaker playback position to advance ({pos_before} -> {pos_after})"
    );

    // Remote SetVolume above max_volume=60 clamps to 0.60 and publishes back to Peer
    peer_core.set_volume(0.95);
    wait_for_condition(
        Duration::from_secs(5),
        "remote SetVolume(0.95) clamped to 0.60 on speaker & peer",
        || {
            (spk_core.state.read().volume - 0.60).abs() < 1e-4
                && (peer_core.connect_snapshot().active_device_volume - 0.60).abs() < 1e-4
        },
    )
    .await;

    // Remote Seek
    peer_core.seek_secs(2.5).await;
    wait_for_condition(
        Duration::from_secs(5),
        "remote Seek(2.5s) updates speaker position",
        || spk_core.live_position_secs() >= 2.2,
    )
    .await;

    // Remote Pause -> idle_release_secs = 1 releases audio output again
    peer_core.pause();
    wait_for_condition(Duration::from_secs(4), "speaker pauses", || {
        !spk_core.state.read().is_playing
    })
    .await;
    wait_for_condition(
        Duration::from_secs(4),
        "paused speaker releases audio output after 1s",
        || !spk_core.is_audio_output_open(),
    )
    .await;

    // Remote Play reopens audio output & resumes playback
    peer_core.play();
    wait_for_condition(
        Duration::from_secs(5),
        "remote Play reopens audio output and resumes playback",
        || spk_core.is_audio_output_open() && spk_core.state.read().is_playing,
    )
    .await;

    // 2PC Transfer: Speaker -> Peer
    peer_core.connect_listen_here();
    wait_for_condition(
        Duration::from_secs(6),
        "2PC transfer Speaker -> Peer commits",
        || peer_core.playback_target().is_local() && spk_core.playback_target().is_remote(),
    )
    .await;

    // Trigger SpeakerDaemon graceful shutdown -> DeviceSleep delivered before WS close
    let _ = shutdown_tx.send(());
    daemon_task
        .await
        .expect("daemon task join")
        .expect("daemon exits cleanly");

    assert!(!spk_core.is_audio_output_open());
    assert!(!spk_core.connect_engine().is_connected());

    wait_for_condition(
        Duration::from_secs(5),
        "peer receives RoomPresence offline/sleeping for speaker",
        || {
            peer_core
                .connect_snapshot()
                .devices
                .iter()
                .find(|d| d.device_id == spk_id)
                .is_some_and(|d| !d.online || d.is_sleeping)
        },
    )
    .await;

    peer_core.shutdown_gracefully().await;
    relay.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn subprocess_sigterm_exits_zero_and_sends_device_sleep() {
    let dir = TempDirGuard::new("noctune-e2e-sigterm");
    let relay = spawn_test_relay().await;
    let room = RoomIdentity::generate().expect("room identity");
    let peer_id = DeviceIdentity::generate().expect("peer identity");

    let (peer, mut peer_events) = make_peer_engine(&relay, &room, &peer_id, "Watcher", vec![]);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !peer.is_connected() {
            if peer_events.recv().await.is_none() {
                panic!("peer events ended");
            }
        }
    })
    .await
    .expect("peer connects");

    // Pair speaker subprocess data dir via SPAKE2 code so Watcher's RoomManifest includes it
    peer.create_spake2_code();
    let raw_code = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(code) = peer.snapshot().spake2_code {
                return code;
            }
            if peer_events.recv().await.is_none() {
                panic!("peer events ended waiting for spake2 code");
            }
        }
    })
    .await
    .expect("peer generates spake2 code");

    let spk_data_dir = dir.path().join("spk_subproc");
    std::fs::create_dir_all(&spk_data_dir).expect("create spk_data_dir");
    let pair_out = pair_speaker(PairOptions {
        source: PairSource::Code(raw_code),
        name: Some("Subproc Speaker".into()),
        relay_mode: Some(SpeakerRelayMode::Private),
        relay_url: Some(relay.http_url().to_string()),
        data_dir: Some(spk_data_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
    })
    .await
    .expect("pair subprocess data dir");

    let bin_path = env!("CARGO_BIN_EXE_noctune-speaker");
    let data_dir_str = spk_data_dir.to_str().expect("utf8 temp dir path");
    let mut child = std::process::Command::new(bin_path)
        .args([
            "--data-dir",
            data_dir_str,
            "run",
            "--headless-audio",
            "--allow-unauthenticated",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn noctune-speaker binary");

    let pid = child.id();
    let spk_id = pair_out.device_id.clone();

    wait_for_condition(
        Duration::from_secs(8),
        "peer sees subprocess speaker online as DeviceKind::Speaker",
        || {
            while peer_events.try_recv().is_ok() {}
            if let Ok(Some(exit)) = child.try_wait() {
                panic!("noctune-speaker exited prematurely with {exit}");
            }
            peer.snapshot().devices.iter().any(|d| {
                d.device_id == spk_id && d.online && d.device_kind == DeviceKind::Speaker
            })
        },
    )
    .await;

    // Send real OS SIGTERM
    let kill_status = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("send SIGTERM");
    assert!(kill_status.success());

    let wait_res = tokio::task::spawn_blocking(move || child.wait_with_output())
        .await
        .expect("join wait")
        .expect("wait_with_output");
    assert!(
        wait_res.status.success(),
        "expected exit code 0 on SIGTERM, got {:?}, stderr: {}",
        wait_res.status.code(),
        String::from_utf8_lossy(&wait_res.stderr)
    );

    let mut saw_sleep_or_offline = peer
        .snapshot()
        .devices
        .iter()
        .find(|d| d.device_id == spk_id)
        .is_some_and(|d| !d.online || d.is_sleeping);

    if !saw_sleep_or_offline {
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = peer_events.recv().await {
                if let ConnectEngineEvent::SnapshotChanged(s) = ev
                    && s.devices
                        .iter()
                        .find(|d| d.device_id == spk_id)
                        .is_some_and(|d| !d.online || d.is_sleeping)
                {
                    saw_sleep_or_offline = true;
                    break;
                }
            }
        })
        .await
        .expect("peer observes speaker offline/sleeping after SIGTERM");
    }
    assert!(saw_sleep_or_offline);

    peer.shutdown();
    relay.shutdown().await;
}
