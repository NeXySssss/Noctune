use futures_util::{SinkExt, StreamExt};
use noctune_api::{Album, Artist, AudioQuality, Track};
use noctune_cache::{
    ConnectConfig, ConnectRelayMode, ConnectSecretsBlob, RepeatMode,
};
use noctune_connect_proto::{
    ClockState, ClockSyncAction, CompactTrackMeta, DeviceIdentity, DeviceKind, PlaybackClock,
    PlaybackOriginWire, PubKey32, RoomIdentity, TrackSourceWire, WireMessage, YtGatewayInfo,
    parse_connect_pairing_uri, sign_room_assignment_with_key,
};
use noctune_core::{
    ConnectLocalState, CoreNotification, PlaybackOrigin, PlaybackTarget, PlayerCore,
    TrackPlaceholderExt,
};
use noctune_ytmusic::YtTransportStatus;
use noctune_relay::{RelayConfig, RelayHandle, spawn_relay};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use uuid::Uuid;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn write_test_wav(path: &Path, duration_secs: u32, freq_hz: f32) {
    let sample_rate: u32 = 44_100;
    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let num_samples = sample_rate * duration_secs;
    let data_bytes = num_samples * u32::from(channels) * u32::from(bits_per_sample / 8);
    let riff_size = 36 + data_bytes;

    let mut out = Vec::with_capacity((44 + data_bytes) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
    out.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = channels * (bits_per_sample / 8);
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for n in 0..num_samples {
        let t = n as f32 / sample_rate as f32;
        let sample = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * 0.15;
        let pcm = (sample * i16::MAX as f32) as i16;
        out.extend_from_slice(&pcm.to_le_bytes());
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create wav parent");
    }
    std::fs::write(path, out).expect("write test wav");
}

fn make_track(id: &str, title: &str, duration_ms: u64) -> Track {
    Track {
        id: id.to_string(),
        title: title.to_string(),
        duration_ms,
        available: true,
        artists: vec![Artist {
            id: "art_1".to_string(),
            name: "Noctune Test Artist".to_string(),
            ..Default::default()
        }],
        albums: vec![Album {
            id: "alb_1".to_string(),
            title: "Test Album".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn relay_cfg() -> RelayConfig {
    RelayConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
        max_conns_per_ip: 128,
        handshake_burst: 256,
        handshake_refill_per_sec: 256.0,
        ..RelayConfig::default()
    }
}

async fn spawn_isolated_core(
    tag: &str,
    dir: &Path,
    relay_http_url: &str,
    relay_pk: Option<PubKey32>,
    enabled: bool,
    room_secret: Option<[u8; 32]>,
) -> (Arc<PlayerCore>, mpsc::UnboundedReceiver<CoreNotification>) {
    let cfg = ConnectConfig {
        enabled,
        relay_mode: ConnectRelayMode::Private,
        private_relay_url: relay_http_url.to_string(),
        device_name: tag.to_string(),
        ..Default::default()
    };

    let mut secrets = ConnectSecretsBlob::new_fresh().expect("fresh ConnectSecretsBlob");
    if let Some(secret) = room_secret {
        secrets.set_room_secret(&secret);
    }
    let suffix = format!("noctune_e2e_{}_{}", tag, Uuid::new_v4().simple());
    PlayerCore::start_with_connect(
        Some(&suffix),
        false,
        cfg,
        secrets,
        relay_pk,
        false,
        Some(dir.to_path_buf()),
    )
    .await
    .expect("start_with_connect")
}

async fn wait_until_diag<F, D>(timeout: Duration, desc: &str, mut cond: F, diag: D)
where
    F: FnMut() -> bool,
    D: FnOnce() -> String,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if cond() {
        return;
    }
    let extra = diag();
    if extra.is_empty() {
        panic!("timed out after {timeout:?} waiting for: {desc}");
    }
    panic!("timed out after {timeout:?} waiting for: {desc}; {extra}");
}

async fn wait_until<F>(timeout: Duration, desc: &str, cond: F)
where
    F: FnMut() -> bool,
{
    wait_until_diag(timeout, desc, cond, String::new).await;
}

async fn pair_and_connect_three_cores(
    relay: &RelayHandle,
    dir_a: &Path,
    dir_b: &Path,
    dir_c: &Path,
) -> (Arc<PlayerCore>, Arc<PlayerCore>, Arc<PlayerCore>) {
    let room = RoomIdentity::generate().expect("room gen");
    let (core_a, _rx_a) = spawn_isolated_core(
        "CoreA",
        dir_a,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "CoreA connected", || {
        core_a.connect_snapshot().connected
    })
    .await;

    // Pair Core B via SPAKE2 8-char code
    let (core_b, _rx_b) = spawn_isolated_core(
        "CoreB",
        dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        false,
        None,
    )
    .await;
    core_a.connect_create_spake2_code();
    wait_until(Duration::from_secs(5), "CoreA spake2 code", || {
        core_a.connect_snapshot().spake2_code.is_some()
    })
    .await;
    let code = core_a
        .connect_snapshot()
        .spake2_code
        .expect("spake2 code present");
    core_b.connect_join_spake2_code(code);

    wait_until(Duration::from_secs(8), "CoreA and CoreB connected via SPAKE2", || {
        let sa = core_a.connect_snapshot();
        let sb = core_b.connect_snapshot();
        sa.connected
            && sb.connected
            && sa.room_id.is_some()
            && sa.room_id == sb.room_id
            && sa.devices.len() >= 2
            && sb.devices.len() >= 2
    })
    .await;

    // Pair Core C via QR URI (noctune-connect://v2/pair?...)
    core_a.connect_refresh_qr();
    wait_until(Duration::from_secs(3), "CoreA QR URI generated", || {
        core_a.connect_snapshot().pairing_qr_uri.is_some()
    })
    .await;
    let qr_uri = core_a
        .connect_snapshot()
        .pairing_qr_uri
        .expect("QR URI present");
    assert!(qr_uri.starts_with("noctune-connect://v2/pair?"));
    assert!(parse_connect_pairing_uri(&qr_uri).is_some());

    let (core_c, _rx_c) = spawn_isolated_core(
        "CoreC",
        dir_c,
        relay.http_url(),
        Some(relay.relay_pk()),
        false,
        None,
    )
    .await;
    core_c.connect_pair_qr_uri(qr_uri);

    wait_until(Duration::from_secs(6), "CoreC connected via QR URI", || {
        let sa = core_a.connect_snapshot();
        let sc = core_c.connect_snapshot();
        sa.connected
            && sc.connected
            && sa.room_id == sc.room_id
            && sa.devices.len() == 3
            && sc.devices.len() == 3
    })
    .await;

    (core_a, core_b, core_c)
}

#[tokio::test]
async fn e2e_spake2_qr_pairing_remote_facade_and_2pc_transfer_with_local_settings_uncensor_and_mywave() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-1");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let dir_c = tmp.path.join("c");

    let wav_1 = tmp.path.join("track_1.wav");
    let wav_2 = tmp.path.join("track_2.wav");
    let wav_3 = tmp.path.join("track_3.wav");
    let wav_4 = tmp.path.join("track_4.wav");
    let wav_unc_a = tmp.path.join("uncensor_local_a.wav");
    let wav_unc_b = tmp.path.join("canonical_offline_b.wav");
    write_test_wav(&wav_1, 10, 220.0);
    write_test_wav(&wav_2, 10, 330.0);
    write_test_wav(&wav_3, 10, 440.0);
    write_test_wav(&wav_4, 10, 550.0);
    write_test_wav(&wav_unc_a, 10, 660.0);
    write_test_wav(&wav_unc_b, 10, 770.0);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let (core_a, core_b, core_c) = pair_and_connect_three_cores(&relay, &dir_a, &dir_b, &dir_c).await;

    let id_a = core_a.connect_engine().self_device_id().to_string();
    let id_b = core_b.connect_engine().self_device_id().to_string();
    let id_c = core_c.connect_engine().self_device_id().to_string();

    // Configure distinct local settings on A & B (MUST survive transfer untouched!)
    {
        let mut st_a = core_a.state.write();
        st_a.settings.quality = AudioQuality::Lossless;
        st_a.settings.modules.local_audio_overrides.insert(
            "t1".to_string(),
            wav_1.to_string_lossy().to_string(),
        );
        st_a.settings.modules.local_audio_overrides.insert(
            "t2".to_string(),
            wav_2.to_string_lossy().to_string(),
        );
        st_a.settings.modules.local_audio_overrides.insert(
            "t3".to_string(),
            wav_3.to_string_lossy().to_string(),
        );
        st_a.settings.modules.local_audio_overrides.insert(
            "t4".to_string(),
            wav_4.to_string_lossy().to_string(),
        );
        st_a.settings.modules.local_audio_overrides.insert(
            "tr_uncensor".to_string(),
            wav_unc_a.to_string_lossy().to_string(),
        );
    }
    core_a.set_volume(0.80);

    {
        let mut st_b = core_b.state.write();
        st_b.settings.quality = AudioQuality::Standard;
        // Core B does NOT have local_audio_overrides for tr_uncensor; it falls back to canonical track_id!
        st_b.settings.modules.local_audio_overrides.insert(
            "t1".to_string(),
            wav_1.to_string_lossy().to_string(),
        );
    }
    core_b.set_volume(0.25);

    let t1 = make_track("t1", "Track One", 10_000);
    let t2 = make_track("t2", "Track Two", 10_000);
    let t3 = make_track("t3", "Track Three", 10_000);
    let t4 = make_track("t4", "Track Four", 10_000);
    let t_unc = make_track("tr_uncensor", "Uncensored Track", 10_000);

    // Core B stores canonical offline file for tr_uncensor (simulating canonical fallback when local Uncensor file is missing on B)
    core_b
        .cache()
        .save_offline_track(
            &t_unc,
            wav_unc_b.clone(),
            "wav",
            std::fs::metadata(&wav_unc_b).unwrap().len(),
        )
        .unwrap();

    // Core A plays locally -> auto-claims active ownership; Core B enters PlaybackTarget::Remote
    core_a
        .play_queue(vec![t1.clone(), t2.clone(), t3.clone()], 0, false)
        .await;
    wait_until(Duration::from_secs(5), "CoreA active & CoreB Remote", || {
        core_a.state.read().is_playing
            && core_a.playback_target().is_local()
            && core_b.playback_target()
                == PlaybackTarget::Remote {
                    device_id: id_a.clone(),
                    device_name: "CoreA".to_string(),
                }
            && core_b.state.read().queue.len() == 3
    })
    .await;

    // Core B sends Remote Facade commands without overwriting Core B's local volume (0.25)!
    core_b.set_volume(0.55);
    wait_until(Duration::from_secs(3), "CoreA volume updated remotely to 0.55", || {
        (core_a.state.read().volume - 0.55).abs() < 0.02
    })
    .await;
    assert!(
        (core_b.state.read().volume - 0.25).abs() < 0.01,
        "Remote set_volume must NEVER overwrite CoreB's local volume"
    );

    core_b.pause();
    wait_until(Duration::from_secs(3), "CoreA paused remotely", || {
        !core_a.state.read().is_playing
    })
    .await;

    core_b.play();
    wait_until(Duration::from_secs(3), "CoreA resumed remotely", || {
        core_a.state.read().is_playing
    })
    .await;

    core_b.seek_secs(4.2).await;
    wait_until(Duration::from_secs(3), "CoreA seeked remotely to ~4.2s", || {
        (core_a.live_position_secs() - 4.2).abs() < 1.0
    })
    .await;

    core_b.enqueue_next(t4.clone()).await;
    wait_until(Duration::from_secs(3), "CoreA received enqueue_next t4 & replicated", || {
        let qa: Vec<String> = core_a.state.read().queue.iter().map(|t| t.id.clone()).collect();
        let qb: Vec<String> = core_b.state.read().queue.iter().map(|t| t.id.clone()).collect();
        qa == vec!["t1", "t4", "t2", "t3"] && qb == qa
    })
    .await;

    assert!(core_b.move_queue_item(2, 1));
    wait_until(Duration::from_secs(3), "CoreA moved queue item & replicated", || {
        let qa: Vec<String> = core_a.state.read().queue.iter().map(|t| t.id.clone()).collect();
        let qb: Vec<String> = core_b.state.read().queue.iter().map(|t| t.id.clone()).collect();
        qa == vec!["t1", "t2", "t4", "t3"] && qb == qa
    })
    .await;

    core_b.set_repeat(RepeatMode::Playlist);
    wait_until(Duration::from_secs(3), "CoreA repeat=Playlist", || {
        core_a.state.read().repeat == RepeatMode::Playlist
    })
    .await;

    core_b.set_shuffle(true);
    wait_until(Duration::from_secs(3), "CoreA shuffle=true", || {
        core_a.state.read().shuffle
    })
    .await;
    core_b.set_shuffle(false);
    wait_until(Duration::from_secs(3), "CoreA shuffle=false", || {
        !core_a.state.read().shuffle
    })
    .await;

    // Play Uncensor + MyWave context on Core A, then 2PC Transfer Core A -> Core B
    {
        let mut st = core_a.state.write();
        st.wave_active = true;
        st.wave_generative_active = false;
        st.wave_title = "Моя волна · Тест".to_string();
        st.wave_seeds = vec!["mood:energetic".to_string()];
        st.wave_session_id = Some("wave-session-e2e-77".to_string());
    }
    core_a.play_queue(vec![t_unc.clone()], 0, true).await;
    wait_until(Duration::from_secs(4), "CoreA playing tr_uncensor with LOCAL badge", || {
        let st = core_a.state.read();
        st.is_playing
            && st.current_track.as_ref().map(|t| t.id.as_str()) == Some("tr_uncensor")
            && st.quality_badge == "LOCAL"
    })
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    core_a.seek_secs(2.8).await;
    wait_until(Duration::from_secs(3), "CoreA seeked to >= 2.0s on tr_uncensor", || {
        core_a.live_position_secs() >= 2.0
    })
    .await;
    let pos_before_transfer = core_a.live_position_secs();
    assert!(pos_before_transfer >= 2.0);

    // Trigger 2PC transfer Core A -> Core B
    core_b.connect_listen_here();
    wait_until_diag(
        Duration::from_secs(6),
        "2PC transfer Core A -> Core B",
        || {
            let st_b = core_b.state.read();
            core_a.playback_target()
                == (PlaybackTarget::Remote {
                    device_id: id_b.clone(),
                    device_name: "CoreB".to_string(),
                })
                && core_b.playback_target().is_local()
                && st_b.is_playing
                && st_b.current_track.as_ref().map(|t| t.id.as_str()) == Some("tr_uncensor")
                && st_b.quality_badge == "OFFLINE WAV"
        },
        || {
            let st_a = core_a.state.read();
            let st_b = core_b.state.read();
            format!(
                "A(playing={}, target={:?}, badge={:?}) B(playing={}, target={:?}, track={:?}, badge={:?}, err={:?}, wave={}, pos={})",
                st_a.is_playing,
                core_a.playback_target(),
                st_a.quality_badge,
                st_b.is_playing,
                core_b.playback_target(),
                st_b.current_track.as_ref().map(|t| &t.id),
                st_b.quality_badge,
                st_b.last_error,
                st_b.wave_active,
                st_b.position_secs,
            )
        },
    )
    .await;

    {
        let sb = core_b.state.read();
        // Local quality & volume MUST be preserved on B!
        assert_eq!(sb.settings.quality, AudioQuality::Standard);
        assert!((sb.volume - 0.25).abs() < 0.01);
        // Uncensor fallback on B resolved canonical track_id via B's offline cache!
        assert_eq!(sb.quality_badge, "OFFLINE WAV");
        // MyWave session & seeds preserved across transfer!
        assert!(sb.wave_active);
        assert_eq!(sb.wave_session_id.as_deref(), Some("wave-session-e2e-77"));
        assert_eq!(sb.wave_seeds, vec!["mood:energetic".to_string()]);
        assert_eq!(sb.wave_title, "Моя волна · Тест");
        assert!((sb.position_secs - pos_before_transfer).abs() < 1.5);
    }

    // RevokeDevice from Core A against Core C -> Core C kicked and GroupKey rotated
    core_a.connect_revoke_device(id_c.clone());
    wait_until(Duration::from_secs(5), "CoreC kicked & revoked", || {
        let sc = core_c.connect_snapshot();
        let sa = core_a.connect_snapshot();
        let sb = core_b.connect_snapshot();
        !sc.connected
            && !sc.enabled
            && sa.devices.iter().all(|d| d.device_id != id_c)
            && sa.trusted_devices.iter().all(|d| d.device_id != id_c)
            && sb.trusted_devices.iter().all(|d| d.device_id != id_c)
    })
    .await;

    // Core A & Core B still communicate under rotated GroupKey(epoch 2)
    core_a.pause();
    wait_until(Duration::from_secs(3), "CoreB paused by CoreA after key rotation", || {
        !core_b.state.read().is_playing
    })
    .await;

    relay.shutdown().await;
}

#[tokio::test]
async fn e2e_2000_track_manifest_chunked_delta_replication_and_clock_slew_snap() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-2000");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let wav = tmp.path.join("song_2000.wav");
    write_test_wav(&wav, 12, 300.0);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let room = RoomIdentity::generate().unwrap();
    let (core_a, _rx_a) = spawn_isolated_core(
        "A2000",
        &dir_a,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;
    let (core_b, _rx_b) = spawn_isolated_core(
        "B2000",
        &dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "A2000 and B2000 connected", || {
        core_a.connect_snapshot().connected
            && core_b.connect_snapshot().connected
            && core_a.connect_snapshot().devices.len() == 2
    })
    .await;

    // Populate 2,000 tracks on Core A (with local WAV override on active track 150)
    core_a.state.write().settings.modules.local_audio_overrides.insert(
        "trk_0150".to_string(),
        wav.to_string_lossy().to_string(),
    );
    let tracks_2000: Vec<Track> = (0..2000usize)
        .map(|i| make_track(&format!("trk_{i:04}"), &format!("Song {i}"), 180_000))
        .collect();
    core_a.play_queue(tracks_2000, 150, false).await;

    wait_until(Duration::from_secs(8), "CoreB replicated 2,000-track QueueManifest + Window", || {
        let sb = core_b.state.read();
        core_b.playback_target().is_remote()
            && sb.queue.len() == 2000
            && sb.queue_item_ids.len() == 2000
            && sb.queue_index == 150
            && !sb.queue[150].is_placeholder()
            && sb.queue[150].title == "Song 150"
            && sb.queue[0].is_placeholder()
    })
    .await;

    // Verify QueueDelta replication (InsertAfter via enqueue_next, MoveAfter via move_queue_item)
    let extra = make_track("trk_extra", "Inserted Delta Track", 120_000);
    core_a.enqueue_next(extra).await;
    wait_until_diag(
        Duration::from_secs(4),
        "InsertAfter delta",
        || {
            let sb = core_b.state.read();
            sb.queue.len() == 2001
                && sb.queue.get(151).map(|t| t.id.as_str()) == Some("trk_extra")
        },
        || {
            let sa = core_a.state.read();
            let sb = core_b.state.read();
            format!(
                "A(len={}, rev={}, idx={}, target={:?}, snap={:?}) B(len={}, rev={}, idx={}, target={:?}, snap={:?})",
                sa.queue.len(),
                sa.queue_revision,
                sa.queue_index,
                core_a.playback_target(),
                core_a.connect_snapshot(),
                sb.queue.len(),
                sb.queue_revision,
                sb.queue_index,
                core_b.playback_target(),
                core_b.connect_snapshot()
            )
        },
    )
    .await;

    assert!(core_a.move_queue_item(152, 151));
    wait_until(Duration::from_secs(4), "CoreB replicated MoveAfter delta", || {
        let sb = core_b.state.read();
        sb.queue.get(151).map(|t| t.id.as_str()) == Some("trk_0151")
            && sb.queue.get(152).map(|t| t.id.as_str()) == Some("trk_extra")
    })
    .await;

    // Verify QueueDelta base_rev mismatch recovery & PlaybackClock slew/snap
    let clock = PlaybackClock::new(50_000, 1_700_000_000_000, 1.5, ClockState::Playing);
    assert_eq!(clock.project_pos_ms(1_700_000_002_000), 53_000);
    assert_eq!(
        clock.sync_action(52_980, 1_700_000_002_000),
        ClockSyncAction::Noop
    );
    assert!(matches!(
        clock.sync_action(52_880, 1_700_000_002_000),
        ClockSyncAction::Slew { rate_factor } if rate_factor > 1.0 && rate_factor <= 1.05
    ));
    assert_eq!(
        clock.sync_action(52_000, 1_700_000_002_000),
        ClockSyncAction::Snap {
            target_pos_ms: 53_000
        }
    );

    // Also verify real RequestQueueManifest resync on both queue_rev jump and QueueDelta base_rev mismatch:
    // 1) Core B briefly goes to background sleep while Core A advances queue_revision with 2 new tracks.
    core_b.on_mobile_background();
    wait_until(Duration::from_secs(3), "CoreB sleeping before queue gap", || {
        !core_b.connect_snapshot().connected
    })
    .await;
    core_a
        .enqueue_next(make_track("trk_gap_1", "Gap Track 1", 90_000))
        .await;
    core_a
        .enqueue_next(make_track("trk_gap_2", "Gap Track 2", 90_000))
        .await;
    let rev_after_gaps = core_a.state.read().queue_revision;
    assert_eq!(core_a.state.read().queue.len(), 2003);

    core_b.on_mobile_foreground();
    wait_until(Duration::from_secs(6), "CoreB resynced missed queue items via RequestQueueManifest", || {
        let sb = core_b.state.read();
        sb.queue.len() == 2003
            && sb.queue_revision == rev_after_gaps
            && sb.queue.iter().any(|t| t.id == "trk_gap_1")
            && sb.queue.iter().any(|t| t.id == "trk_gap_2")
    })
    .await;

    // 2) Simulate a missed QueueDelta (Core A bumps queue_revision out-of-band before enqueue_next):
    // Core B detects base_rev mismatch on the incoming QueueDelta and sends RequestQueueManifest.
    {
        let mut sa = core_a.state.write();
        sa.queue_revision = sa.queue_revision.saturating_add(3);
    }
    core_a
        .enqueue_next(make_track("trk_mismatch_recover", "Recovered After Mismatch", 90_000))
        .await;
    let expected_rev = core_a.state.read().queue_revision;
    wait_until_diag(
        Duration::from_secs(6),
        "QueueDelta mismatch recovery",
        || {
            let sb = core_b.state.read();
            sb.queue.len() == 2004
                && sb.queue_revision == expected_rev
                && sb.queue.iter().any(|t| t.id == "trk_mismatch_recover")
        },
        || {
            let sb = core_b.state.read();
            format!(
                "expected_rev={expected_rev}, A(len={}, rev={}, target={:?}) B(len={}, rev={}, target={:?})",
                core_a.state.read().queue.len(),
                core_a.state.read().queue_revision,
                core_a.playback_target(),
                sb.queue.len(),
                sb.queue_revision,
                core_b.playback_target(),
            )
        },
    )
    .await;

    relay.shutdown().await;
}

#[tokio::test]
async fn e2e_byzantine_pause_and_yield_from_evil_relay_is_rejected_without_pausing() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-evil");
    let dir_a = tmp.path.join("a");
    let wav = tmp.path.join("evil_test.wav");
    write_test_wav(&wav, 12, 440.0);

    let room = RoomIdentity::generate().unwrap();
    let other_room = RoomIdentity::generate().unwrap();
    let evil_relay_dev = DeviceIdentity::generate().unwrap();
    let evil_relay_pk = evil_relay_dev.device_pk;
    let room_id = room.room_id();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_url = format!("ws://{addr}/v1/ws");
    let http_url = format!("http://{addr}");

    let (injected_tx, mut injected_rx) = mpsc::channel::<WireMessage>(8);
    let evil_sk = evil_relay_dev.signing_key().unwrap();
    let ws_url_c = ws_url.clone();

    let server_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let evil_sk_c = evil_sk.clone();
            let ws_url_inner = ws_url_c.clone();
            if let Ok(req_stream) = accept_one_http_or_ws(
                stream,
                room_id,
                evil_relay_pk,
                &evil_sk_c,
                &ws_url_inner,
            )
            .await
                && let Some(mut ws) = req_stream
            {
                while let Some(msg) = injected_rx.recv().await {
                    let txt = serde_json::to_string(&msg).expect("serialize evil msg");
                    let _ = ws.send(Message::Text(txt.into())).await;
                }
                break;
            }
        }
    });

    let (core_a, _rx_a) = spawn_isolated_core(
        "VictimA",
        &dir_a,
        &http_url,
        Some(evil_relay_pk),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "VictimA connected to evil relay", || {
        core_a.connect_snapshot().connected
    })
    .await;

    core_a
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_evil".to_string(), wav.to_string_lossy().to_string());
    core_a
        .play_queue(vec![make_track("t_evil", "Unstoppable", 12_000)], 0, false)
        .await;
    wait_until(Duration::from_secs(4), "VictimA playing locally", || {
        core_a.state.read().is_playing && core_a.playback_target().is_local()
    })
    .await;

    let victim_pk = core_a
        .connect_engine()
        .self_device_id()
        .parse::<PubKey32>()
        .unwrap();

    let epoch_before_attacks = core_a.connect_engine().playback_epoch();

    // Attack 1: Evil relay fabricates PauseAndYield with a forged TransferProof signature
    let outsider = DeviceIdentity::generate().unwrap();
    let forged_cert = other_room.sign_device_cert(outsider.device_pk, 100).unwrap();
    let forged_proof = outsider
        .sign_transfer_proof(
            other_room.room_id(),
            forged_cert,
            outsider.device_pk,
            [0xAAu8; 16],
            5,
            false,
        )
        .unwrap();
    injected_tx
        .send(WireMessage::PauseAndYield {
            from_device_pk: victim_pk,
            new_active_device_pk: outsider.device_pk,
            new_playback_epoch: 5,
            proof: forged_proof,
        })
        .await
        .unwrap();

    // Attack 2: Valid room member cert and valid signature, but stale epoch (0)
    let attacker_b = DeviceIdentity::generate().unwrap();
    let cert_b = room.sign_device_cert(attacker_b.device_pk, 100).unwrap();
    let stale_epoch_proof = attacker_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            attacker_b.device_pk,
            [0xBBu8; 16],
            0,
            false,
        )
        .unwrap();
    injected_tx
        .send(WireMessage::PauseAndYield {
            from_device_pk: victim_pk,
            new_active_device_pk: attacker_b.device_pk,
            new_playback_epoch: 0,
            proof: stale_epoch_proof,
        })
        .await
        .unwrap();

    // Attack 3: Valid room member cert and valid signature for attacker_b,
    // but mutated target device on the wire (target mismatch)
    let mutated_target = DeviceIdentity::generate().unwrap();
    let target_mismatch_proof = attacker_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            attacker_b.device_pk,
            [0xCCu8; 16],
            epoch_before_attacks.saturating_add(1),
            false,
        )
        .unwrap();
    injected_tx
        .send(WireMessage::PauseAndYield {
            from_device_pk: victim_pk,
            new_active_device_pk: mutated_target.device_pk,
            new_playback_epoch: epoch_before_attacks.saturating_add(1),
            proof: target_mismatch_proof,
        })
        .await
        .unwrap();

    // Attack 4: Valid room member cert, matching epoch & target, but tampered proof signature
    let mut tampered_proof = attacker_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b,
            attacker_b.device_pk,
            [0xDDu8; 16],
            epoch_before_attacks.saturating_add(1),
            false,
        )
        .unwrap();
    tampered_proof.signer_sig.0[0] ^= 0xff;
    injected_tx
        .send(WireMessage::PauseAndYield {
            from_device_pk: victim_pk,
            new_active_device_pk: attacker_b.device_pk,
            new_playback_epoch: epoch_before_attacks.saturating_add(1),
            proof: tampered_proof,
        })
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(
        core_a.state.read().is_playing,
        "Byzantine PauseAndYield must NEVER pause local playback"
    );
    assert!(core_a.playback_target().is_local());
    assert_eq!(core_a.connect_engine().playback_epoch(), epoch_before_attacks);

    drop(injected_tx);
    server_task.abort();
}

