use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use noctune_connect_proto::{
    ClockState, DeviceCapabilities, DeviceCert, DeviceIdentity, DeviceKind, E2eEnvelope,
    E2ePayload, GroupKey, PairCreateResponse, PairJoinResponse, PairOkResponse, PairPollResponse,
    PairRequest, PairResultResponse, PairingBundle, PlaybackClock, PubKey32, RoomId, RoomIdentity,
    RoomManifest, Spake2Initiator, Spake2Joiner, TrustedDeviceEntry, WireMessage, WrappedGroupKey,
    compute_confirm_a, compute_confirm_b, derive_room_secret_from_sync, hash_wrapped_keys,
    unwrap_group_key, verify_confirm_a, verify_confirm_b,
};
use noctune_relay::{RelayConfig, RelayHandle, spawn_relay};
use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;

type WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn ephemeral_relay_config() -> RelayConfig {
    RelayConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
        max_conns_per_ip: 128,
        handshake_burst: 256,
        handshake_refill_per_sec: 256.0,
        ..RelayConfig::default()
    }
}

struct AuthedConn {
    ws: WsClient,
    server_generation: Uuid,
    active_device_pk: Option<PubKey32>,
    wrapped_key: Option<WrappedGroupKey>,
    manifest_blob: Option<Bytes>,
}

async fn connect_authed(
    ws_url: &str,
    room_id: RoomId,
    dev: &DeviceIdentity,
    cert: &DeviceCert,
    name: &str,
    last_playback_epoch: u64,
) -> std::result::Result<AuthedConn, (String, String)> {
    let (mut ws, _) = connect_async(ws_url)
        .await
        .map_err(|e| ("connect_error".to_string(), e.to_string()))?;

    let challenge_frame = ws
        .next()
        .await
        .ok_or_else(|| ("eof".to_string(), "ws closed before AuthChallenge".to_string()))?
        .map_err(|e| ("ws_error".to_string(), e.to_string()))?;
    let challenge_txt = challenge_frame
        .into_text()
        .map_err(|e| ("ws_error".to_string(), e.to_string()))?;
    let WireMessage::AuthChallenge {
        nonce,
        server_generation,
        ..
    } = serde_json::from_str::<WireMessage>(&challenge_txt)
        .map_err(|e| ("json_error".to_string(), e.to_string()))?
    else {
        return Err(("unexpected".to_string(), "expected AuthChallenge".to_string()));
    };

    let sig = dev
        .sign_auth_challenge(room_id, &nonce, server_generation)
        .expect("sign auth challenge");
    let resp = WireMessage::AuthResponse {
        room_id,
        device_pk: dev.device_pk,
        device_name: name.to_string(),
        device_kind: DeviceKind::Desktop,
        cert: cert.clone(),
        capabilities: DeviceCapabilities::default(),
        last_playback_epoch,
        sig,
    };
    ws.send(Message::Text(
        serde_json::to_string(&resp)
            .expect("serialize AuthResponse")
            .into(),
    ))
        .await
        .map_err(|e| ("ws_error".to_string(), e.to_string()))?;

    let reply = ws
        .next()
        .await
        .ok_or_else(|| ("eof".to_string(), "ws closed before AuthOk".to_string()))?
        .map_err(|e| ("ws_error".to_string(), e.to_string()))?;
    let reply_txt = reply
        .into_text()
        .map_err(|e| ("ws_error".to_string(), e.to_string()))?;
    match serde_json::from_str::<WireMessage>(&reply_txt)
        .map_err(|e| ("json_error".to_string(), e.to_string()))?
    {
        WireMessage::AuthOk {
            server_generation,
            active_device_pk,
            wrapped_key,
            manifest_blob,
            ..
        } => Ok(AuthedConn {
            ws,
            server_generation,
            active_device_pk,
            wrapped_key,
            manifest_blob,
        }),
        WireMessage::AuthError { code, message } => Err((code, message)),
        other => Err(("unexpected".to_string(), format!("{other:?}"))),
    }
}

async fn send_wire(ws: &mut WsClient, msg: &WireMessage) {
    let txt = serde_json::to_string(msg).expect("serialize wire");
    ws.send(Message::Text(txt.into()))
        .await
        .expect("send ws frame");
}

async fn recv_until_timeout<F>(
    ws: &mut WsClient,
    timeout: Duration,
    mut pred: F,
) -> Option<WireMessage>
where
    F: FnMut(&WireMessage) -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let next = tokio::time::timeout_at(deadline, ws.next()).await.ok()??.ok()?;
        match next {
            Message::Text(txt) => {
                if let Ok(parsed) = serde_json::from_str::<WireMessage>(&txt)
                    && pred(&parsed)
                {
                    return Some(parsed);
                }
            }
            Message::Binary(bin) => {
                if let Ok(parsed) = serde_json::from_slice::<WireMessage>(&bin)
                    && pred(&parsed)
                {
                    return Some(parsed);
                }
            }
            Message::Ping(p) => {
                let _ = ws.send(Message::Pong(p)).await;
            }
            Message::Pong(_) => {}
            Message::Close(_) | Message::Frame(_) => return None,
        }
    }
}

async fn recv_until<F>(ws: &mut WsClient, pred: F) -> WireMessage
where
    F: FnMut(&WireMessage) -> bool,
{
    recv_until_timeout(ws, Duration::from_secs(5), pred)
        .await
        .expect("timed out waiting for expected WireMessage")
}

async fn assert_no_match<F>(ws: &mut WsClient, window: Duration, mut pred: F)
where
    F: FnMut(&WireMessage) -> bool,
{
    let deadline = tokio::time::Instant::now() + window;
    loop {
        match tokio::time::timeout_at(deadline, ws.next()).await {
            Err(_) => return,
            Ok(None) => return,
            Ok(Some(Err(_))) => return,
            Ok(Some(Ok(Message::Text(txt)))) => {
                if let Ok(msg) = serde_json::from_str::<WireMessage>(&txt)
                    && pred(&msg)
                {
                    panic!("unexpectedly received forbidden message: {msg:?}");
                }
            }
            Ok(Some(Ok(Message::Ping(p)))) => {
                let _ = ws.send(Message::Pong(p)).await;
            }
            Ok(Some(Ok(_))) => {}
        }
    }
}

async fn wait_for_ws_close(ws: &mut WsClient, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, async {
        while let Some(item) = ws.next().await {
            match item {
                Ok(Message::Close(_)) | Err(_) => return true,
                Ok(_) => {}
            }
        }
        true
    })
    .await
    .unwrap_or(false)
}

