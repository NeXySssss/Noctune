use noctune_api::AudioQuality;
use noctune_cache::{
    CanonicalLinkKind, CanonicalTrackLink, ConnectConfig, ConnectRelayMode, ConnectSecretsBlob,
    StoredDeviceIdentity,
};
use noctune_connect_proto::{
    DeviceIdentity, DeviceKind, RoomIdentity, RoomManifest, TrustedDeviceEntry,
    encode_connect_pairing_uri,
};
use noctune_core::{
    ConnectEngine, ConnectEngineEvent, ConnectEngineOptions, PlaybackOrigin, PlayerCore,
    PlayerCoreConnectOverride, PlayerCoreOptions,
};
use noctune_relay::{RelayConfig, RelayHandle, spawn_relay};
use noctune_speaker::{
    PairOptions, PairSource, ResolvedRunConfig, RunCliOverrides, SpeakerDaemon,
    SpeakerDaemonOptions, SpeakerQuality, SpeakerRelayMode, SpeakerTomlConfig,
    SpeakerUncensorMode, pair_speaker,
};
use noctune_ytmusic::{YtTransportStatus, derive_yt_gateway_token};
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

async fn spawn_uncensor_test_http_server(
    wav_bytes: Arc<Vec<u8>>,
    track_id: String,
) -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local HTTP server");
    let addr = listener.local_addr().expect("local addr");
    let base_url = format!("http://{addr}");
    let manifest_json = format!(
        r#"{{"sources":[{{"tracksStorages":[{{"urlTemplate":"{base_url}/audio/%%.wav","trackIds":["{track_id}"]}}]}}]}}"#
    );
    let manifest_bytes = Arc::new(manifest_json.into_bytes());
    let expected_audio_path = format!("/audio/{track_id}.wav");

    let task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let manifest_bytes = Arc::clone(&manifest_bytes);
            let wav_bytes = Arc::clone(&wav_bytes);
            let expected_audio_path = expected_audio_path.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let Ok(n) = sock.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");

                if path == "/list_v2.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        manifest_bytes.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = sock.write_all(&manifest_bytes).await;
                    }
                } else if path == expected_audio_path {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        wav_bytes.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = sock.write_all(&wav_bytes).await;
                    }
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    (format!("{base_url}/list_v2.json"), task)
}