async fn accept_one_http_or_ws(
    mut stream: TcpStream,
    room_id: noctune_connect_proto::RoomId,
    relay_pk: PubKey32,
    relay_sk: &k256::schnorr::SigningKey,
    ws_url: &str,
) -> anyhow::Result<Option<WebSocketStream<TcpStream>>> {
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        return Ok(None);
    }
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    if first_line.starts_with("GET /v1/resolve") {
        let assignment = sign_room_assignment_with_key(
            relay_sk,
            room_id,
            ws_url.to_string(),
            relay_pk,
            1,
            chrono::Utc::now().timestamp_millis() + 60_000,
        )?;
        let body = serde_json::to_string(&assignment)?;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(resp.as_bytes()).await?;
        stream.shutdown().await?;
        return Ok(None);
    }
    if first_line.starts_with("GET /v1/ws") {
        let sec_key = req_str
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                    Some(v.trim().to_string())
                } else {
                    None
                }
            })
            .ok_or_else(|| anyhow::anyhow!("missing sec-websocket-key"))?;
        let accept = derive_accept_key(sec_key.as_bytes());
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(resp.as_bytes()).await?;
        let mut ws = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
        let challenge = WireMessage::AuthChallenge {
            nonce: [7u8; 32],
            server_generation: Uuid::new_v4(),
            server_time_ms: chrono::Utc::now().timestamp_millis(),
            relay_pk,
        };
        ws.send(Message::Text(serde_json::to_string(&challenge)?.into()))
            .await?;
        let auth_frame = ws
            .next()
            .await
            .ok_or_else(|| anyhow::anyhow!("eof before AuthResponse"))??;
        let WireMessage::AuthResponse { device_pk, .. } =
            serde_json::from_str::<WireMessage>(&auth_frame.into_text()?)?
        else {
            anyhow::bail!("expected AuthResponse");
        };
        let auth_ok = WireMessage::AuthOk {
            server_generation: Uuid::new_v4(),
            session_version: noctune_connect_proto::SessionVersion {
                relay_epoch: 1,
                playback_epoch: 1,
                state_revision: 1,
            },
            active_device_pk: Some(device_pk),
            devices: Vec::new(),
            latest_state: None,
            manifest_blob: None,
            wrapped_key: None,
            server_time_ms: chrono::Utc::now().timestamp_millis(),
        };
        ws.send(Message::Text(serde_json::to_string(&auth_ok)?.into()))
            .await?;
        return Ok(Some(ws));
    }
    Ok(None)
}