async fn post_pair_http(addr: SocketAddr, req_body: &PairRequest) -> (u16, serde_json::Value) {
    let body_bytes = serde_json::to_vec(req_body).expect("serialize PairRequest");
    let mut stream = TcpStream::connect(addr).await.expect("tcp connect pair");
    let header = format!(
        "POST /v1/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream
        .write_all(header.as_bytes())
        .await
        .expect("write pair header");
    stream
        .write_all(&body_bytes)
        .await
        .expect("write pair body");
    stream.flush().await.expect("flush pair req");

    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read pair resp");
    let raw = String::from_utf8_lossy(&buf);
    let (head, body) = raw.split_once("\r\n\r\n").expect("http split");
    let status_line = head.lines().next().expect("status line");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("parse code");
    let json = serde_json::from_str(body.trim()).expect("parse pair response json");
    (code, json)
}

async fn http_get_raw(addr: SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("tcp connect");
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.expect("write req");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read resp");
    let raw = String::from_utf8_lossy(&buf);
    let (head, body) = raw.split_once("\r\n\r\n").expect("http split");
    let status_line = head.lines().next().expect("status line");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("parse code");
    (code, body.to_string())
}

fn make_state_envelope(
    room: &RoomIdentity,
    group_key: &GroupKey,
    sender: &DeviceIdentity,
    session_epoch: u64,
    sender_seq: u64,
    pos_ms: u64,
) -> E2eEnvelope {
    let payload = E2ePayload::StateSnapshot {
        cmd_id: [sender_seq as u8; 16],
        clock: PlaybackClock::new(pos_ms, 1_700_000_000_000, 1.0, ClockState::Playing),
        queue_rev: 1,
        active_item_id: Some(10),
        current_track: None,
        context: noctune_connect_proto::PlaybackContext::Liked,
        shuffle: false,
        smart_shuffle: false,
        repeat: noctune_connect_proto::RepeatModeWire::None,
        dj_enabled: false,
        volume: 0.8,
        muted: false,
        speed_pitch: 1.0,
        uncensor: None,
    };
    E2eEnvelope::seal(
        room.room_id(),
        group_key,
        sender.device_pk,
        session_epoch,
        sender_seq,
        &payload,
    )
    .expect("seal StateSnapshot")
}

async fn make_a_active(
    handle: &RelayHandle,
    room: &RoomIdentity,
    dev_a: &DeviceIdentity,
    cert_a: &DeviceCert,
) -> AuthedConn {
    let mut conn_a = connect_authed(handle.ws_url(), room.room_id(), dev_a, cert_a, "Player A", 0)
        .await
        .expect("connect A");
    let proof1 = dev_a
        .sign_transfer_proof(
            room.room_id(),
            cert_a.clone(),
            dev_a.device_pk,
            [1u8; 16],
            1,
            false,
        )
        .expect("sign transfer proof1");
    send_wire(
        &mut conn_a.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_a.device_pk,
            expected_playback_epoch: 1,
            proof: proof1,
        },
    )
    .await;
    let committed = recv_until(&mut conn_a.ws, |m| {
        matches!(
            m,
            WireMessage::TransferCommit {
                new_playback_epoch: 1,
                ..
            }
        )
    })
    .await;
    assert!(matches!(
        committed,
        WireMessage::TransferCommit {
            new_active_device_pk,
            new_playback_epoch: 1,
            ..
        } if new_active_device_pk == dev_a.device_pk
    ));
    conn_a
}

#[tokio::test]
async fn happy_five_step_two_pc_transfer_preserves_state_and_exact_pos() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let group_key = room.initial_group_key().unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

    let mut conn_a = make_a_active(&handle, &room, &dev_a, &cert_a).await;
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "Player B", 0)
        .await
        .unwrap();

    // A publishes encrypted playback state so TransferPrepare delivers latest_state to B.
    let state_env = make_state_envelope(&room, &group_key, &dev_a, 1, 1, 77_000);
    send_wire(&mut conn_a.ws, &WireMessage::StateRealtime(state_env.clone())).await;
    let _ = recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::StateRealtime(_))).await;

    // Step 1: B initiates TransferBegin(B, epoch 2)
    let proof2 = dev_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            dev_b.device_pk,
            [2u8; 16],
            2,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_b.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_b.device_pk,
            expected_playback_epoch: 2,
            proof: proof2.clone(),
        },
    )
    .await;

    // Step 2: B gets TransferPrepare with state_snapshot; A must NOT get FreezeAndYield yet.
    let WireMessage::TransferPrepare {
        transfer_id,
        target_device_pk,
        expected_playback_epoch,
        state_snapshot,
        ..
    } = recv_until(&mut conn_b.ws, |m| {
        matches!(m, WireMessage::TransferPrepare { .. })
    })
    .await
    else {
        unreachable!();
    };
    assert_eq!(target_device_pk, dev_b.device_pk);
    assert_eq!(expected_playback_epoch, 2);
    let snap_bytes = state_snapshot.expect("TransferPrepare should carry latest_state");
    let decoded_snap: E2eEnvelope = serde_json::from_slice(&snap_bytes).unwrap();
    assert_eq!(decoded_snap, state_env);

    assert_no_match(&mut conn_a.ws, Duration::from_millis(120), |m| {
        matches!(m, WireMessage::FreezeAndYield { .. })
    })
    .await;

    // Step 3: B replies TransferReady
    send_wire(
        &mut conn_b.ws,
        &WireMessage::TransferReady {
            transfer_id,
            target_device_pk: dev_b.device_pk,
        },
    )
    .await;

    // Step 4: A receives FreezeAndYield and verifies TransferProof before yielding exact_pos_ms
    let WireMessage::FreezeAndYield {
        transfer_id: freeze_tid,
        from_device_pk,
        expected_playback_epoch: freeze_epoch,
        proof: received_proof,
    } = recv_until(&mut conn_a.ws, |m| {
        matches!(m, WireMessage::FreezeAndYield { .. })
    })
    .await
    else {
        unreachable!();
    };
    assert_eq!(freeze_tid, transfer_id);
    assert_eq!(from_device_pk, dev_a.device_pk);
    assert_eq!(freeze_epoch, 2);
    assert!(
        received_proof
            .verify(room.room_id(), 1, &HashSet::new())
            .is_ok()
    );

    send_wire(
        &mut conn_a.ws,
        &WireMessage::YieldAck {
            transfer_id: freeze_tid,
            exact_pos_ms: 91_234,
        },
    )
    .await;

    // Step 5: Atomic TransferCommit to B + RoomPresence to all
    let commit = recv_until(&mut conn_b.ws, |m| {
        matches!(m, WireMessage::TransferCommit { .. })
    })
    .await;
    assert!(matches!(
        commit,
        WireMessage::TransferCommit {
            new_active_device_pk,
            new_playback_epoch: 2,
            start_pos_ms: Some(91_234),
            ..
        } if new_active_device_pk == dev_b.device_pk
    ));

    let presence_a = recv_until(&mut conn_a.ws, |m| {
        matches!(
            m,
            WireMessage::RoomPresence {
                session_version,
                active_device_pk: Some(pk),
                ..
            } if session_version.playback_epoch == 2 && *pk == dev_b.device_pk
        )
    })
    .await;
    assert!(matches!(presence_a, WireMessage::RoomPresence { .. }));

    handle.shutdown().await;
}