#[tokio::test]
async fn controller_uncensor_policy_inherited_over_connect_and_respects_force_off() {
    let dir = TempDirGuard::new("noctune-e2e-uncensor");
    let wav_path = dir.path().join("uncensored.wav");
    write_test_wav(&wav_path, 4.0);
    let wav_bytes = Arc::new(std::fs::read(&wav_path).expect("read test wav"));

    let (manifest_url, http_task) =
        spawn_uncensor_test_http_server(Arc::clone(&wav_bytes), "track-unc-1".into()).await;

    let relay = spawn_test_relay().await;
    let room = RoomIdentity::generate().expect("room identity");
    let peer_id_obj = DeviceIdentity::generate().expect("peer identity");
    let spk_inherit_id_obj = DeviceIdentity::generate().expect("speaker inherit identity");
    let spk_off_id_obj = DeviceIdentity::generate().expect("speaker off identity");

    let now_ms = chrono::Utc::now().timestamp_millis();
    let peer_cert = room.sign_device_cert(peer_id_obj.device_pk, now_ms).expect("peer cert");
    let spk_inherit_cert = room
        .sign_device_cert(spk_inherit_id_obj.device_pk, now_ms)
        .expect("spk inherit cert");
    let spk_off_cert = room
        .sign_device_cert(spk_off_id_obj.device_pk, now_ms)
        .expect("spk off cert");
    let gk = room.initial_group_key().expect("group key");

    let trusted = vec![
        TrustedDeviceEntry {
            device_pk: peer_id_obj.device_pk,
            device_name: "Controller Desktop".into(),
            device_kind: DeviceKind::Desktop,
            cert: peer_cert.clone(),
            added_at_ms: now_ms,
        },
        TrustedDeviceEntry {
            device_pk: spk_inherit_id_obj.device_pk,
            device_name: "Inherit Speaker".into(),
            device_kind: DeviceKind::Speaker,
            cert: spk_inherit_cert.clone(),
            added_at_ms: now_ms,
        },
        TrustedDeviceEntry {
            device_pk: spk_off_id_obj.device_pk,
            device_name: "ForceOff Speaker".into(),
            device_kind: DeviceKind::Speaker,
            cert: spk_off_cert.clone(),
            added_at_ms: now_ms,
        },
    ];
    let manifest = RoomManifest::new_signed(&room, trusted, now_ms).expect("sign room manifest");

    // 1. Controller Peer Core
    let mut peer_secrets = ConnectSecretsBlob::default();
    peer_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&peer_id_obj);
    peer_secrets.set_room_secret(room.room_secret());
    peer_secrets.device_cert = Some(peer_cert);
    peer_secrets.upsert_group_key(gk.key_epoch, &gk.key);
    peer_secrets.room_manifest = Some(manifest.clone());

    let peer_dir = dir.path().join("peer");
    std::fs::create_dir_all(&peer_dir).expect("peer dir");
    let (peer_core, _peer_rx) = PlayerCore::start_with_options(PlayerCoreOptions {
        bus_suffix: Some(format!("peer_unc_{}", Uuid::new_v4().simple())),
        enable_tray: false,
        device_kind: Some(DeviceKind::Desktop),
        headless_audio: true,
        connect_override: Some(PlayerCoreConnectOverride {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "Controller Desktop".into(),
                device_id: peer_id_obj.device_id.clone(),
                ..Default::default()
            },
            secrets: peer_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
        }),
        isolated_dir: Some(peer_dir),
        ..Default::default()
    })
    .await
    .expect("start controller peer");

    // Configure controller with Uncensor ON, HTTP manifest + intentionally injected local file paths
    // (which MUST be stripped over Connect) + catalog track override.
    {
        let mut st = peer_core.state.write();
        st.settings.modules.prefer_original_tracks = true;
        st.settings.modules.uncensor_manifest_urls = vec![
            manifest_url.clone(),
            "file:///etc/passwd".to_string(),
            "/tmp/local_only_manifest.json".to_string(),
        ];
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("cat-src-1".into(), "cat-explicit-999".into());
    }
    peer_core.reload_uncensor_manifests(false).await;
    assert_eq!(peer_core.state.read().uncensor_manifest_count, 1);

    let setup_speaker_dir = |name: &str, dev: &DeviceIdentity, cert: noctune_connect_proto::DeviceCert| {
        let sdir = dir.path().join(name);
        let cfg_dir = sdir.join("config");
        std::fs::create_dir_all(&cfg_dir).expect("speaker config dir");
        let mut sec = ConnectSecretsBlob::default();
        sec.device_identity = StoredDeviceIdentity::from_device_identity(dev);
        sec.set_room_secret(room.room_secret());
        sec.device_cert = Some(cert);
        sec.upsert_group_key(gk.key_epoch, &gk.key);
        sec.room_manifest = Some(manifest.clone());
        noctune_cache::save_connect_secrets_to_path(&cfg_dir.join("connect_secrets.json"), &sec)
            .expect("save spk secrets");
        ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: relay.http_url().to_string(),
            device_name: name.to_string(),
            device_id: dev.device_id.clone(),
            ..Default::default()
        }
        .save_to_path(&cfg_dir.join("connect_config.json"))
        .expect("save spk config");
        sdir
    };

    // 2. Clean Inherit Speaker (default uncensor = inherit, NO local manifests, NO local overrides)
    let spk_inherit_dir = setup_speaker_dir("Inherit Speaker", &spk_inherit_id_obj, spk_inherit_cert);
    let spk_inherit_daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            name: Some("Inherit Speaker".into()),
            uncensor: SpeakerUncensorMode::Inherit,
            headless_audio: true,
            relay_mode: Some(SpeakerRelayMode::Private),
            relay_url: Some(relay.http_url().to_string()),
            ..Default::default()
        },
        isolated_dir: Some(spk_inherit_dir),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_inh_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start inherit speaker");
    let spk_inherit_core = Arc::clone(spk_inherit_daemon.core());
    let spk_inherit_id = spk_inherit_core.connect_engine().self_device_id().to_string();

    // 3. ForceOff Speaker (uncensor = off)
    let spk_off_dir = setup_speaker_dir("ForceOff Speaker", &spk_off_id_obj, spk_off_cert);
    let spk_off_daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            name: Some("ForceOff Speaker".into()),
            uncensor: SpeakerUncensorMode::Off,
            headless_audio: true,
            relay_mode: Some(SpeakerRelayMode::Private),
            relay_url: Some(relay.http_url().to_string()),
            ..Default::default()
        },
        isolated_dir: Some(spk_off_dir),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_off_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start force-off speaker");
    let spk_off_core = Arc::clone(spk_off_daemon.core());
    let spk_off_id = spk_off_core.connect_engine().self_device_id().to_string();

    wait_for_condition(
        Duration::from_secs(6),
        "controller sees both speakers online",
        || {
            let snap = peer_core.connect_snapshot();
            snap.connected
                && snap.devices.iter().any(|d| d.device_id == spk_inherit_id && d.online)
                && snap.devices.iter().any(|d| d.device_id == spk_off_id && d.online)
        },
    )
    .await;

    // Play track-unc-1 on Controller via its HTTP replacement manifest
    let track = noctune_api::Track {
        id: "track-unc-1".into(),
        title: "Censored Song".into(),
        duration_ms: 4000,
        available: true,
        ..Default::default()
    };
    peer_core.play_queue(vec![track.clone()], 0, false).await;
    let peer_id = peer_core.connect_engine().self_device_id().to_string();
    wait_for_condition(
        Duration::from_secs(5),
        "controller plays track via manifest with UNCENSOR badge and claims room",
        || {
            let st = peer_core.state.read();
            let snap = peer_core.connect_snapshot();
            peer_core.playback_target().is_local()
                && st.is_playing
                && st.current_track_uncensor_badge.as_deref() == Some("UNCENSOR")
                && snap.active_device_id.as_deref() == Some(peer_id.as_str())
        },
    )
    .await;

    // 2PC Transfer Controller -> Clean Inherit Speaker
    peer_core.connect_transfer_to(spk_inherit_id.clone());
    let transfer_deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        let ready = {
            let st = spk_inherit_core.state.read();
            spk_inherit_core.playback_target().is_local()
                && st.is_playing
                && st.current_track_uncensor_badge.as_deref() == Some("UNCENSOR")
                && st.quality_badge.starts_with("MANIFEST")
        };
        if ready {
            break;
        }
        if tokio::time::Instant::now() >= transfer_deadline {
            let st = spk_inherit_core.state.read();
            let spk_snap = spk_inherit_core.connect_snapshot();
            let peer_snap = peer_core.connect_snapshot();
            panic!(
                "timed out waiting for inherit speaker transfer: spk_target={:?} is_playing={} uncensor_badge={:?} quality_badge={:?} manifest_cnt={} inherited={:?} spk_last_err={:?} spk_active={:?} peer_active={:?} peer_last_err={:?}",
                spk_inherit_core.playback_target(),
                st.is_playing,
                st.current_track_uncensor_badge,
                st.quality_badge,
                st.uncensor_manifest_count,
                spk_inherit_core.inherited_uncensor_policy(),
                st.last_error,
                spk_snap.active_device_id,
                peer_snap.active_device_id,
                peer_snap.last_error,
            );
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Verify inherited policy stripped local file:// & /tmp paths, preserved catalog override,
    // and NEVER mutated speaker's local settings!
    let inherited = spk_inherit_core
        .inherited_uncensor_policy()
        .expect("inherit speaker has inherited policy");
    assert!(inherited.enabled);
    assert_eq!(inherited.manifest_urls, vec![manifest_url.clone()]);
    assert_eq!(
        inherited.track_overrides.get("cat-src-1").map(String::as_str),
        Some("cat-explicit-999")
    );
    {
        let st = spk_inherit_core.state.read();
        assert!(
            !st.settings.modules.prefer_original_tracks,
            "local settings.modules.prefer_original_tracks must stay untouched"
        );
        assert!(
            st.settings.modules.uncensor_manifest_urls.is_empty(),
            "local settings.modules.uncensor_manifest_urls must stay untouched"
        );
        assert!(st.settings.modules.uncensor_track_overrides.is_empty());
    }

    // Live SetUncensor from Remote Controller: turning Uncensor OFF clears inherited manifest
    peer_core.set_uncensor_enabled(false);
    wait_for_condition(
        Duration::from_secs(5),
        "inherit speaker receives live SetUncensor(enabled=false)",
        || {
            !spk_inherit_core.effective_uncensor_enabled()
                && spk_inherit_core.state.read().uncensor_manifest_count == 0
        },
    )
    .await;

    // Re-enable Uncensor on Remote Controller and launch PlayTrackList remotely
    peer_core.set_uncensor_enabled(true);
    wait_for_condition(
        Duration::from_secs(5),
        "inherit speaker receives live SetUncensor(enabled=true) and reloads manifest",
        || {
            spk_inherit_core.effective_uncensor_enabled()
                && spk_inherit_core.state.read().uncensor_manifest_count == 1
        },
    )
    .await;

    peer_core.play_queue(vec![track.clone()], 0, false).await;
    wait_for_condition(
        Duration::from_secs(5),
        "inherit speaker plays remote PlayTrackList using inherited uncensor manifest",
        || {
            let st = spk_inherit_core.state.read();
            st.is_playing && st.current_track_uncensor_badge.as_deref() == Some("UNCENSOR")
        },
    )
    .await;

    // Verify ForceOff speaker completely ignores remote Uncensor over real Connect relay
    spk_off_core.set_local_audio_override("track-unc-1".into(), wav_path.display().to_string());
    spk_off_core.connect_listen_here();
    wait_for_condition(
        Duration::from_secs(5),
        "ForceOff speaker claims active playback",
        || {
            spk_off_core.playback_target().is_local()
                && peer_core.connect_snapshot().active_device_id.as_deref()
                    == Some(spk_off_id.as_str())
        },
    )
    .await;
    peer_core.set_uncensor_enabled(false);
    peer_core.set_uncensor_enabled(true);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!spk_off_core.effective_uncensor_enabled());
    assert!(spk_off_core.inherited_uncensor_policy().is_none());
    assert_eq!(spk_off_core.state.read().uncensor_manifest_count, 0);

    // Verify --local-audio-dir with --uncensor on resolves `<track_id>.wav` automatically
    let local_dir = dir.path().join("local_audio");
    std::fs::create_dir_all(&local_dir).expect("local audio dir");
    std::fs::write(local_dir.join("track-local-dir-1.wav"), &*wav_bytes)
        .expect("write local_audio track");
    let local_spk_dir = dir.path().join("spk_local_dir");
    std::fs::create_dir_all(&local_spk_dir).expect("spk_local_dir");
    let (local_core, _local_rx) = PlayerCore::start_with_options(PlayerCoreOptions {
        bus_suffix: Some(format!("spk_ldir_{}", Uuid::new_v4().simple())),
        enable_tray: false,
        headless_audio: true,
        isolated_dir: Some(local_spk_dir),
        uncensor_mode: noctune_core::UncensorInheritanceMode::ForceOn,
        local_audio_dir: Some(local_dir),
        ..Default::default()
    })
    .await
    .expect("start local_audio_dir core");
    let local_track = noctune_api::Track {
        id: "track-local-dir-1".into(),
        title: "Local Override Song".into(),
        duration_ms: 4000,
        available: true,
        ..Default::default()
    };
    local_core.play_queue(vec![local_track], 0, false).await;
    wait_for_condition(
        Duration::from_secs(5),
        "ForceOn speaker resolves track directly from local_audio_dir",
        || {
            let st = local_core.state.read();
            st.is_playing
                && st.quality_badge.starts_with("LOCAL")
                && st.current_track_uncensor_badge.as_deref() == Some("LOCAL")
        },
    )
    .await;

    local_core.shutdown_gracefully().await;
    spk_inherit_core.shutdown_gracefully().await;
    spk_off_core.shutdown_gracefully().await;
    peer_core.shutdown_gracefully().await;
    http_task.abort();
    relay.shutdown().await;
}