#[tokio::test]
async fn e2e_ap_soft_lease_self_fence_and_device_sleep_lifecycle() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-ap");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let wav = tmp.path.join("ap_track.wav");
    write_test_wav(&wav, 15, 350.0);

    // Bind a TCP proxy port in front of relay so we can sever Core A's WS without dropping Core B!
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = proxy_listener.local_addr().unwrap();
    let mut cfg = relay_cfg();
    cfg.public_url = format!("ws://{proxy_addr}/v1/ws");
    let relay = spawn_relay(cfg).await.unwrap();
    let relay_addr = relay.addr();

    let allow_accept = Arc::new(AtomicBool::new(true));
    let drop_a_only = Arc::new(AtomicBool::new(true));
    let drop_notify = Arc::new(Notify::new());
    let allow_c = Arc::clone(&allow_accept);
    let drop_a_c = Arc::clone(&drop_a_only);
    let drop_c = Arc::clone(&drop_notify);

    let proxy_task = tokio::spawn(async move {
        loop {
            let Ok((mut client_stream, _)) = proxy_listener.accept().await else {
                break;
            };
            if !allow_c.load(Ordering::Acquire) {
                let _ = client_stream.shutdown().await;
                continue;
            }
            let watch_drop = drop_a_c.load(Ordering::Acquire);
            let drop_inner = Arc::clone(&drop_c);
            tokio::spawn(async move {
                let Ok(mut upstream) = TcpStream::connect(relay_addr).await else {
                    return;
                };
                if watch_drop {
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream) => {}
                        _ = drop_inner.notified() => {
                            let _ = client_stream.shutdown().await;
                            let _ = upstream.shutdown().await;
                        }
                    }
                } else {
                    let _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream).await;
                }
            });
        }
    });

    let room = RoomIdentity::generate().unwrap();
    let proxy_http_url = format!("http://{proxy_addr}");
    let (core_a, _rx_a) = spawn_isolated_core(
        "AP_A",
        &dir_a,
        &proxy_http_url,
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;
    wait_until(Duration::from_secs(5), "AP_A connected", || {
        core_a.connect_snapshot().connected
    })
    .await;

    // Subsequent proxy connections belong to AP_B (or AP_A reconnects) and must not be severed by drop_notify.
    drop_a_only.store(false, Ordering::Release);

    let (core_b, _rx_b) = spawn_isolated_core(
        "AP_B",
        &dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "AP_A and AP_B connected", || {
        core_a.connect_snapshot().connected
            && core_b.connect_snapshot().connected
            && core_a.connect_snapshot().devices.len() == 2
    })
    .await;

    // Core A plays WAV locally (epoch 1)
    core_a
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_ap".to_string(), wav.to_string_lossy().to_string());
    core_b
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_ap".to_string(), wav.to_string_lossy().to_string());
    core_a
        .play_queue(vec![make_track("t_ap", "AP Song", 15_000)], 0, false)
        .await;

    wait_until(Duration::from_secs(4), "AP_A active & playing", || {
        core_a.state.read().is_playing
            && core_a.connect_engine().playback_epoch() >= 1
            && core_b.playback_target().is_remote()
    })
    .await;

    // Partition Core A from relay while refusing reconnect briefly
    allow_accept.store(false, Ordering::Release);
    drop_notify.notify_waiters();
    tokio::time::sleep(Duration::from_millis(250)).await;

    // AP Soft Lease: Core A MUST NOT pause when relay connection drops!
    assert!(
        core_a.state.read().is_playing,
        "AP Soft Lease must keep CoreA playing while disconnected from relay"
    );
    assert!(core_a.playback_target().is_local());
    assert!(!core_a.connect_snapshot().connected);

    // Meanwhile Core B takes ownership on relay (epoch advances), then pauses so B remains active owner
    core_b.connect_listen_here();
    wait_until(Duration::from_secs(4), "AP_B took ownership while AP_A offline", || {
        core_b.state.read().is_playing && core_b.playback_target().is_local()
    })
    .await;
    core_b.pause();
    wait_until(Duration::from_secs(3), "AP_B paused as active owner", || {
        !core_b.state.read().is_playing && core_b.playback_target().is_local()
    })
    .await;

    // Heal partition -> Core A reconnects and MUST self-fence (pause local & switch to Remote B)
    allow_accept.store(true, Ordering::Release);
    let id_b = core_b.connect_engine().self_device_id().to_string();
    wait_until_diag(
        Duration::from_secs(8),
        "AP_A self-fence",
        || {
            let sa = core_a.connect_snapshot();
            let st_a = core_a.state.read();
            sa.connected
                && !st_a.is_playing
                && core_a.playback_target()
                    == (PlaybackTarget::Remote {
                        device_id: id_b.clone(),
                        device_name: "AP_B".to_string(),
                    })
        },
        || {
            let sa = core_a.connect_snapshot();
            let st_a = core_a.state.read();
            format!(
                "A(playing={}, target={:?}, snap={:?}) B(snap={:?})",
                st_a.is_playing,
                core_a.playback_target(),
                sa,
                core_b.connect_snapshot()
            )
        },
    )
    .await;

    // Resume B briefly, then test DeviceSleep background / foreground lifecycle on Core A
    core_b.play();
    wait_until(Duration::from_secs(3), "AP_A sees AP_B playing remotely", || {
        core_a.state.read().is_playing
    })
    .await;
    core_a.on_mobile_background();
    wait_until(Duration::from_secs(3), "AP_A sleeps & closes WS on background pause", || {
        let sa = core_a.connect_snapshot();
        !sa.connected && sa.status_text.contains("Спящий режим")
    })
    .await;

    // While A is sleeping in background, B advances playback state
    core_b.seek_secs(6.0).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Core A returns to foreground -> immediately reconnects & receives latest_state
    core_a.on_mobile_foreground();
    wait_until(Duration::from_secs(5), "AP_A wakes on foreground and picks up latest_state", || {
        core_a.connect_snapshot().connected && core_a.state.read().position_secs >= 5.0
    })
    .await;

    proxy_task.abort();
    relay.shutdown().await;
}