#[tokio::test]
async fn two_pc_rollback_on_prepare_error_and_target_disconnect_keeps_a_uninterrupted() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let dev_c = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
    let cert_c = room.sign_device_cert(dev_c.device_pk, 100).unwrap();

    let mut conn_a = make_a_active(&handle, &room, &dev_a, &cert_a).await;
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 0)
        .await
        .unwrap();
    let mut conn_c = connect_authed(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 0)
        .await
        .unwrap();

    // Case 1: Target B responds TransferPrepareError
    let proof1 = dev_c
        .sign_transfer_proof(
            room.room_id(),
            cert_c.clone(),
            dev_b.device_pk,
            [11u8; 16],
            2,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_c.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_b.device_pk,
            expected_playback_epoch: 2,
            proof: proof1,
        },
    )
    .await;

    let WireMessage::TransferPrepare { transfer_id, .. } =
        recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
    else {
        unreachable!();
    };
    send_wire(
        &mut conn_b.ws,
        &WireMessage::TransferPrepareError {
            transfer_id,
            reason: "audio_pipeline_failed".to_string(),
        },
    )
    .await;

    let abort1 = recv_until(&mut conn_c.ws, |m| matches!(m, WireMessage::TransferAbort { .. })).await;
    assert!(matches!(
        abort1,
        WireMessage::TransferAbort { reason, .. } if reason == "audio_pipeline_failed"
    ));
    assert_no_match(&mut conn_a.ws, Duration::from_millis(120), |m| {
        matches!(
            m,
            WireMessage::FreezeAndYield { .. } | WireMessage::PauseAndYield { .. }
        )
    })
    .await;

    // Case 2: Target B disconnects mid-Preparing -> C gets TransferAbort("target_disconnected"), A uninterrupted
    let proof2 = dev_c
        .sign_transfer_proof(
            room.room_id(),
            cert_c.clone(),
            dev_b.device_pk,
            [12u8; 16],
            2,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_c.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_b.device_pk,
            expected_playback_epoch: 2,
            proof: proof2,
        },
    )
    .await;
    let _ = recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::TransferPrepare { .. })).await;
    let _ = conn_b.ws.close(None).await;
    drop(conn_b);

    let abort2 = recv_until(&mut conn_c.ws, |m| matches!(m, WireMessage::TransferAbort { .. })).await;
    assert!(matches!(
        abort2,
        WireMessage::TransferAbort { reason, .. } if reason == "target_disconnected"
    ));
    assert_no_match(&mut conn_a.ws, Duration::from_millis(120), |m| {
        matches!(
            m,
            WireMessage::FreezeAndYield { .. } | WireMessage::PauseAndYield { .. }
        )
    })
    .await;

    // Verify room wasn't wedged: C can immediately transfer to itself at epoch 2
    let proof3 = dev_c
        .sign_transfer_proof(
            room.room_id(),
            cert_c.clone(),
            dev_c.device_pk,
            [13u8; 16],
            2,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_c.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_c.device_pk,
            expected_playback_epoch: 2,
            proof: proof3,
        },
    )
    .await;
    let WireMessage::TransferPrepare {
        transfer_id: tid3, ..
    } = recv_until(&mut conn_c.ws, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
    else {
        unreachable!();
    };
    send_wire(
        &mut conn_c.ws,
        &WireMessage::TransferReady {
            transfer_id: tid3,
            target_device_pk: dev_c.device_pk,
        },
    )
    .await;
    let WireMessage::FreezeAndYield {
        transfer_id: ftid3, ..
    } = recv_until(&mut conn_a.ws, |m| matches!(m, WireMessage::FreezeAndYield { .. })).await
    else {
        unreachable!();
    };
    send_wire(
        &mut conn_a.ws,
        &WireMessage::YieldAck {
            transfer_id: ftid3,
            exact_pos_ms: 55_000,
        },
    )
    .await;
    let committed_c =
        recv_until(&mut conn_c.ws, |m| matches!(m, WireMessage::TransferCommit { .. })).await;
    assert!(matches!(
        committed_c,
        WireMessage::TransferCommit {
            new_playback_epoch: 2,
            start_pos_ms: Some(55_000),
            ..
        }
    ));

    handle.shutdown().await;
}

#[tokio::test]
async fn two_pc_prepare_timeout_six_secs_aborts_without_interrupting_a() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

    let mut conn_a = make_a_active(&handle, &room, &dev_a, &cert_a).await;
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 0)
        .await
        .unwrap();

    let started = tokio::time::Instant::now();
    let proof = dev_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            dev_b.device_pk,
            [21u8; 16],
            2,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_b.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_b.device_pk,
            expected_playback_epoch: 2,
            proof,
        },
    )
    .await;

    let _ = recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::TransferPrepare { .. })).await;
    // B intentionally stays silent past 6s prepare timeout.
    let abort = recv_until_timeout(&mut conn_b.ws, Duration::from_secs(9), |m| {
        matches!(m, WireMessage::TransferAbort { .. })
    })
    .await
    .expect("expected TransferAbort on 6s prepare timeout");

    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(5_800),
        "prepare_timeout fired too early: {elapsed:?}"
    );
    assert!(matches!(
        abort,
        WireMessage::TransferAbort { reason, .. } if reason == "prepare_timeout"
    ));

    // A must never have received FreezeAndYield or PauseAndYield.
    assert_no_match(&mut conn_a.ws, Duration::from_millis(150), |m| {
        matches!(
            m,
            WireMessage::FreezeAndYield { .. }
                | WireMessage::PauseAndYield { .. }
                | WireMessage::TransferCommit { .. }
        )
    })
    .await;

    handle.shutdown().await;
}

#[tokio::test]
async fn two_pc_offline_and_unresponsive_a_commit_with_start_pos_none() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

    let mut conn_a = make_a_active(&handle, &room, &dev_a, &cert_a).await;
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 0)
        .await
        .unwrap();

    // Subcase 1: A disconnects -> B transfer skips 2s freeze timeout and commits immediately with None
    let _ = conn_a.ws.close(None).await;
    drop(conn_a);
    let _ = recv_until(&mut conn_b.ws, |m| {
        matches!(m, WireMessage::RoomPresence { devices, .. } if devices.len() == 1)
    })
    .await;

    let started_fast = tokio::time::Instant::now();
    let proof_b = dev_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            dev_b.device_pk,
            [31u8; 16],
            2,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_b.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_b.device_pk,
            expected_playback_epoch: 2,
            proof: proof_b,
        },
    )
    .await;
    let WireMessage::TransferPrepare {
        transfer_id: tid_b, ..
    } = recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
    else {
        unreachable!();
    };
    send_wire(
        &mut conn_b.ws,
        &WireMessage::TransferReady {
            transfer_id: tid_b,
            target_device_pk: dev_b.device_pk,
        },
    )
    .await;

    let commit_offline =
        recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::TransferCommit { .. })).await;
    let fast_elapsed = started_fast.elapsed();
    assert!(
        fast_elapsed < Duration::from_millis(800),
        "offline A should skip 2s wait, took {fast_elapsed:?}"
    );
    assert!(matches!(
        commit_offline,
        WireMessage::TransferCommit {
            new_playback_epoch: 2,
            start_pos_ms: None,
            ..
        }
    ));

    // Subcase 2: A reconnects, B is active and connected, A initiates transfer -> B ignores FreezeAndYield for 2s -> commits with None
    let mut conn_a2 = connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A2", 1)
        .await
        .unwrap();
    let proof_a = dev_a
        .sign_transfer_proof(
            room.room_id(),
            cert_a.clone(),
            dev_a.device_pk,
            [32u8; 16],
            3,
            false,
        )
        .unwrap();
    send_wire(
        &mut conn_a2.ws,
        &WireMessage::TransferBegin {
            target_device_pk: dev_a.device_pk,
            expected_playback_epoch: 3,
            proof: proof_a,
        },
    )
    .await;
    let WireMessage::TransferPrepare {
        transfer_id: tid_a, ..
    } = recv_until(&mut conn_a2.ws, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
    else {
        unreachable!();
    };
    let freeze_started = tokio::time::Instant::now();
    send_wire(
        &mut conn_a2.ws,
        &WireMessage::TransferReady {
            transfer_id: tid_a,
            target_device_pk: dev_a.device_pk,
        },
    )
    .await;
    let _ = recv_until(&mut conn_b.ws, |m| matches!(m, WireMessage::FreezeAndYield { .. })).await;

    // B intentionally does NOT send YieldAck -> 2s timeout commits TransferCommit with start_pos_ms: None
    let commit_timeout = recv_until_timeout(&mut conn_a2.ws, Duration::from_secs(4), |m| {
        matches!(m, WireMessage::TransferCommit { .. })
    })
    .await
    .expect("expected TransferCommit after 2s freeze timeout");
    let freeze_elapsed = freeze_started.elapsed();
    assert!(
        freeze_elapsed >= Duration::from_millis(1_850),
        "freeze timeout fired too early: {freeze_elapsed:?}"
    );
    assert!(matches!(
        commit_timeout,
        WireMessage::TransferCommit {
            new_active_device_pk,
            new_playback_epoch: 3,
            start_pos_ms: None,
            ..
        } if new_active_device_pk == dev_a.device_pk
    ));

    handle.shutdown().await;
}