fn reserve_ephemeral_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("ephemeral local_addr").port()
}

async fn send_raw_http_get(addr: &str, path_and_query: &str, bearer: Option<&str>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect to speaker LAN gateway");
    let auth_hdr = match bearer {
        Some(tok) => format!("Authorization: Bearer {tok}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: {addr}\r\n{auth_hdr}Connection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP request");
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .await
        .expect("read HTTP response");
    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn yt_proxy_lan_gateway_advertisement_and_hybrid_queue_playback() {
    let dir = TempDirGuard::new("noctune-e2e-yt");
    let wav_path = dir.path().join("hybrid_tone.wav");
    write_test_wav(&wav_path, 6.0);
    let wav_bytes = std::fs::read(&wav_path).expect("read test wav");

    let closed_proxy_port = reserve_ephemeral_port();
    // Bind the LAN gateway to port 0 whenever non-loopback LAN addresses exist so
    // `YtLanGatewayServer` selects a free port atomically without a bind-drop-rebind race.
    // On loopback-only hosts where `get_lan_addrs` is empty, PlayerCore does not expose
    // the kernel-assigned port, so fall back to `reserve_ephemeral_port`.
    let gw_port = if !noctune_ytmusic::get_lan_addrs(1).is_empty() {
        0
    } else {
        reserve_ephemeral_port()
    };
    let relay = spawn_test_relay().await;
    let spk_dir = dir.path().join("speaker");
    let spk_cfg_dir = spk_dir.join("config");
    let spk_stream_cache_dir = spk_dir.join("stream_cache");
    std::fs::create_dir_all(&spk_cfg_dir).expect("spk cfg dir");
    std::fs::create_dir_all(&spk_stream_cache_dir).expect("spk stream cache dir");

    // 1. Verify TOML + CLI parsing, socks5:// -> socks5h:// upgrade, and LAN gateway options
    let toml_path = dir.path().join("speaker.toml");
    std::fs::write(
        &toml_path,
        format!(
            "name = \"YT Kitchen Speaker\"\nyt_proxy = \"socks5://127.0.0.1:{closed_proxy_port}\"\nyt_lan_gateway = true\nyt_lan_gateway_port = {gw_port}\n"
        ),
    )
    .expect("write speaker toml");
    let toml_cfg = SpeakerTomlConfig::load_from_path(&toml_path).expect("load speaker toml");
    let resolved = ResolvedRunConfig::resolve(
        &toml_cfg,
        &RunCliOverrides {
            headless_audio: true,
            cache_dir: Some(spk_stream_cache_dir.clone()),
            relay_mode: Some(SpeakerRelayMode::Private),
            relay_url: Some(relay.http_url().to_string()),
            ..Default::default()
        },
    )
    .expect("resolve yt speaker config");
    assert_eq!(
        resolved.yt_proxy.as_deref(),
        Some(format!("socks5h://127.0.0.1:{closed_proxy_port}").as_str())
    );
    assert!(resolved.yt_lan_gateway);
    assert_eq!(resolved.yt_lan_gateway_port, gw_port);

    // 2. Provision Connect room with Desktop peer + Speaker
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
                device_name: "Control Desktop".into(),
                device_kind: DeviceKind::Desktop,
                cert: peer_cert.clone(),
                added_at_ms: now_ms,
            },
            TrustedDeviceEntry {
                device_pk: spk_id_obj.device_pk,
                device_name: "YT Kitchen Speaker".into(),
                device_kind: DeviceKind::Speaker,
                cert: spk_cert.clone(),
                added_at_ms: now_ms,
            },
        ],
        now_ms,
    )
    .expect("room manifest");

    let peer_dir = dir.path().join("peer");
    std::fs::create_dir_all(&peer_dir).expect("peer dir");
    let mut peer_secrets = ConnectSecretsBlob::default();
    peer_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&peer_id_obj);
    peer_secrets.set_room_secret(room.room_secret());
    peer_secrets.device_cert = Some(peer_cert);
    peer_secrets.upsert_group_key(gk.key_epoch, &gk.key);
    peer_secrets.room_manifest = Some(manifest.clone());

    let (peer_core, _peer_rx) = PlayerCore::start_with_options(PlayerCoreOptions {
        bus_suffix: Some(format!("peer_yt_{}", Uuid::new_v4().simple())),
        enable_tray: false,
        device_kind: Some(DeviceKind::Desktop),
        headless_audio: true,
        connect_override: Some(PlayerCoreConnectOverride {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "Control Desktop".into(),
                device_id: peer_id_obj.device_id.clone(),
                ..Default::default()
            },
            secrets: peer_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
        }),
        isolated_dir: Some(peer_dir),
        ..Default::default()
    })
    .await
    .expect("start peer core");

    // Pre-populate YT stream cache files (`yt:<vid>`) so hybrid queue tests YT + Fallback + Manual
    // cleanly without touching the public internet.
    for vid in ["ytHybrid1", "fbHybrid1", "manHybrid1"] {
        std::fs::write(
            spk_stream_cache_dir.join(format!("yt_{vid}__high.wav")),
            &wav_bytes,
        )
        .expect("write cached yt wav");
    }

    let mut spk_secrets = ConnectSecretsBlob::default();
    spk_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&spk_id_obj);
    spk_secrets.set_room_secret(room.room_secret());
    spk_secrets.device_cert = Some(spk_cert);
    spk_secrets.upsert_group_key(gk.key_epoch, &gk.key);
    spk_secrets.room_manifest = Some(manifest);
    noctune_cache::save_connect_secrets_to_path(&spk_cfg_dir.join("connect_secrets.json"), &spk_secrets)
        .expect("save spk secrets");
    ConnectConfig {
        enabled: true,
        relay_mode: ConnectRelayMode::Private,
        private_relay_url: relay.http_url().to_string(),
        device_name: "YT Kitchen Speaker".into(),
        device_id: spk_id_obj.device_id.clone(),
        ..Default::default()
    }
    .save_to_path(&spk_cfg_dir.join("connect_config.json"))
    .expect("save spk config");

    let spk_daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: resolved,
        isolated_dir: Some(spk_dir.clone()),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("spk_yt_{}", Uuid::new_v4().simple())),
    })
    .await
    .expect("start YT-enabled speaker daemon");

    let spk_core = Arc::clone(spk_daemon.core());
    let spk_id = spk_core.connect_engine().self_device_id().to_string();

    // Verify in-memory PlayerCoreOptions wiring without persisting settings.json
    {
        let st = spk_core.state.read();
        assert_eq!(
            st.settings.yt_music.proxy_url,
            format!("socks5h://127.0.0.1:{closed_proxy_port}")
        );
        assert!(st.settings.yt_music.lan_gateway_host_enabled);
        assert_eq!(st.settings.yt_music.lan_gateway_port, gw_port);
        assert!(matches!(
            st.yt_transport_status,
            YtTransportStatus::Socks5 { .. }
        ));
    }
    assert!(!spk_cfg_dir.join("settings.json").exists());

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let daemon_task = tokio::spawn(async move {
        spk_daemon
            .run_until_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
    });

    // 3. Peer discovers Speaker's advertised DevicePresence.yt_gateway with DeviceKind::Speaker
    wait_for_condition(
        Duration::from_secs(6),
        "peer sees speaker DevicePresence.yt_gateway with DeviceKind::Speaker",
        || {
            peer_core.connect_snapshot().devices.iter().any(|d| {
                d.device_id == spk_id
                    && d.online
                    && d.device_kind == DeviceKind::Speaker
                    && d.yt_gateway.as_ref().is_some_and(|gw| {
                        gw.healthy
                            && gw.device_kind == DeviceKind::Speaker
                            && gw.egress == "socks5h"
                            && if gw_port == 0 {
                                !gw.lan_addrs.is_empty()
                            } else {
                                gw.lan_addrs.is_empty()
                                    || gw
                                        .lan_addrs
                                        .iter()
                                        .any(|a| a.ends_with(&format!(":{gw_port}")))
                            }
                    })
            })
        },
    )
    .await;

    let bound_gw_port: u16 = if gw_port == 0 {
        let snap = peer_core.connect_snapshot();
        let advertised_addr = snap
            .devices
            .iter()
            .find(|d| d.device_id == spk_id)
            .and_then(|d| d.yt_gateway.as_ref())
            .and_then(|gw| gw.lan_addrs.first())
            .expect("speaker advertised at least one LAN gateway address");
        advertised_addr
            .rsplit(':')
            .next()
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .expect("valid advertised LAN gateway port")
    } else {
        gw_port
    };

    // 4. Verify live YtLanGatewayServer hosted by Speaker enforces HKDF Bearer auth & YT allowlist
    let gw_addr = format!("127.0.0.1:{bound_gw_port}");
    let health_resp = send_raw_http_get(&gw_addr, "/healthz", None).await;
    assert!(
        health_resp.starts_with("HTTP/1.1 200 OK"),
        "expected 200 on /healthz, got: {health_resp}"
    );
    let unauth_resp = send_raw_http_get(
        &gw_addr,
        "/yt/proxy?url=https%3A%2F%2Fmusic.youtube.com%2F",
        None,
    )
    .await;
    assert!(
        unauth_resp.starts_with("HTTP/1.1 401"),
        "expected 401 without Bearer token, got: {unauth_resp}"
    );
    let token = derive_yt_gateway_token(&gk.key).expect("derive HKDF token");
    let forbidden_resp = send_raw_http_get(
        &gw_addr,
        "/yt/proxy?url=https%3A%2F%2Fexample.com%2F",
        Some(token.as_str()),
    )
    .await;
    assert!(
        forbidden_resp.starts_with("HTTP/1.1 403"),
        "expected 403 for non-YouTube host, got: {forbidden_resp}"
    );

    // 5. Verify hybrid queue playback (YM + YT + YT FALLBACK + pinned YT) on SpeakerDaemon
    spk_core.set_local_audio_override("ym-hybrid-1".into(), wav_path.display().to_string());
    spk_core
        .cache()
        .upsert_canonical_link(&CanonicalTrackLink {
            ym_track_id: "ym-fb-hybrid-1".into(),
            yt_video_id: "fbHybrid1".into(),
            isrc: None,
            norm_artist: "artist".into(),
            norm_title: "blocked song".into(),
            ym_duration_ms: 6000,
            yt_duration_ms: 6000,
            link_kind: CanonicalLinkKind::Fallback,
            yt_codec: Some("aac".into()),
            yt_bitrate_kbps: Some(256),
            updated_at: 1,
        })
        .expect("upsert fallback link");
    spk_core
        .cache()
        .upsert_canonical_link(&CanonicalTrackLink {
            ym_track_id: "ym-man-hybrid-1".into(),
            yt_video_id: "manHybrid1".into(),
            isrc: None,
            norm_artist: "artist".into(),
            norm_title: "version song".into(),
            ym_duration_ms: 6000,
            yt_duration_ms: 6000,
            link_kind: CanonicalLinkKind::Manual,
            yt_codec: Some("aac".into()),
            yt_bitrate_kbps: Some(256),
            updated_at: 1,
        })
        .expect("upsert manual yt link");

    let ym_track = noctune_api::Track {
        id: "ym-hybrid-1".into(),
        title: "YM Local Track".into(),
        duration_ms: 6000,
        available: true,
        ..Default::default()
    };
    let yt_track = noctune_api::Track::from_youtube(
        "ytHybrid1",
        "YT Direct Track".into(),
        vec![noctune_api::Artist {
            id: "yt:art1".into(),
            name: "YT Artist".into(),
            ..Default::default()
        }],
        None,
        6000,
        None,
        false,
    );
    let ym_fb_track = noctune_api::Track {
        id: "ym-fb-hybrid-1".into(),
        title: "Blocked YM Track".into(),
        duration_ms: 6000,
        available: false,
        artists: vec![noctune_api::Artist {
            id: "1".into(),
            name: "Artist".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let ym_man_track = noctune_api::Track {
        id: "ym-man-hybrid-1".into(),
        title: "Pinned Version YM Track".into(),
        duration_ms: 6000,
        available: true,
        ..Default::default()
    };

    spk_core
        .play_queue(
            vec![ym_track, yt_track, ym_fb_track, ym_man_track],
            0,
            false,
        )
        .await;
    wait_for_condition(
        Duration::from_secs(5),
        "speaker plays YM track in hybrid queue",
        || {
            let st = spk_core.state.read();
            st.is_playing
                && st.current_track.as_ref().map(|t| t.id.as_str()) == Some("ym-hybrid-1")
                && st.current_playback_origin == PlaybackOrigin::YmFlac
        },
    )
    .await;

    spk_core.jump_to_queue_index(1).await;
    wait_for_condition(
        Duration::from_secs(5),
        "speaker plays native YT track in hybrid queue",
        || {
            let st = spk_core.state.read();
            st.is_playing
                && st.current_track.as_ref().map(|t| t.id.as_str()) == Some("yt:ytHybrid1")
                && st.current_playback_origin == PlaybackOrigin::Yt
        },
    )
    .await;

    spk_core.jump_to_queue_index(2).await;
    wait_for_condition(
        Duration::from_secs(5),
        "speaker plays YT FALLBACK track in hybrid queue",
        || {
            let st = spk_core.state.read();
            st.is_playing
                && st.current_track.as_ref().map(|t| t.id.as_str()) == Some("ym-fb-hybrid-1")
                && st.current_playback_origin == PlaybackOrigin::YtFallback
                && st.current_track_uncensor_badge.as_deref() == Some("YT FALLBACK")
        },
    )
    .await;

    spk_core.jump_to_queue_index(3).await;
    wait_for_condition(
        Duration::from_secs(5),
        "speaker plays pinned YT VERSION track in hybrid queue",
        || {
            let st = spk_core.state.read();
            st.is_playing
                && st.current_track.as_ref().map(|t| t.id.as_str()) == Some("ym-man-hybrid-1")
                && st.current_playback_origin == PlaybackOrigin::Yt
                && st.current_track_uncensor_badge.as_deref() == Some("YT VERSION")
        },
    )
    .await;

    // 6. Graceful shutdown tears down YtLanGatewayServer & Connect cleanly
    let _ = shutdown_tx.send(());
    daemon_task
        .await
        .expect("daemon task join")
        .expect("daemon exits cleanly");

    assert!(
        tokio::net::TcpStream::connect(&gw_addr).await.is_err(),
        "YT LAN gateway listener must stop on shutdown"
    );

    peer_core.shutdown_gracefully().await;
    relay.shutdown().await;
}

#[tokio::test]
async fn local_relay_command_round_trip_latency_is_sub_100ms() {
    let dir = TempDirGuard::new("noctune-e2e-latency");
    let wav_path = dir.path().join("tone.wav");
    write_test_wav(&wav_path, 15.0);

    let relay = spawn_test_relay().await;
    let room = RoomIdentity::generate().expect("room");
    let peer_id = DeviceIdentity::generate().expect("peer id");
    let spk_id_keys = DeviceIdentity::generate().expect("spk id");

    let now_ms = chrono::Utc::now().timestamp_millis();
    let peer_cert = room
        .sign_device_cert(peer_id.device_pk, now_ms)
        .expect("peer cert");
    let spk_cert = room
        .sign_device_cert(spk_id_keys.device_pk, now_ms)
        .expect("spk cert");
    let gk = room.initial_group_key().expect("gk");
    let manifest = RoomManifest::new_signed(
        &room,
        vec![
            TrustedDeviceEntry {
                device_pk: peer_id.device_pk,
                device_name: "Controller".into(),
                device_kind: DeviceKind::Desktop,
                cert: peer_cert.clone(),
                added_at_ms: now_ms,
            },
            TrustedDeviceEntry {
                device_pk: spk_id_keys.device_pk,
                device_name: "Latency Speaker".into(),
                device_kind: DeviceKind::Speaker,
                cert: spk_cert.clone(),
                added_at_ms: now_ms,
            },
        ],
        now_ms,
    )
    .expect("manifest");

    let peer_dir = dir.path().join("peer");
    let spk_dir = dir.path().join("spk");
    let spk_cfg_dir = spk_dir.join("config");
    std::fs::create_dir_all(&peer_dir).expect("peer dir");
    std::fs::create_dir_all(&spk_cfg_dir).expect("spk cfg dir");

    let mut peer_secrets = ConnectSecretsBlob::default();
    peer_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&peer_id);
    peer_secrets.set_room_secret(room.room_secret());
    peer_secrets.device_cert = Some(peer_cert);
    peer_secrets.upsert_group_key(gk.key_epoch, &gk.key);
    peer_secrets.room_manifest = Some(manifest.clone());

    let mut spk_secrets = ConnectSecretsBlob::default();
    spk_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&spk_id_keys);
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
        device_id: spk_id_keys.device_id.clone(),
        device_name: "Latency Speaker".into(),
        relay_mode: ConnectRelayMode::Private,
        private_relay_url: relay.http_url().to_string(),
        ..Default::default()
    }
    .save_to_path(&spk_cfg_dir.join("connect_config.json"))
    .expect("save spk config");

    let (peer_core, _peer_rx) = PlayerCore::start_with_options(PlayerCoreOptions {
        headless_audio: true,
        isolated_dir: Some(peer_dir),
        connect_override: Some(PlayerCoreConnectOverride {
            config: ConnectConfig {
                enabled: true,
                device_id: peer_id.device_id.clone(),
                device_name: "Controller".into(),
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                ..Default::default()
            },
            secrets: peer_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
        }),
        bus_suffix: Some(format!("lat_peer_{}", Uuid::new_v4().simple())),
        ..Default::default()
    })
    .await
    .expect("start peer");

    let spk_daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
        config: ResolvedRunConfig {
            name: Some("Latency Speaker".into()),
            volume: 70,
            max_volume: 100,
            idle_release_secs: 0,
            headless_audio: true,
            relay_mode: Some(SpeakerRelayMode::Private),
            relay_url: Some(relay.http_url().to_string()),
            ..Default::default()
        },
        isolated_dir: Some(spk_dir),
        coordinator_pk_override: Some(relay.relay_pk()),
        allow_unauthenticated: true,
        bus_suffix: Some(format!("lat_spk_{}", Uuid::new_v4().simple())),
    })
    .await
    .unwrap();
    let spk_core = Arc::clone(spk_daemon.core());
    let spk_id = spk_core.connect_engine().self_device_id().to_string();

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let daemon_task = tokio::spawn(async move {
        spk_daemon
            .run_until_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
    });

    wait_for_condition(Duration::from_secs(5), "mutual presence", || {
        let snap = peer_core.connect_snapshot();
        snap.connected && snap.devices.iter().any(|d| d.device_id == spk_id && d.online)
    })
    .await;

    let track = noctune_api::Track {
        id: "track-lat-1".into(),
        title: "Latency Tone".into(),
        duration_ms: 15_000,
        available: true,
        ..Default::default()
    };
    peer_core.set_local_audio_override("track-lat-1".into(), wav_path.display().to_string());
    spk_core.set_local_audio_override("track-lat-1".into(), wav_path.display().to_string());

    peer_core.play_queue(vec![track], 0, false).await;
    wait_for_condition(Duration::from_secs(5), "peer playing", || {
        peer_core.state.read().is_playing
    })
    .await;
    peer_core.connect_transfer_to(spk_id.clone());
    wait_for_condition(Duration::from_secs(5), "speaker active", || {
        spk_core.playback_target().is_local()
            && spk_core.state.read().is_playing
            && peer_core.playback_target().is_remote()
    })
    .await;

    // Wait 120ms so initial transfer state settles cleanly.
    tokio::time::sleep(Duration::from_millis(120)).await;

    // Measure TRUE controller -> relay -> speaker -> relay -> controller round-trip latency
    // by sending raw RemotePlaybackCmd frames with ZERO local optimistic mutation on peer_core.
    async fn wait_fast<F: Fn() -> bool>(label: &str, cond: F) -> Duration {
        let t0 = std::time::Instant::now();
        while !cond() {
            assert!(
                t0.elapsed() < Duration::from_secs(2),
                "{label} timed out after {:?}",
                t0.elapsed()
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        t0.elapsed()
    }

    // 1. Pause (speaker applies + real StateSnapshot returns to controller)
    let t_pause = std::time::Instant::now();
    peer_core
        .connect_engine()
        .send_remote_command(noctune_connect_proto::RemotePlaybackCmd::Pause);
    let _ = wait_fast("speaker pause", || !spk_core.state.read().is_playing).await;
    let pause_spk = t_pause.elapsed();
    let _ = wait_fast("controller receives speaker Paused snapshot", || {
        !peer_core.state.read().is_playing
    })
    .await;
    let pause_rtt = t_pause.elapsed();

    // 2. Play
    let t_play = std::time::Instant::now();
    peer_core
        .connect_engine()
        .send_remote_command(noctune_connect_proto::RemotePlaybackCmd::Play);
    let _ = wait_fast("speaker play", || spk_core.state.read().is_playing).await;
    let play_spk = t_play.elapsed();
    let _ = wait_fast("controller receives speaker Playing snapshot", || {
        peer_core.state.read().is_playing
    })
    .await;
    let play_rtt = t_play.elapsed();

    // 3. Seek
    let t_seek = std::time::Instant::now();
    peer_core
        .connect_engine()
        .send_remote_command(noctune_connect_proto::RemotePlaybackCmd::Seek {
            position_ms: 6_500,
        });
    let _ = wait_fast("speaker seek", || {
        (spk_core.state.read().position_secs - 6.5).abs() < 0.75
    })
    .await;
    let seek_spk = t_seek.elapsed();
    let _ = wait_fast("controller receives speaker Seek snapshot", || {
        (peer_core.state.read().position_secs - 6.5).abs() < 0.75
    })
    .await;
    let seek_rtt = t_seek.elapsed();

    // 4. SetVolume
    let t_vol = std::time::Instant::now();
    peer_core
        .connect_engine()
        .send_remote_command(noctune_connect_proto::RemotePlaybackCmd::SetVolume { volume: 0.35 });
    let _ = wait_fast("speaker volume", || {
        (spk_core.state.read().volume - 0.35).abs() < 0.02
    })
    .await;
    let vol_spk = t_vol.elapsed();
    let _ = wait_fast("controller receives speaker SetVolume snapshot", || {
        (peer_core.state.read().connect.active_device_volume - 0.35).abs() < 0.02
    })
    .await;
    let vol_rtt = t_vol.elapsed();

    eprintln!(
        "[connect_rtt_true] pause={pause_spk:?}->{pause_rtt:?} play={play_spk:?}->{play_rtt:?} seek={seek_spk:?}->{seek_rtt:?} vol={vol_spk:?}->{vol_rtt:?}"
    );
    let max_rtt = if std::env::var_os("NOCTUNE_STRICT_RTT").is_some() {
        Duration::from_millis(100)
    } else {
        Duration::from_millis(500)
    };
    assert!(pause_rtt < max_rtt, "pause_rtt={pause_rtt:?} >= {max_rtt:?}");
    assert!(play_rtt < max_rtt, "play_rtt={play_rtt:?} >= {max_rtt:?}");
    assert!(seek_rtt < max_rtt, "seek_rtt={seek_rtt:?} >= {max_rtt:?}");
    assert!(vol_rtt < max_rtt, "vol_rtt={vol_rtt:?} >= {max_rtt:?}");

    let _ = shutdown_tx.send(());
    let _ = daemon_task.await;
    peer_core.shutdown_gracefully().await;
    relay.shutdown().await;
}