#[tokio::test]
async fn e2e_relay_restart_recovery_elects_winner_and_self_fences_loser_without_reloading_winner() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-restart");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let wav_a = tmp.path.join("restart_a.wav");
    let wav_b = tmp.path.join("restart_b.wav");
    write_test_wav(&wav_a, 20, 260.0);
    write_test_wav(&wav_b, 20, 390.0);

    let relay_key = DeviceIdentity::generate().unwrap();
    let relay_pk = relay_key.device_pk;
    let relay_sk_hex = relay_key.secret_hex().to_string();

    let mut cfg1 = relay_cfg();
    cfg1.relay_signing_key_hex = Some(relay_sk_hex.clone());
    let relay1 = spawn_relay(cfg1).await.unwrap();
    let bound_addr = relay1.addr();
    let http_url = relay1.http_url().to_string();
    let gen1 = relay1.server_generation();

    let room = RoomIdentity::generate().unwrap();
    let (core_a, _rx_a) = spawn_isolated_core(
        "RecA",
        &dir_a,
        &http_url,
        Some(relay_pk),
        true,
        Some(*room.room_secret()),
    )
    .await;
    let (core_b, _rx_b) = spawn_isolated_core(
        "RecB",
        &dir_b,
        &http_url,
        Some(relay_pk),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "RecA and RecB connected to gen1", || {
        core_a.connect_snapshot().connected
            && core_b.connect_snapshot().connected
            && core_a.connect_snapshot().devices.len() == 2
    })
    .await;

    core_a
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_rec".to_string(), wav_a.to_string_lossy().to_string());
    core_b
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_rec".to_string(), wav_b.to_string_lossy().to_string());

    // CoreA starts playing first (older user action), then CoreB takes ownership & seeks to 4.0s (newer action + playing).
    core_a
        .play_queue(vec![make_track("t_rec", "Recovery Song", 20_000)], 0, false)
        .await;
    wait_until(Duration::from_secs(4), "RecA active at epoch 1", || {
        core_a.state.read().is_playing
            && core_a.connect_engine().playback_epoch() >= 1
            && core_b.playback_target().is_remote()
    })
    .await;

    core_b.connect_listen_here();
    let id_b = core_b.connect_engine().self_device_id().to_string();
    wait_until(Duration::from_secs(5), "RecB took ownership at epoch 2", || {
        let sb = core_b.state.read();
        core_b.playback_target().is_local()
            && sb.is_playing
            && !sb.is_buffering
            && core_b.connect_engine().playback_epoch() >= 2
            && core_a.playback_target()
                == (PlaybackTarget::Remote {
                    device_id: id_b.clone(),
                    device_name: "RecB".to_string(),
                })
    })
    .await;

    wait_until(
        Duration::from_secs(5),
        "RecB audio clock advancing before seek",
        || {
            let st = core_b.state.read();
            st.is_playing && !st.is_buffering && core_b.live_position_secs() > 0.02
        },
    )
    .await;

    core_b.seek_secs(4.0).await;
    wait_until(Duration::from_secs(3), "RecB seeked past 4.05s", || {
        core_b.live_position_secs() > 4.05
    })
    .await;
    let pos_before_restart = core_b.live_position_secs();
    let epoch_before_restart = core_b.connect_engine().playback_epoch();

    // Restart relay on the SAME socket address with the same relay key -> new server_generation!
    relay1.shutdown().await;
    tokio::time::sleep(Duration::from_millis(80)).await;

    let mut cfg2 = relay_cfg();
    cfg2.listen_addr = bound_addr.to_string();
    cfg2.public_url = format!("ws://{bound_addr}/v1/ws");
    cfg2.relay_signing_key_hex = Some(relay_sk_hex);
    let relay2 = spawn_relay(cfg2).await.unwrap();
    assert_ne!(gen1, relay2.server_generation());

    // Both reconnect -> 1.5s RecoveryWindow elects RecB; RecA self-fences and does NOT steal ownership;
    // RecB keeps playing smoothly without reloading its track from 0.0!
    wait_until(Duration::from_secs(12), "RecB won recovery & RecA stayed Remote after relay restart", || {
        let sa = core_a.connect_snapshot();
        let sb = core_b.connect_snapshot();
        sa.connected
            && sb.connected
            && core_b.connect_engine().playback_epoch() > epoch_before_restart
            && sb.active_device_id.as_deref() == Some(id_b.as_str())
            && sa.active_device_id.as_deref() == Some(id_b.as_str())
            && core_b.playback_target().is_local()
            && core_a.playback_target()
                == (PlaybackTarget::Remote {
                    device_id: id_b.clone(),
                    device_name: "RecB".to_string(),
                })
    })
    .await;

    assert!(core_b.state.read().is_playing);
    assert!(
        core_b.live_position_secs() >= pos_before_restart - 0.5,
        "RecB must NOT reload track from 0.0 on RecoveryWon (before={pos_before_restart}, after={})",
        core_b.live_position_secs()
    );

    relay2.shutdown().await;
}