#[tokio::test]
async fn concurrent_two_pc_transfer_race_produces_one_commit_and_one_abort() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let dev_c = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
    let cert_c = room.sign_device_cert(dev_c.device_pk, 100).unwrap();

    let mut conn_a = make_a_active(&handle, &room, &dev_a, &cert_a).await;
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 0)
        .await
        .unwrap();
    let mut conn_c = connect_authed(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 0)
        .await
        .unwrap();

    let proof_b = dev_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            dev_b.device_pk,
            [41u8; 16],
            2,
            false,
        )
        .unwrap();
    let proof_c = dev_c
        .sign_transfer_proof(
            room.room_id(),
            cert_c.clone(),
            dev_c.device_pk,
            [42u8; 16],
            2,
            false,
        )
        .unwrap();

    let msg_b = WireMessage::TransferBegin {
        target_device_pk: dev_b.device_pk,
        expected_playback_epoch: 2,
        proof: proof_b,
    };
    let msg_c = WireMessage::TransferBegin {
        target_device_pk: dev_c.device_pk,
        expected_playback_epoch: 2,
        proof: proof_c,
    };

    tokio::join!(
        send_wire(&mut conn_b.ws, &msg_b),
        send_wire(&mut conn_c.ws, &msg_c)
    );

    let (res_b, res_c) = tokio::join!(
        recv_until(&mut conn_b.ws, |m| matches!(
            m,
            WireMessage::TransferPrepare { .. } | WireMessage::TransferAbort { .. }
        )),
        recv_until(&mut conn_c.ws, |m| matches!(
            m,
            WireMessage::TransferPrepare { .. } | WireMessage::TransferAbort { .. }
        ))
    );

    let (winner_ws, winner_pk, loser_msg) = match (res_b, res_c) {
        (WireMessage::TransferPrepare { transfer_id, .. }, abort @ WireMessage::TransferAbort { .. }) => {
            ((&mut conn_b.ws, transfer_id), dev_b.device_pk, abort)
        }
        (abort @ WireMessage::TransferAbort { .. }, WireMessage::TransferPrepare { transfer_id, .. }) => {
            ((&mut conn_c.ws, transfer_id), dev_c.device_pk, abort)
        }
        (other_b, other_c) => panic!("expected 1 Prepare and 1 Abort, got B={other_b:?}, C={other_c:?}"),
    };
    assert!(matches!(
        loser_msg,
        WireMessage::TransferAbort { reason, .. } if reason == "transfer_in_progress"
    ));

    send_wire(
        winner_ws.0,
        &WireMessage::TransferReady {
            transfer_id: winner_ws.1,
            target_device_pk: winner_pk,
        },
    )
    .await;
    let WireMessage::FreezeAndYield {
        transfer_id: ftid, ..
    } = recv_until(&mut conn_a.ws, |m| matches!(m, WireMessage::FreezeAndYield { .. })).await
    else {
        unreachable!();
    };
    send_wire(
        &mut conn_a.ws,
        &WireMessage::YieldAck {
            transfer_id: ftid,
            exact_pos_ms: 12_345,
        },
    )
    .await;

    let committed = recv_until(winner_ws.0, |m| {
        matches!(m, WireMessage::TransferCommit { .. })
    })
    .await;
    assert!(matches!(
        committed,
        WireMessage::TransferCommit {
            new_active_device_pk,
            new_playback_epoch: 2,
            start_pos_ms: Some(12_345),
            ..
        } if new_active_device_pk == winner_pk
    ));

    handle.shutdown().await;
}

#[tokio::test]
async fn relay_restart_recovery_selects_deterministic_winner_and_sends_authentic_pause_and_yield() {
    let handle1 = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let gen1 = handle1.server_generation();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let dev_c = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
    let cert_c = room.sign_device_cert(dev_c.device_pk, 100).unwrap();

    let mut conn_a1 = make_a_active(&handle1, &room, &dev_a, &cert_a).await;
    assert_eq!(conn_a1.server_generation, gen1);
    let _ = conn_a1.ws.close(None).await;
    drop(conn_a1);
    handle1.shutdown().await;

    // Relay gen2 starts with a new server_generation and empty room ownership.
    let handle2 = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let gen2 = handle2.server_generation();
    assert_ne!(gen1, gen2);

    let mut conn_a = connect_authed(handle2.ws_url(), room.room_id(), &dev_a, &cert_a, "A", 5)
        .await
        .unwrap();
    let mut conn_b = connect_authed(handle2.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 2)
        .await
        .unwrap();
    let mut conn_c = connect_authed(handle2.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 1)
        .await
        .unwrap();
    assert_eq!(conn_a.server_generation, gen2);
    assert!(conn_a.active_device_pk.is_none());

    // Spoofed RecoveryClaim (A trying to impersonate C) must be ignored.
    let spoof_sig = dev_a
        .sign_recovery_claim(room.room_id(), gen2, 99, 999_999, true)
        .unwrap();
    send_wire(
        &mut conn_a.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 99,
            is_playing: true,
            last_user_action_ms: 999_999,
            device_pk: dev_c.device_pk,
            cert: cert_c.clone(),
            sig: spoof_sig,
        },
    )
    .await;

    // Authentic RecoveryClaims:
    // A: is_playing=false, last_user_action_ms=99_000, last_epoch=5
    // B: is_playing=true,  last_user_action_ms=5_000,  last_epoch=2
    // C: is_playing=true,  last_user_action_ms=9_000,  last_epoch=1  <-- MUST WIN
    let sig_a = dev_a
        .sign_recovery_claim(room.room_id(), gen2, 5, 99_000, false)
        .unwrap();
    let sig_b = dev_b
        .sign_recovery_claim(room.room_id(), gen2, 2, 5_000, true)
        .unwrap();
    let sig_c = dev_c
        .sign_recovery_claim(room.room_id(), gen2, 1, 9_000, true)
        .unwrap();

    let started = tokio::time::Instant::now();
    send_wire(
        &mut conn_a.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 5,
            is_playing: false,
            last_user_action_ms: 99_000,
            device_pk: dev_a.device_pk,
            cert: cert_a.clone(),
            sig: sig_a,
        },
    )
    .await;
    send_wire(
        &mut conn_b.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 2,
            is_playing: true,
            last_user_action_ms: 5_000,
            device_pk: dev_b.device_pk,
            cert: cert_b.clone(),
            sig: sig_b,
        },
    )
    .await;
    send_wire(
        &mut conn_c.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 1,
            is_playing: true,
            last_user_action_ms: 9_000,
            device_pk: dev_c.device_pk,
            cert: cert_c.clone(),
            sig: sig_c,
        },
    )
    .await;

    let WireMessage::RecoveryWon {
        new_playback_epoch,
        losing_device_pks,
    } = recv_until(&mut conn_c.ws, |m| matches!(m, WireMessage::RecoveryWon { .. })).await
    else {
        unreachable!();
    };
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1_400),
        "recovery 1.5s collection window finished too early: {elapsed:?}"
    );
    assert_eq!(new_playback_epoch, 6);
    let mut expected_losers = vec![dev_a.device_pk, dev_b.device_pk];
    expected_losers.sort();
    assert_eq!(losing_device_pks, expected_losers);

    // Winner C signs RecoveryYieldBroadcast -> losers A and B receive authentic PauseAndYield
    let recovery_proof = dev_c
        .sign_transfer_proof(
            room.room_id(),
            cert_c.clone(),
            dev_c.device_pk,
            [51u8; 16],
            new_playback_epoch,
            true,
        )
        .unwrap();
    send_wire(
        &mut conn_c.ws,
        &WireMessage::RecoveryYieldBroadcast {
            new_playback_epoch,
            proof: recovery_proof,
        },
    )
    .await;

    for (loser_name, loser_conn) in [("A", &mut conn_a), ("B", &mut conn_b)] {
        let WireMessage::PauseAndYield {
            from_device_pk,
            new_active_device_pk,
            new_playback_epoch: py_epoch,
            proof,
        } = recv_until(&mut loser_conn.ws, |m| {
            matches!(m, WireMessage::PauseAndYield { .. })
        })
        .await
        else {
            unreachable!();
        };
        assert_eq!(new_active_device_pk, dev_c.device_pk);
        assert_eq!(py_epoch, 6);
        assert!(
            proof.verify(room.room_id(), 5, &HashSet::new()).is_ok(),
            "loser {loser_name} must verify authentic recovery proof"
        );
        let _ = from_device_pk;
    }

    // Second room on handle2: tie-breaker on device_pk.0 when (is_playing, last_user_action_ms, last_epoch) match
    let room_tie = RoomIdentity::generate().unwrap();
    let d1 = DeviceIdentity::generate().unwrap();
    let d2 = DeviceIdentity::generate().unwrap();
    let c1 = room_tie.sign_device_cert(d1.device_pk, 100).unwrap();
    let c2 = room_tie.sign_device_cert(d2.device_pk, 100).unwrap();
    let (high_dev, high_cert, low_dev, low_cert) = if d1.device_pk > d2.device_pk {
        (d1, c1, d2, c2)
    } else {
        (d2, c2, d1, c1)
    };
    let mut w_high = connect_authed(handle2.ws_url(), room_tie.room_id(), &high_dev, &high_cert, "High", 3)
        .await
        .unwrap();
    let mut w_low = connect_authed(handle2.ws_url(), room_tie.room_id(), &low_dev, &low_cert, "Low", 3)
        .await
        .unwrap();
    let s_high = high_dev
        .sign_recovery_claim(room_tie.room_id(), gen2, 3, 50_000, true)
        .unwrap();
    let s_low = low_dev
        .sign_recovery_claim(room_tie.room_id(), gen2, 3, 50_000, true)
        .unwrap();
    send_wire(
        &mut w_low.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 3,
            is_playing: true,
            last_user_action_ms: 50_000,
            device_pk: low_dev.device_pk,
            cert: low_cert,
            sig: s_low,
        },
    )
    .await;
    send_wire(
        &mut w_high.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 3,
            is_playing: true,
            last_user_action_ms: 50_000,
            device_pk: high_dev.device_pk,
            cert: high_cert,
            sig: s_high,
        },
    )
    .await;
    let won_high = recv_until(&mut w_high.ws, |m| {
        matches!(m, WireMessage::RecoveryWon { .. })
    })
    .await;
    assert!(matches!(
        won_high,
        WireMessage::RecoveryWon {
            new_playback_epoch: 4,
            ..
        }
    ));

    handle2.shutdown().await;
}

#[tokio::test]
async fn spake2_http_pairing_full_flow_single_attempt_and_abort_rejection() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let addr = handle.addr();

    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let host_dev = DeviceIdentity::generate().unwrap();
    let join_dev = DeviceIdentity::generate().unwrap();

    // 1. Happy 2-round HTTP /v1/pair flow
    let (status, create_val) = post_pair_http(addr, &PairRequest::Create).await;
    assert_eq!(status, 200);
    let created: PairCreateResponse = serde_json::from_value(create_val).unwrap();
    assert_eq!(created.expires_in_secs, 180);

    // Join before offer returns 409 without consuming the slot's single join_attempted flag
    let (_, pre_pb) = Spake2Joiner::start(&created.code).unwrap();
    let (st_pre, _) = post_pair_http(
        addr,
        &PairRequest::Join {
            code: created.code.clone(),
            pake_msg: pre_pb,
        },
    )
    .await;
    assert_eq!(st_pre, 409);

    let (spake_a, p_a) = Spake2Initiator::start(&created.code).unwrap();
    let (st_offer, offer_val) = post_pair_http(
        addr,
        &PairRequest::Offer {
            code: created.code.clone(),
            host_token: created.host_token.clone(),
            pake_msg: p_a,
        },
    )
    .await;
    assert_eq!(st_offer, 200);
    assert!(serde_json::from_value::<PairOkResponse>(offer_val).unwrap().ok);

    let (spake_b, p_b) = Spake2Joiner::start(&created.code).unwrap();
    let (st_join, join_val) = post_pair_http(
        addr,
        &PairRequest::Join {
            code: created.code.clone(),
            pake_msg: p_b,
        },
    )
    .await;
    assert_eq!(st_join, 200);
    let joined: PairJoinResponse = serde_json::from_value(join_val).unwrap();

    let keys_b = spake_b.finish(&joined.p_a).unwrap();
    let confirm_b = compute_confirm_b(&keys_b.kcb, &keys_b.transcript);
    let (st_conf, _) = post_pair_http(
        addr,
        &PairRequest::Confirm {
            code: created.code.clone(),
            join_token: joined.join_token.clone(),
            confirm_b,
            device_pk: join_dev.device_pk,
            device_name: "Joiner Laptop".to_string(),
            device_kind: DeviceKind::Desktop,
        },
    )
    .await;
    assert_eq!(st_conf, 200);

    let (st_poll, poll_val) = post_pair_http(
        addr,
        &PairRequest::Poll {
            code: created.code.clone(),
            host_token: created.host_token.clone(),
        },
    )
    .await;
    assert_eq!(st_poll, 200);
    let polled: PairPollResponse = serde_json::from_value(poll_val).unwrap();
    assert!(polled.ready);
    let keys_a = spake_a.finish(&polled.p_b.unwrap()).unwrap();
    assert!(verify_confirm_b(
        &keys_a.kcb,
        &keys_a.transcript,
        &polled.confirm_b.unwrap()
    ));

    let cert_h = room.sign_device_cert(host_dev.device_pk, 1000).unwrap();
    let cert_j = room.sign_device_cert(join_dev.device_pk, 1000).unwrap();
    let manifest = RoomManifest::new_signed(
        &room,
        vec![
            TrustedDeviceEntry {
                device_pk: host_dev.device_pk,
                device_name: "Host".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert_h,
                added_at_ms: 1000,
            },
            TrustedDeviceEntry {
                device_pk: join_dev.device_pk,
                device_name: "Joiner Laptop".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert_j.clone(),
                added_at_ms: 1000,
            },
        ],
        1000,
    )
    .unwrap();
    let bundle = PairingBundle {
        room_secret: derive_room_secret_from_sync(sync_secret).unwrap(),
        group_key: room.initial_group_key().unwrap(),
        relay_url: handle.ws_url().to_string(),
        cert: cert_j,
        manifest,
    };
    let (nonce, bundle_ct) = bundle.seal(&keys_a.ke, &keys_a.transcript).unwrap();
    let confirm_a = compute_confirm_a(&keys_a.kca, &keys_a.transcript);

    let (st_comp, _) = post_pair_http(
        addr,
        &PairRequest::Complete {
            code: created.code.clone(),
            host_token: created.host_token.clone(),
            nonce,
            bundle_ct,
            confirm_a,
        },
    )
    .await;
    assert_eq!(st_comp, 200);

    let (st_res, res_val) = post_pair_http(
        addr,
        &PairRequest::Result {
            code: created.code.clone(),
            join_token: joined.join_token.clone(),
        },
    )
    .await;
    assert_eq!(st_res, 200);
    let res: PairResultResponse = serde_json::from_value(res_val).unwrap();
    assert!(res.ready);
    assert!(verify_confirm_a(
        &keys_b.kca,
        &keys_b.transcript,
        &res.confirm_a.unwrap()
    ));
    let opened = PairingBundle::open(
        &keys_b.ke,
        &keys_b.transcript,
        &res.nonce.unwrap(),
        &res.bundle_ct.unwrap(),
    )
    .unwrap();
    assert_eq!(*opened.room_secret, *room.room_secret());

    // Slot must be deleted immediately after Result
    let (st_after, _) = post_pair_http(
        addr,
        &PairRequest::Poll {
            code: created.code.clone(),
            host_token: created.host_token.clone(),
        },
    )
    .await;
    assert_eq!(st_after, 404);

    // 2. Wrong-code / second join attempt destroys slot (410 Gone)
    let (_, c2_val) = post_pair_http(addr, &PairRequest::Create).await;
    let c2: PairCreateResponse = serde_json::from_value(c2_val).unwrap();
    let (sa2, pa2) = Spake2Initiator::start(&c2.code).unwrap();
    let (st_o2, _) = post_pair_http(
        addr,
        &PairRequest::Offer {
            code: c2.code.clone(),
            host_token: c2.host_token.clone(),
            pake_msg: pa2,
        },
    )
    .await;
    assert_eq!(st_o2, 200);

    // Attacker sends join with wrong code's PAKE message (1st join succeeds at transport layer)
    let (sb_wrong, pb_wrong) = Spake2Joiner::start("2345-6789").unwrap();
    let (st_j_bad, j_bad_val) = post_pair_http(
        addr,
        &PairRequest::Join {
            code: c2.code.clone(),
            pake_msg: pb_wrong,
        },
    )
    .await;
    assert_eq!(st_j_bad, 200);
    let _j_bad: PairJoinResponse = serde_json::from_value(j_bad_val).unwrap();

    // 2nd join on same code must return 410 Gone and destroy slot immediately
    let (_, pb_legit) = Spake2Joiner::start(&c2.code).unwrap();
    let (st_j2, _) = post_pair_http(
        addr,
        &PairRequest::Join {
            code: c2.code.clone(),
            pake_msg: pb_legit,
        },
    )
    .await;
    assert_eq!(st_j2, 410);

    // Slot is gone even for host poll
    let (st_poll_gone, _) = post_pair_http(
        addr,
        &PairRequest::Poll {
            code: c2.code.clone(),
            host_token: c2.host_token.clone(),
        },
    )
    .await;
    assert_eq!(st_poll_gone, 404);
    drop(sa2);
    drop(sb_wrong);

    // 3. Mismatched confirm_b detected by host -> Abort destroys slot
    let (_, c3_val) = post_pair_http(addr, &PairRequest::Create).await;
    let c3: PairCreateResponse = serde_json::from_value(c3_val).unwrap();
    let (sa3, pa3) = Spake2Initiator::start(&c3.code).unwrap();
    assert_eq!(
        post_pair_http(
            addr,
            &PairRequest::Offer {
                code: c3.code.clone(),
                host_token: c3.host_token.clone(),
                pake_msg: pa3,
            }
        )
        .await
        .0,
        200
    );
    let (sb3_wrong, pb3_wrong) = Spake2Joiner::start("ZZZZ-ZZZZ").unwrap();
    let (st_j3, j3_val) = post_pair_http(
        addr,
        &PairRequest::Join {
            code: c3.code.clone(),
            pake_msg: pb3_wrong,
        },
    )
    .await;
    assert_eq!(st_j3, 200);
    let j3: PairJoinResponse = serde_json::from_value(j3_val).unwrap();
    let keys_b3 = sb3_wrong.finish(&j3.p_a).unwrap();
    let bad_confirm_b = compute_confirm_b(&keys_b3.kcb, &keys_b3.transcript);
    assert_eq!(
        post_pair_http(
            addr,
            &PairRequest::Confirm {
                code: c3.code.clone(),
                join_token: j3.join_token.clone(),
                confirm_b: bad_confirm_b,
                device_pk: join_dev.device_pk,
                device_name: "WrongCode".to_string(),
                device_kind: DeviceKind::Desktop,
            }
        )
        .await
        .0,
        200
    );
    let (_, poll3_val) = post_pair_http(
        addr,
        &PairRequest::Poll {
            code: c3.code.clone(),
            host_token: c3.host_token.clone(),
        },
    )
    .await;
    let poll3: PairPollResponse = serde_json::from_value(poll3_val).unwrap();
    let keys_a3 = sa3.finish(&poll3.p_b.unwrap()).unwrap();
    assert!(!verify_confirm_b(
        &keys_a3.kcb,
        &keys_a3.transcript,
        &poll3.confirm_b.unwrap()
    ));

    // Host aborts -> subsequent join or result is rejected
    assert_eq!(
        post_pair_http(
            addr,
            &PairRequest::Abort {
                code: c3.code.clone(),
                host_token: c3.host_token.clone(),
            }
        )
        .await
        .0,
        200
    );
    assert_eq!(
        post_pair_http(
            addr,
            &PairRequest::Result {
                code: c3.code.clone(),
                join_token: j3.join_token,
            }
        )
        .await
        .0,
        404
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn device_revocation_verifies_hash_and_sig_rotates_keys_and_resyncs_after_restart() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let dev_c = DeviceIdentity::generate().unwrap();
    let dev_d = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
    let cert_c = room.sign_device_cert(dev_c.device_pk, 100).unwrap();
    let cert_d = room.sign_device_cert(dev_d.device_pk, 100).unwrap();

    let mut manifest = RoomManifest::new_signed(
        &room,
        vec![
            TrustedDeviceEntry {
                device_pk: dev_a.device_pk,
                device_name: "A".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert_a.clone(),
                added_at_ms: 100,
            },
            TrustedDeviceEntry {
                device_pk: dev_b.device_pk,
                device_name: "B".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert_b.clone(),
                added_at_ms: 100,
            },
            TrustedDeviceEntry {
                device_pk: dev_c.device_pk,
                device_name: "C".to_string(),
                device_kind: DeviceKind::Android,
                cert: cert_c.clone(),
                added_at_ms: 100,
            },
            TrustedDeviceEntry {
                device_pk: dev_d.device_pk,
                device_name: "D".to_string(),
                device_kind: DeviceKind::Ios,
                cert: cert_d.clone(),
                added_at_ms: 100,
            },
        ],
        100,
    )
    .unwrap();

    let mut conn_a = connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A", 0)
        .await
        .unwrap();
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 0)
        .await
        .unwrap();
    let mut conn_c = connect_authed(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 0)
        .await
        .unwrap();
    // D stays offline during revocation.

    let mut manifest_for_rev = manifest.clone();
    let (revoke, new_key, wrapped_keys) = room
        .revoke_device_and_rotate(&mut manifest_for_rev, dev_c.device_pk, 2, 500)
        .unwrap();
    let manifest_blob = Bytes::from(serde_json::to_vec(&manifest_for_rev).unwrap());

    // Tamper 1: mismatched wrapped_keys (breaks wrapped_keys_hash) must be rejected without kicking C
    let mut tampered_keys = wrapped_keys.clone();
    tampered_keys.pop();
    send_wire(
        &mut conn_a.ws,
        &WireMessage::RevokeDeviceMsg {
            revoke: revoke.clone(),
            wrapped_keys: tampered_keys,
            manifest_blob: manifest_blob.clone(),
        },
    )
    .await;
    assert_no_match(&mut conn_b.ws, Duration::from_millis(120), |m| {
        matches!(m, WireMessage::RevokeDeviceMsg { .. })
    })
    .await;

    // Tamper 2: bad room_sig must be rejected without kicking C
    let mut bad_sig_revoke = revoke.clone();
    bad_sig_revoke.room_sig.0[0] ^= 0xff;
    send_wire(
        &mut conn_a.ws,
        &WireMessage::RevokeDeviceMsg {
            revoke: bad_sig_revoke,
            wrapped_keys: wrapped_keys.clone(),
            manifest_blob: manifest_blob.clone(),
        },
    )
    .await;
    assert_no_match(&mut conn_b.ws, Duration::from_millis(120), |m| {
        matches!(m, WireMessage::RevokeDeviceMsg { .. })
    })
    .await;

    // Valid RevokeDeviceMsg
    manifest = manifest_for_rev;
    send_wire(
        &mut conn_a.ws,
        &WireMessage::RevokeDeviceMsg {
            revoke: revoke.clone(),
            wrapped_keys: wrapped_keys.clone(),
            manifest_blob: manifest_blob.clone(),
        },
    )
    .await;

    // C is kicked immediately
    assert!(
        wait_for_ws_close(&mut conn_c.ws, Duration::from_secs(3)).await,
        "revoked device C must be kicked immediately"
    );
    let err_c = connect_authed(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 0)
        .await
        .err()
        .expect("revoked C reconnect must fail");
    assert_eq!(err_c.0, "revoked");

    // Online B receives RevokeDeviceMsg, verifies hash+sig, unwraps new GroupKey(epoch 2)
    let WireMessage::RevokeDeviceMsg {
        revoke: rx_rev,
        wrapped_keys: rx_wks,
        manifest_blob: rx_manifest_blob,
    } = recv_until(&mut conn_b.ws, |m| {
        matches!(m, WireMessage::RevokeDeviceMsg { .. })
    })
    .await
    else {
        unreachable!();
    };
    assert!(rx_rev.verify(&rx_wks).is_ok());
    assert_eq!(hash_wrapped_keys(&rx_wks), rx_rev.wrapped_keys_hash);
    let rx_manifest: RoomManifest = serde_json::from_slice(&rx_manifest_blob).unwrap();
    assert!(rx_manifest.verify().is_ok());
    assert_eq!(rx_manifest.min_key_epoch, 2);

    let wk_b = rx_wks
        .iter()
        .find(|w| w.recipient_device_pk == dev_b.device_pk)
        .expect("wrapped key for B");
    let unwrapped_b = unwrap_group_key(room.room_id(), rx_rev.new_key_epoch, &dev_b, wk_b).unwrap();
    assert_eq!(unwrapped_b.key_epoch, 2);
    assert_eq!(*unwrapped_b.key, *new_key.key);
    // Revoked C cannot unwrap B's WrappedGroupKey
    assert!(unwrap_group_key(room.room_id(), rx_rev.new_key_epoch, &dev_c, wk_b).is_err());

    // B opens new epoch-2 E2E message and rejects old epoch-1 message
    let env2 = make_state_envelope(&room, &new_key, &dev_a, 1, 10, 44_000);
    send_wire(&mut conn_a.ws, &WireMessage::CommandCritical(env2)).await;
    let WireMessage::CommandCritical(rx_env2) = recv_until(&mut conn_b.ws, |m| {
        matches!(m, WireMessage::CommandCritical(_))
    })
    .await
    else {
        unreachable!();
    };
    assert!(rx_env2.open(&unwrapped_b, rx_manifest.min_key_epoch).is_ok());
    let old_key = room.initial_group_key().unwrap();
    let env1 = make_state_envelope(&room, &old_key, &dev_a, 1, 11, 11_000);
    assert!(env1.open(&old_key, rx_manifest.min_key_epoch).is_err());

    // Offline D connects later and receives its WrappedGroupKey + manifest_blob in AuthOk
    let conn_d = connect_authed(handle.ws_url(), room.room_id(), &dev_d, &cert_d, "D", 0)
        .await
        .unwrap();
    let wk_d = conn_d
        .wrapped_key
        .expect("offline D must receive wrapped_key on AuthOk");
    let unwrapped_d = unwrap_group_key(room.room_id(), rx_rev.new_key_epoch, &dev_d, &wk_d).unwrap();
    assert_eq!(*unwrapped_d.key, *new_key.key);
    assert!(conn_d.manifest_blob.is_some());

    handle.shutdown().await;

    // Relay restart: gen2 has empty RAM revoked_pks until A sends SyncManifest
    let handle2 = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let mut conn_c2 = connect_authed(handle2.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 0)
        .await
        .unwrap();
    let mut conn_a2 = connect_authed(handle2.ws_url(), room.room_id(), &dev_a, &cert_a, "A", 0)
        .await
        .unwrap();

    let wrapped_keys_sig = room
        .sign_sync_wrapped_keys(manifest.manifest_seq, &wrapped_keys)
        .unwrap();
    send_wire(
        &mut conn_a2.ws,
        &WireMessage::SyncManifest {
            manifest_seq: manifest.manifest_seq,
            manifest_blob,
            wrapped_keys,
            wrapped_keys_sig: Some(wrapped_keys_sig),
            register_device: None,
        },
    )
    .await;

    assert!(
        wait_for_ws_close(&mut conn_c2.ws, Duration::from_secs(3)).await,
        "returning revoked device C must be kicked once SyncManifest re-populates revoked_pks"
    );
    let err_c2 = connect_authed(handle2.ws_url(), room.room_id(), &dev_c, &cert_c, "C", 0)
        .await
        .err()
        .expect("revoked C reconnect after SyncManifest must be rejected");
    assert_eq!(err_c2.0, "revoked");

    handle2.shutdown().await;
}