#[tokio::test]
async fn e2e_qr_join_after_revoke_receives_rotated_group_key_and_decrypts_new_epoch() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-qr-post-revoke");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let dir_c = tmp.path.join("c");
    let dir_d = tmp.path.join("d");
    let wav = tmp.path.join("post_revoke.wav");
    write_test_wav(&wav, 10, 440.0);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let (core_a, _core_b, core_c) = pair_and_connect_three_cores(&relay, &dir_a, &dir_b, &dir_c).await;
    let id_a = core_a.connect_engine().self_device_id().to_string();
    let id_c = core_c.connect_engine().self_device_id().to_string();

    // Revoke CoreC -> rotates GroupKey to epoch 2 and kicks CoreC
    core_a.connect_revoke_device(id_c.clone());
    wait_until(Duration::from_secs(5), "CoreC revoked before QR join", || {
        let sa = core_a.connect_snapshot();
        !core_c.connect_snapshot().connected
            && sa.devices.iter().all(|d| d.device_id != id_c)
            && sa.trusted_devices.iter().all(|d| d.device_id != id_c)
    })
    .await;

    // Now CoreD joins via QR URI AFTER revocation
    core_a.connect_refresh_qr();
    wait_until(Duration::from_secs(3), "CoreA refreshed QR URI", || {
        core_a.connect_snapshot().pairing_qr_uri.is_some()
    })
    .await;
    let qr_uri = core_a
        .connect_snapshot()
        .pairing_qr_uri
        .expect("QR URI");

    let (core_d, _rx_d) = spawn_isolated_core(
        "CoreD",
        &dir_d,
        relay.http_url(),
        Some(relay.relay_pk()),
        false,
        None,
    )
    .await;
    let id_d = core_d.connect_engine().self_device_id().to_string();
    core_d.connect_pair_qr_uri(qr_uri);

    // Wait until CoreD is connected AND registered in trusted_devices (so CoreA sent SyncManifest with wrapped GroupKey(2))
    wait_until(Duration::from_secs(8), "CoreD joined & registered after revoke", || {
        let sa = core_a.connect_snapshot();
        let sd = core_d.connect_snapshot();
        sd.connected
            && sa.devices.iter().any(|d| d.device_id == id_d)
            && sa.trusted_devices.iter().any(|d| d.device_id == id_d)
            && sd.trusted_devices.iter().any(|d| d.device_id == id_d)
    })
    .await;
    // Allow CoreD's SyncManifest handler to finish unwrapping GroupKey(2)
    tokio::time::sleep(Duration::from_millis(150)).await;

    // CoreA plays "PostRevokeTrack" encrypted under rotated GroupKey(2) -> CoreD must decrypt it!
    core_a
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("post_revoke_track".to_string(), wav.to_string_lossy().to_string());
    core_a
        .play_queue(
            vec![make_track("post_revoke_track", "PostRevokeTrack", 10_000)],
            0,
            false,
        )
        .await;

    wait_until(Duration::from_secs(6), "CoreD decrypted PostRevokeTrack under rotated GroupKey(2)", || {
        let sd = core_d.state.read();
        core_d.playback_target()
            == (PlaybackTarget::Remote {
                device_id: id_a.clone(),
                device_name: "CoreA".to_string(),
            })
            && sd.is_playing
            && sd.current_track.as_ref().map(|t| t.title.as_str()) == Some("PostRevokeTrack")
    })
    .await;

    relay.shutdown().await;
}