#[tokio::test]
async fn three_lane_isolation_bulk_budget_oversize_frame_room_full_and_ip_429() {
    // 1. 3-lane isolation + small room bulk budget + >64 KiB frame rejection
    let mut cfg = ephemeral_relay_config();
    cfg.room_bulk_mem_bytes = 12 * 1024;
    let handle = spawn_relay(cfg).await.unwrap();
    let sync_secret = b"spake2-http-e2e-room-secret";
    let room = RoomIdentity::from_sync_secret(sync_secret).unwrap();
    let group_key = room.initial_group_key().unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let dev_slow = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
    let cert_slow = room.sign_device_cert(dev_slow.device_pk, 100).unwrap();

    let mut conn_a = connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A", 0)
        .await
        .unwrap();
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 0)
        .await
        .unwrap();
    // dev_slow authenticates and then stops reading to create backpressure on its Bulk queue.
    let mut conn_slow = connect_authed(handle.ws_url(), room.room_id(), &dev_slow, &cert_slow, "Slow", 0)
        .await
        .unwrap();

    // Drain initial presence on B
    let _ = recv_until_timeout(&mut conn_b.ws, Duration::from_millis(200), |m| {
        matches!(m, WireMessage::RoomPresence { .. })
    })
    .await;

    // Blast 12 BulkTransfer frames (~4 KiB each > BULK_QUEUE_CAP=4 and > room_bulk_mem_bytes=12 KiB)
    for seq in 1u64..=12 {
        let bulk_payload = E2ePayload::BulkChunkMsg {
            cmd_id: [seq as u8; 16],
            chunk: noctune_connect_proto::BulkChunk {
                transfer_id: 1,
                rev: 1,
                idx: seq as u16,
                total: 12,
                data: vec![0x42u8; 3000],
            },
        };
        let env = E2eEnvelope::seal(
            room.room_id(),
            &group_key,
            dev_a.device_pk,
            0,
            seq,
            &bulk_payload,
        )
        .unwrap();
        send_wire(&mut conn_a.ws, &WireMessage::BulkTransfer(env)).await;
    }

    // Immediately send Critical and Realtime -> B must receive them promptly without Bulk blocking!
    let crit_env = E2eEnvelope::seal(
        room.room_id(),
        &group_key,
        dev_a.device_pk,
        0,
        100,
        &E2ePayload::RemoteCommand {
            cmd_id: [0x99u8; 16],
            command: noctune_connect_proto::RemotePlaybackCmd::Pause,
        },
    )
    .unwrap();
    let rt_env = make_state_envelope(&room, &group_key, &dev_a, 0, 100, 33_333);
    send_wire(&mut conn_a.ws, &WireMessage::CommandCritical(crit_env)).await;
    send_wire(&mut conn_a.ws, &WireMessage::StateRealtime(rt_env)).await;

    let rx_crit = recv_until_timeout(&mut conn_b.ws, Duration::from_secs(2), |m| {
        matches!(m, WireMessage::CommandCritical(_))
    })
    .await;
    assert!(rx_crit.is_some(), "Critical must not be blocked by Bulk");
    let rx_rt = recv_until_timeout(&mut conn_b.ws, Duration::from_secs(2), |m| {
        matches!(m, WireMessage::StateRealtime(_))
    })
    .await;
    assert!(rx_rt.is_some(), "Realtime must not be blocked by Bulk");

    // Slow consumer must NOT have been kicked by Bulk overflow and still receives Critical!
    let slow_rx_crit = recv_until_timeout(&mut conn_slow.ws, Duration::from_secs(2), |m| {
        matches!(m, WireMessage::CommandCritical(_))
    })
    .await;
    assert!(slow_rx_crit.is_some(), "Bulk overflow must not kick slow consumer");

    // > 64 KiB frame rejected and sender disconnected
    let oversized_msg = format!(r#"{{"msg":"ping","pad":"{}"}}"#, "x".repeat(65 * 1024));
    let _ = conn_a.ws.send(Message::Text(oversized_msg.into())).await;
    assert!(
        wait_for_ws_close(&mut conn_a.ws, Duration::from_secs(3)).await,
        "oversized >64 KiB frame must cause server to close connection"
    );
    handle.shutdown().await;

    // 2. >16 devices rejected with AuthError("room_full") using default max_devices_per_room=16
    let cfg_room_full = RelayConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
        max_conns_per_ip: 64,
        handshake_burst: 64,
        handshake_refill_per_sec: 64.0,
        ..RelayConfig::default()
    };
    assert_eq!(cfg_room_full.max_devices_per_room, 16);
    cfg_room_full.validate().unwrap();
    let handle_full = spawn_relay(cfg_room_full).await.unwrap();
    let room_full = RoomIdentity::generate().unwrap();
    let mut held_ws = Vec::with_capacity(16);
    for i in 0..16 {
        let dev = DeviceIdentity::generate().unwrap();
        let cert = room_full.sign_device_cert(dev.device_pk, 100).unwrap();
        let conn = connect_authed(
            handle_full.ws_url(),
            room_full.room_id(),
            &dev,
            &cert,
            &format!("Dev-{i}"),
            0,
        )
        .await
        .expect("up to 16 devices allowed");
        held_ws.push(conn);
    }
    let dev_17 = DeviceIdentity::generate().unwrap();
    let cert_17 = room_full.sign_device_cert(dev_17.device_pk, 100).unwrap();
    let err_17 = connect_authed(
        handle_full.ws_url(),
        room_full.room_id(),
        &dev_17,
        &cert_17,
        "Dev-17",
        0,
    )
    .await
    .err()
    .expect("17th device must fail");
    assert_eq!(err_17.0, "room_full");
    drop(held_ws);
    handle_full.shutdown().await;

    // 3. >32 concurrent TCP connections/IP rejected with HTTP 429 using default max_conns_per_ip=32
    let cfg_ip = RelayConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
        ..RelayConfig::default()
    };
    assert_eq!(cfg_ip.max_conns_per_ip, 32);
    let handle_ip = spawn_relay(cfg_ip).await.unwrap();
    let mut tcp_conns = Vec::with_capacity(32);
    for _ in 0..32 {
        tcp_conns.push(TcpStream::connect(handle_ip.addr()).await.unwrap());
    }
    // Give accept loop a moment to register all 32 guards
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (code_33, body_33) = http_get_raw(handle_ip.addr(), "/healthz").await;
    assert_eq!(code_33, 429);
    assert!(body_33.contains("too_many_connections"));

    // Dropping one connection frees a slot
    tcp_conns.pop();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (code_ok, _) = http_get_raw(handle_ip.addr(), "/healthz").await;
    assert_eq!(code_ok, 200);

    drop(tcp_conns);
    handle_ip.shutdown().await;
}