#[tokio::test]
async fn e2e_remote_play_track_list_over_100_tracks_preserves_all_items() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-remote-120");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let wav = tmp.path.join("remote_120.wav");
    write_test_wav(&wav, 12, 330.0);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let room = RoomIdentity::generate().unwrap();
    let (core_a, _rx_a) = spawn_isolated_core(
        "Host120",
        &dir_a,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;
    let (core_b, _rx_b) = spawn_isolated_core(
        "Remote120",
        &dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "Host120 & Remote120 connected", || {
        core_a.connect_snapshot().connected
            && core_b.connect_snapshot().connected
            && core_a.connect_snapshot().devices.len() == 2
    })
    .await;

    {
        let mut st = core_a.state.write();
        st.settings
            .modules
            .local_audio_overrides
            .insert("init_trk".to_string(), wav.to_string_lossy().to_string());
        st.settings
            .modules
            .local_audio_overrides
            .insert("trk_r_065".to_string(), wav.to_string_lossy().to_string());
    }

    core_a
        .play_queue(vec![make_track("init_trk", "Init", 12_000)], 0, false)
        .await;
    wait_until(Duration::from_secs(4), "Remote120 entered PlaybackTarget::Remote", || {
        core_a.state.read().is_playing && core_b.playback_target().is_remote()
    })
    .await;

    // Remote device B sends a 120-track PlayTrackList starting at index 65
    let tracks_120: Vec<Track> = (0..120usize)
        .map(|i| make_track(&format!("trk_r_{i:03}"), &format!("Remote Song {i}"), 12_000))
        .collect();
    core_b.play_queue(tracks_120, 65, false).await;

    wait_until(Duration::from_secs(8), "Host120 received all 120 tracks and Remote120 replicated", || {
        let sa = core_a.state.read();
        let sb = core_b.state.read();
        core_a.connect_snapshot().connected
            && core_b.connect_snapshot().connected
            && sa.queue.len() == 120
            && sa.queue_index == 65
            && sa.is_playing
            && sa.current_track.as_ref().map(|t| t.id.as_str()) == Some("trk_r_065")
            && sb.queue.len() == 120
            && sb.queue_index == 65
    })
    .await;

    relay.shutdown().await;
}