#[tokio::test]
async fn recovery_window_winner_drop_triggers_2s_fallback_reelection() {
    let handle = spawn_relay(ephemeral_relay_config()).await.unwrap();
    let server_gen = handle.server_generation();
    let room = RoomIdentity::generate().unwrap();
    let dev_a = DeviceIdentity::generate().unwrap();
    let dev_b = DeviceIdentity::generate().unwrap();
    let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
    let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

    let mut conn_a = connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A", 3)
        .await
        .unwrap();
    let mut conn_b = connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B", 2)
        .await
        .unwrap();

    // A has newer action -> A wins first, B is runner-up
    let sig_a = dev_a
        .sign_recovery_claim(room.room_id(), server_gen, 3, 20_000, true)
        .unwrap();
    let sig_b = dev_b
        .sign_recovery_claim(room.room_id(), server_gen, 2, 10_000, true)
        .unwrap();

    send_wire(
        &mut conn_a.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 3,
            is_playing: true,
            last_user_action_ms: 20_000,
            device_pk: dev_a.device_pk,
            cert: cert_a,
            sig: sig_a,
        },
    )
    .await;
    send_wire(
        &mut conn_b.ws,
        &WireMessage::RecoveryClaim {
            last_epoch: 2,
            is_playing: true,
            last_user_action_ms: 10_000,
            device_pk: dev_b.device_pk,
            cert: cert_b.clone(),
            sig: sig_b,
        },
    )
    .await;

    let WireMessage::RecoveryWon {
        new_playback_epoch: epoch1,
        ..
    } = recv_until(&mut conn_a.ws, |m| matches!(m, WireMessage::RecoveryWon { .. })).await
    else {
        unreachable!();
    };
    assert_eq!(epoch1, 4);

    // Winner A drops WITHOUT sending RecoveryYieldBroadcast!
    let _ = conn_a.ws.close(None).await;
    drop(conn_a);

    // Within ~2s fallback window, runner-up B must be promoted with RecoveryWon!
    let t0 = tokio::time::Instant::now();
    let WireMessage::RecoveryWon {
        new_playback_epoch: epoch2,
        ..
    } = recv_until_timeout(
        &mut conn_b.ws,
        Duration::from_secs(4),
        |m| matches!(m, WireMessage::RecoveryWon { .. }),
    )
    .await
    .expect("runner-up B must receive fallback RecoveryWon after ~2s")
    else {
        unreachable!();
    };
    assert!(epoch2 > epoch1);
    assert!(
        t0.elapsed() >= Duration::from_millis(1_500),
        "fallback fired too early: {:?}",
        t0.elapsed()
    );

    handle.shutdown().await;
}