#[tokio::test]
async fn e2e_clocksync_and_offline_a_mywave_transfer_projects_clock_without_clobbering_state() {
    let tmp = TempDirGuard::new("noctune-connect-e2e-offline-wave");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let wav = tmp.path.join("mywave_offline.wav");
    write_test_wav(&wav, 20, 290.0);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let room = RoomIdentity::generate().unwrap();
    let (core_a, _rx_a) = spawn_isolated_core(
        "WaveA",
        &dir_a,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;
    let (core_b, _rx_b) = spawn_isolated_core(
        "WaveB",
        &dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;

    wait_until(Duration::from_secs(5), "WaveA & WaveB connected", || {
        core_a.connect_snapshot().connected
            && core_b.connect_snapshot().connected
            && core_a.connect_snapshot().devices.len() == 2
    })
    .await;

    core_a
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_wave".to_string(), wav.to_string_lossy().to_string());
    core_b
        .state
        .write()
        .settings
        .modules
        .local_audio_overrides
        .insert("t_wave".to_string(), wav.to_string_lossy().to_string());

    {
        let mut sa = core_a.state.write();
        sa.wave_active = true;
        sa.wave_generative_active = false;
        sa.wave_title = "Моя волна · Офлайн".to_string();
        sa.wave_seeds = vec!["mood:calm".to_string(), "genre:indie".to_string()];
        sa.wave_session_id = Some("wave-offline-99".to_string());
        sa.wave_mood_level = 3;
        sa.wave_energy_level = 2;
        sa.wave_allow_explicit = false;
        sa.wave_child_safe = true;
        sa.wave_incognito = true;
        sa.wave_ai_reduced = true;
    }
    core_a
        .play_queue(vec![make_track("t_wave", "Wave Offline Track", 20_000)], 0, true)
        .await;
    wait_until(Duration::from_secs(4), "WaveA active & WaveB Remote", || {
        core_a.state.read().is_playing && core_b.playback_target().is_remote()
    })
    .await;

    core_a.seek_secs(4.5).await;
    wait_until(Duration::from_secs(3), "WaveA seeked >= 4.0s", || {
        core_a.live_position_secs() >= 4.0
    })
    .await;

    // Publish ClockSync separately — must NOT clobber StateSnapshot cached on relay!
    let srv_now = core_a.connect_engine().now_server_ms();
    core_a
        .connect_engine()
        .publish_clock_sync(PlaybackClock::new(5_000, srv_now, 1.0, ClockState::Playing));
    wait_until(Duration::from_secs(3), "WaveB received ClockSync", || {
        core_b
            .connect_engine()
            .remote_clock()
            .is_some_and(|c| c.anchor_pos_ms >= 5_000)
    })
    .await;

    // Take WaveA offline before WaveB pulls transfer -> relay commits immediately with start_pos_ms: None
    let mut off_cfg = core_a.connect_config();
    off_cfg.enabled = false;
    core_a.connect_set_config(off_cfg);
    wait_until(Duration::from_secs(4), "WaveB saw WaveA go offline", || {
        let snap = core_b.connect_snapshot();
        snap.devices.iter().filter(|d| d.online).count() == 1
            && snap
                .devices
                .iter()
                .find(|d| d.device_name == "WaveA")
                .is_some_and(|d| !d.online)
    })
    .await;

    let started = Instant::now();
    core_b.connect_listen_here();
    wait_until(Duration::from_secs(3), "WaveB committed offline-A transfer", || {
        core_b.playback_target().is_local()
            && core_b.state.read().is_playing
            && core_b.state.read().current_track.as_ref().map(|t| t.id.as_str()) == Some("t_wave")
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_millis(1_800),
        "offline-A transfer must skip 2s freeze wait, took {:?}",
        started.elapsed()
    );

    {
        let sb = core_b.state.read();
        assert!(
            sb.position_secs >= 4.0,
            "TransferCommit(None) must project position from PlaybackClock, got {}",
            sb.position_secs
        );
        assert!(sb.wave_active);
        assert_eq!(sb.wave_session_id.as_deref(), Some("wave-offline-99"));
        assert_eq!(
            sb.wave_seeds,
            vec!["mood:calm".to_string(), "genre:indie".to_string()]
        );
        assert_eq!(sb.wave_title, "Моя волна · Офлайн");
        assert_eq!(sb.wave_mood_level, 3);
        assert_eq!(sb.wave_energy_level, 2);
        assert!(!sb.wave_allow_explicit);
        assert!(sb.wave_child_safe);
        assert!(sb.wave_incognito);
        assert!(sb.wave_ai_reduced);
    }

    relay.shutdown().await;
}

#[tokio::test]
async fn connect_v2_device_presence_gateway_reannounce_prune_and_no_lease_pollution() {
    let tmp = TempDirGuard::new("noctune-connect-v2-gw");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let dir_c = tmp.path.join("c");
    let wav_b = tmp.path.join("b_local.wav");
    write_test_wav(&wav_b, 15, 293.66);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let room = RoomIdentity::generate().expect("room gen");

    let (core_a, _rx_a) = spawn_isolated_core(
        "GwHostA",
        &dir_a,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;
    wait_until(Duration::from_secs(5), "GwHostA connected", || {
        core_a.connect_snapshot().connected
    })
    .await;

    let (core_b, mut rx_b) = spawn_isolated_core(
        "PeerB",
        &dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        false,
        None,
    )
    .await;
    core_a.connect_create_spake2_code();
    wait_until(Duration::from_secs(5), "GwHostA spake2 code", || {
        core_a.connect_snapshot().spake2_code.is_some()
    })
    .await;
    let code_b = core_a
        .connect_snapshot()
        .spake2_code
        .expect("spake2 code for B");
    core_b.connect_join_spake2_code(code_b);

    wait_until(Duration::from_secs(8), "GwHostA & PeerB connected", || {
        let sa = core_a.connect_snapshot();
        let sb = core_b.connect_snapshot();
        sa.connected
            && sb.connected
            && sa.room_id.is_some()
            && sa.room_id == sb.room_id
            && sa.devices.iter().filter(|d| d.online).count() == 2
            && sb.devices.iter().filter(|d| d.online).count() == 2
    })
    .await;

    // GroupKey must be synchronized from ConnectEngine to YtService on both peers.
    wait_until(Duration::from_secs(3), "GroupKey synced to YtService", || {
        let gk_a = core_a.connect_engine().current_group_key();
        let gk_b = core_b.connect_engine().current_group_key();
        gk_a.is_some()
            && gk_a == gk_b
            && core_a.yt_service().group_key() == gk_a
            && core_b.yt_service().group_key() == gk_b
    })
    .await;

    // Put PeerB in active local playback BEFORE UpdateDevicePresence arrives so we can
    // prove UpdateDevicePresence NEVER steals ownership or calls ExecuteRemoteCommand.
    core_b.state.write().settings.modules.local_audio_overrides.insert(
        "b_local".to_string(),
        wav_b.to_string_lossy().to_string(),
    );
    core_b
        .play_queue(vec![make_track("b_local", "PeerB Local Track", 15_000)], 0, true)
        .await;
    wait_until(Duration::from_secs(5), "PeerB active local owner", || {
        core_b.playback_target().is_local() && core_b.state.read().is_playing
    })
    .await;

    // Drain prior notifications before UpdateDevicePresence arrives so we can observe
    // ConnectUpdated + YtStatusUpdated triggered by GwHostA's presence announcement.
    while rx_b.try_recv().is_ok() {}
    let id_b = core_b.connect_engine().self_device_id().to_string();

    // Start a REAL YtLanGatewayServer on GwHostA bound under GroupKey.
    let gk_a = core_a
        .connect_engine()
        .current_group_key()
        .expect("GroupKey present on GwHostA");
    let addrs = core_a
        .yt_service()
        .start_or_update_lan_gateway(true, 0, None, Some(gk_a))
        .await
        .expect("start_or_update_lan_gateway")
        .expect("gateway addrs");
    assert!(!addrs.is_empty(), "gateway must bind at least one LAN addr");

    let id_a = core_a.connect_engine().self_device_id().to_string();
    wait_until(Duration::from_secs(5), "PeerB discovered GwHostA yt_gateway", || {
        core_b
            .connect_snapshot()
            .devices
            .iter()
            .find(|d| d.device_id == id_a)
            .and_then(|d| d.yt_gateway.as_ref())
            .is_some_and(|gw| gw.healthy && !gw.lan_addrs.is_empty())
    })
    .await;

    // Verify ConnectEngine updated ConnectUpdated and YtStatusUpdated automatically
    // without interrupting PeerB's active local playback or AP Soft Lease!
    let mut saw_connect_updated = false;
    let mut saw_yt_lan_status = false;
    let notif_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < notif_deadline && !(saw_connect_updated && saw_yt_lan_status) {
        match tokio::time::timeout(Duration::from_millis(250), rx_b.recv()).await {
            Ok(Some(CoreNotification::ConnectUpdated(snap))) => {
                if snap
                    .devices
                    .iter()
                    .find(|d| d.device_id == id_a)
                    .and_then(|d| d.yt_gateway.as_ref())
                    .is_some_and(|gw| gw.healthy && !gw.lan_addrs.is_empty())
                {
                    saw_connect_updated = true;
                }
            }
            Ok(Some(CoreNotification::YtStatusUpdated {
                status: YtTransportStatus::LanGateway { device_id, .. },
                ..
            })) if device_id == id_a => {
                saw_yt_lan_status = true;
            }
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    assert!(saw_connect_updated, "PeerB must emit ConnectUpdated with GwHostA yt_gateway");
    assert!(
        saw_yt_lan_status,
        "PeerB must automatically emit YtStatusUpdated::LanGateway on DevicePresenceUpdated"
    );
    assert_eq!(
        core_b.connect_snapshot().active_device_id.as_deref(),
        Some(id_b.as_str()),
        "UpdateDevicePresence must never disturb PeerB's active device ownership"
    );
    assert!(
        core_b.playback_target().is_local() && core_b.state.read().is_playing,
        "UpdateDevicePresence must never pollute AP Soft Lease or pause PeerB"
    );

    // PeerB's YtService must probe GwHostA's real LAN gateway and enter LanGateway status!
    let yt_status = core_b.yt_service().check_connectivity().await;
    assert!(
        matches!(
            yt_status,
            YtTransportStatus::LanGateway { ref device_id, .. } if device_id == &id_a
        ),
        "expected PeerB YtTransportStatus::LanGateway pointing at GwHostA, got {yt_status:?}"
    );

    // Now test automatic re-announcement of GwHostA's real Desktop yt_gateway on late peer join (PeerC).
    let expected_gw = YtGatewayInfo {
        lan_addrs: addrs.clone(),
        healthy: true,
        egress: core_a
            .yt_service()
            .gateway_info(DeviceKind::Desktop)
            .expect("GwHostA gateway_info")
            .egress,
        device_kind: DeviceKind::Desktop,
    };

    let (core_c, _rx_c) = spawn_isolated_core(
        "LatePeerC",
        &dir_c,
        relay.http_url(),
        Some(relay.relay_pk()),
        false,
        None,
    )
    .await;
    core_a.connect_create_spake2_code();
    wait_until(Duration::from_secs(5), "spake2 code for LatePeerC", || {
        core_a.connect_snapshot().spake2_code.is_some()
    })
    .await;
    let code_c = core_a
        .connect_snapshot()
        .spake2_code
        .expect("spake2 code for C");
    core_c.connect_join_spake2_code(code_c);

    wait_until(
        Duration::from_secs(8),
        "LatePeerC received re-announced yt_gateway automatically on join",
        || {
            let sc = core_c.connect_snapshot();
            sc.connected
                && sc.devices.iter().filter(|d| d.online).count() == 3
                && sc
                    .devices
                    .iter()
                    .find(|d| d.device_id == id_a)
                    .and_then(|d| d.yt_gateway.as_ref())
                    == Some(&expected_gw)
        },
    )
    .await;

    // Disconnect GwHostA -> PeerB & LatePeerC must immediately prune GwHostA's yt_gateway!
    let mut off_cfg = core_a.connect_config();
    off_cfg.enabled = false;
    core_a.connect_set_config(off_cfg);

    wait_until(
        Duration::from_secs(5),
        "PeerB and LatePeerC pruned disconnected GwHostA yt_gateway",
        || {
            let pruned_b = core_b
                .connect_snapshot()
                .devices
                .iter()
                .find(|d| d.device_id == id_a)
                .is_some_and(|d| !d.online && d.yt_gateway.is_none());
            let pruned_c = core_c
                .connect_snapshot()
                .devices
                .iter()
                .find(|d| d.device_id == id_a)
                .is_some_and(|d| !d.online && d.yt_gateway.is_none());
            pruned_b && pruned_c
        },
    )
    .await;

    core_a.yt_service().stop_lan_gateway().await;
    relay.shutdown().await;
}

#[tokio::test]
async fn connect_v2_hybrid_queue_sync_youtube_source_and_origin() {
    let tmp = TempDirGuard::new("noctune-connect-v2-hybrid");
    let dir_a = tmp.path.join("a");
    let dir_b = tmp.path.join("b");
    let wav_yt = tmp.path.join("yt_uncut.wav");
    let wav_fb = tmp.path.join("ym_fallback.wav");
    write_test_wav(&wav_yt, 12, 349.23);
    write_test_wav(&wav_fb, 12, 440.0);

    let relay = spawn_relay(relay_cfg()).await.unwrap();
    let room = RoomIdentity::generate().expect("room gen");

    let (core_a, _rx_a) = spawn_isolated_core(
        "HybridA",
        &dir_a,
        relay.http_url(),
        Some(relay.relay_pk()),
        true,
        Some(*room.room_secret()),
    )
    .await;
    wait_until(Duration::from_secs(5), "HybridA connected", || {
        core_a.connect_snapshot().connected
    })
    .await;

    let (core_b, _rx_b) = spawn_isolated_core(
        "HybridB",
        &dir_b,
        relay.http_url(),
        Some(relay.relay_pk()),
        false,
        None,
    )
    .await;
    core_a.connect_create_spake2_code();
    wait_until(Duration::from_secs(5), "HybridA spake2 code", || {
        core_a.connect_snapshot().spake2_code.is_some()
    })
    .await;
    let code = core_a
        .connect_snapshot()
        .spake2_code
        .expect("spake2 code present");
    core_b.connect_join_spake2_code(code);

    wait_until(Duration::from_secs(8), "HybridA & HybridB paired", || {
        let sa = core_a.connect_snapshot();
        let sb = core_b.connect_snapshot();
        sa.connected
            && sb.connected
            && sa.room_id == sb.room_id
            && sa.devices.iter().filter(|d| d.online).count() == 2
            && sb.devices.iter().filter(|d| d.online).count() == 2
    })
    .await;

    {
        let mut st_a = core_a.state.write();
        st_a.settings.modules.local_audio_overrides.insert(
            "yt:dQw4w9WgXcQ".to_string(),
            wav_yt.to_string_lossy().to_string(),
        );
        st_a.settings.modules.local_audio_overrides.insert(
            "998877".to_string(),
            wav_fb.to_string_lossy().to_string(),
        );
    }

    let yt_track = make_track("yt:dQw4w9WgXcQ", "YT Uncut Song", 180_000);
    let ym_track = make_track("998877", "YM Fallback Song", 195_000);
    core_a
        .play_queue(vec![yt_track, ym_track], 0, true)
        .await;

    wait_until(Duration::from_secs(5), "HybridB synced hybrid queue", || {
        let sb = core_b.state.read();
        core_b.playback_target().is_remote()
            && sb.queue.len() == 2
            && sb.queue[0].id == "yt:dQw4w9WgXcQ"
            && sb.queue[0].is_youtube()
            && sb.queue[1].id == "998877"
            && !sb.queue[1].is_youtube()
            && sb.current_track.as_ref().map(|t| t.id.as_str()) == Some("yt:dQw4w9WgXcQ")
    })
    .await;

    // Publish ConnectLocalState with explicit YtFallback PlaybackOriginWire and
    // TrackSourceWire::YouTube over the real E2E relay channel.
    let fb_compact = CompactTrackMeta {
        id: "998877".to_string(),
        title: "YM Fallback Song".to_string(),
        duration_ms: 195_000,
        available: true,
        canonical_track_id: "998877".to_string(),
        source: Some(TrackSourceWire::YouTube {
            video_id: "fbVid123456".to_string(),
        }),
        yt_video_id: Some("fbVid123456".to_string()),
        playback_origin: Some(PlaybackOriginWire::YtFallback),
        ..Default::default()
    };
    let active_item_id = core_a.state.read().queue_item_ids.get(1).copied();
    core_a.connect_engine().update_local_state(ConnectLocalState {
        is_playing: true,
        position_ms: 12_000,
        queue_rev: core_a.state.read().queue_revision,
        active_item_id,
        current_track: Some(fb_compact),
        ..Default::default()
    });

    wait_until(Duration::from_secs(4), "HybridB mirrored YtFallback origin", || {
        let sb = core_b.state.read();
        sb.current_track.as_ref().map(|t| t.id.as_str()) == Some("998877")
            && sb.current_playback_origin == PlaybackOrigin::YtFallback
    })
    .await;

    relay.shutdown().await;
}
