//! Black-box acceptance & regression test suite for `noctune-connect-proto` (§3, §8.1.1).
//!
//! Covers:
//! 1. `DeviceCert` signing, verification, and tamper rejection.
//! 2. `GroupKey` XChaCha20-Poly1305 seal/open with 88-byte AAD (all 7 AAD fields) & `min_key_epoch`.
//! 3. `RevokeDevice` + key rotation across 10 remaining devices (even & odd Y parity), `wrapped_keys_hash`,
//!    `RegisterDevice` merge into signed `RoomManifest`, and forward secrecy against revoked device.
//! 4. QR pairing URI roundtrip (256-bit `room_secret`, special chars) & malformed URI rejection.
//! 5. SPAKE2 crypto & 8-char code: `ke`/`kca`/`kcb`, `confirm_a`/`confirm_b`, `PairingBundle` AEAD,
//!    wrong-code rejection, invalid/identity SEC1 rejection, `M`/`N` validity & independence.
//! 6. `ReplayGuard`: per-`(device, lane)` monotonic `sender_seq`, cross-lane reordering, duplicate seq
//!    rejection, `seen_cmd_ids` 120s TTL & capacity eviction.
//! 7. Byzantine `PauseAndYield` / `TransferProof`: forged/missing/replayed proofs rejected, 3rd-device
//!    initiation accepted under >5 min wall-clock skew.
//! 8. `QueueManifest` (2,000 tracks) deflate + `BulkChunk` / `BulkAssembler` out-of-order reassembly,
//!    zip-bomb >4 MiB guard, `QueueDelta` by `queue_item_id` with duplicate `track_id`s, `base_rev` mismatch.
//! 9. `PlaybackClock`: `Paused`/`Buffering` `rate == 0.0`, `Playing` `speed_pitch`, `<40ms` `Noop`,
//!    `40..250ms` `Slew`, `>=250ms` `Snap`.

use std::collections::HashSet;
use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use k256::EncodedPoint;
use k256::elliptic_curve::sec1::FromEncodedPoint;
use noctune_connect_proto::*;
use sha2::{Digest, Sha256};

fn make_room_and_device(seed_tag: &str, now_ms: i64) -> (RoomIdentity, DeviceIdentity, DeviceCert) {
    let mut hasher = Sha256::new();
    hasher.update(seed_tag.as_bytes());
    let secret: [u8; 32] = hasher.finalize().into();
    let room = RoomIdentity::from_secret(secret).expect("valid room secret");
    let dev = DeviceIdentity::generate().expect("generate device identity");
    let cert = room
        .sign_device_cert(dev.device_pk, now_ms)
        .expect("sign device cert");
    (room, dev, cert)
}

fn verify_pause_and_yield_envelope(
    proof: Option<&TransferProof>,
    my_room_id: RoomId,
    my_playback_epoch: u64,
    revoked_pks: &HashSet<PubKey32>,
    replay_guard: &mut ReplayGuard,
    now_ms: i64,
) -> Result<()> {
    let proof = proof.ok_or_else(|| {
        ProtoError::Validation("PauseAndYield missing required TransferProof".to_string())
    })?;
    proof.verify(my_room_id, my_playback_epoch, revoked_pks)?;
    replay_guard.check_and_record_cmd_id(proof.cmd_id, now_ms)?;
    Ok(())
}

#[test]
fn t1_device_cert_sign_verify_and_tamper_rejection() {
    let (room, dev, cert) = make_room_and_device("t1-room", 1_700_000_000_000);
    assert_eq!(cert.room_id, room.room_id());
    assert_eq!(cert.device_pk, dev.device_pk);
    assert!(cert.verify().is_ok(), "valid DeviceCert must verify");

    // Wrong room_pk / room_id rejected
    let (other_room, _, _) = make_room_and_device("t1-other-room", 1_700_000_000_000);
    let mut wrong_room_cert = cert.clone();
    wrong_room_cert.room_id = other_room.room_id();
    assert!(
        wrong_room_cert.verify().is_err(),
        "DeviceCert with wrong room_pk must be rejected"
    );

    // Tampered device_pk rejected
    let other_dev = DeviceIdentity::generate().expect("other dev");
    let mut tampered_dev_cert = cert.clone();
    tampered_dev_cert.device_pk = other_dev.device_pk;
    assert!(
        tampered_dev_cert.verify().is_err(),
        "DeviceCert with tampered device_pk must be rejected"
    );

    // Tampered issued_at_ms rejected
    let mut tampered_ts_cert = cert.clone();
    tampered_ts_cert.issued_at_ms += 1;
    assert!(
        tampered_ts_cert.verify().is_err(),
        "DeviceCert with tampered issued_at_ms must be rejected"
    );

    // Tampered signature byte rejected
    let mut tampered_sig_cert = cert;
    tampered_sig_cert.sig.0[0] ^= 0x01;
    assert!(
        tampered_sig_cert.verify().is_err(),
        "DeviceCert with tampered sig must be rejected"
    );
}

#[test]
fn t2_group_key_88_byte_aad_all_fields_and_min_key_epoch() {
    let (room, dev, cert) = make_room_and_device("t2-room", 1_700_000_000_000);
    let gk1 = room.initial_group_key().expect("initial group key");
    assert_eq!(gk1.key_epoch, 1);

    let cmd_id = [0x42u8; 16];
    let payload = E2ePayload::RemoteCommand {
        cmd_id,
        command: RemotePlaybackCmd::Play,
    };

    let env = E2eEnvelope::seal(
        room.room_id(),
        &gk1,
        dev.device_pk,
        7,  // session_epoch
        11, // sender_seq
        &payload,
    )
    .expect("seal envelope");

    // Verify 88-byte AAD layout explicitly
    let aad = env.compute_aad();
    assert_eq!(aad.len(), 88, "AAD must be exactly 88 bytes");
    assert_eq!(&aad[0..2], &PROTO_VERSION.to_be_bytes());
    assert_eq!(&aad[2..34], &room.room_id().0);
    assert_eq!(&aad[34..38], &1u32.to_be_bytes());
    assert_eq!(&aad[38..40], &E2eMsgKind::RemoteCommand.as_u16().to_be_bytes());
    assert_eq!(&aad[40..72], &dev.device_pk.0);
    assert_eq!(&aad[72..80], &7u64.to_be_bytes());
    assert_eq!(&aad[80..88], &11u64.to_be_bytes());

    let manifest = RoomManifest::new_signed(
        &room,
        vec![TrustedDeviceEntry {
            device_pk: dev.device_pk,
            device_name: "Dev".to_string(),
            device_kind: DeviceKind::Desktop,
            cert,
            added_at_ms: 1_700_000_000_000,
        }],
        1_700_000_000_000,
    )
    .expect("signed manifest");

    // Valid open succeeds
    let opened = env
        .open(&gk1, manifest.min_key_epoch)
        .expect("valid envelope opens");
    assert_eq!(opened, payload);

    // Mutate each of the 7 AAD fields individually -> AEAD open MUST fail
    {
        let mut m = env.clone();
        m.proto_ver = PROTO_VERSION + 1;
        assert!(m.open(&gk1, 1).is_err(), "mutated proto_ver must fail");
    }
    {
        let mut m = env.clone();
        m.room_id.0[0] ^= 0xff;
        assert!(m.open(&gk1, 1).is_err(), "mutated room_id must fail");
    }
    {
        let mut m = env.clone();
        m.key_epoch += 1;
        let gk_same_bytes_diff_epoch = GroupKey::from_bytes(m.key_epoch, *gk1.key);
        assert!(
            m.open(&gk_same_bytes_diff_epoch, 1).is_err(),
            "mutated key_epoch must fail AEAD auth"
        );
    }
    {
        let mut m = env.clone();
        m.msg_kind = E2eMsgKind::StateSnapshot;
        assert!(m.open(&gk1, 1).is_err(), "mutated msg_kind must fail");
    }
    {
        let mut m = env.clone();
        m.sender_device_pk.0[31] ^= 0x01;
        assert!(
            m.open(&gk1, 1).is_err(),
            "mutated sender_device_pk must fail"
        );
    }
    {
        let mut m = env.clone();
        m.session_epoch += 1;
        assert!(m.open(&gk1, 1).is_err(), "mutated session_epoch must fail");
    }
    {
        let mut m = env.clone();
        m.sender_seq += 1;
        assert!(m.open(&gk1, 1).is_err(), "mutated sender_seq must fail");
    }

    // key_epoch < manifest.min_key_epoch rejected even with matching key material
    assert!(
        env.open(&gk1, 2).is_err(),
        "envelope with key_epoch < min_key_epoch must be rejected"
    );
}

#[test]
fn t3_revoke_device_10_devices_even_odd_parity_register_merge_and_forward_secrecy() {
    let now_ms = 1_700_000_100_000;
    let (room, revoker, revoker_cert) = make_room_and_device("t3-room", now_ms);
    let gk1 = room.initial_group_key().expect("initial group key");

    // Generate 10 remaining devices + 1 target to revoke, explicitly exercising random
    // secp256k1 scalars with BOTH even (0x02) and odd (0x03) uncompressed/compressed Y-parity.
    // Note: `SigningKey::random()` normalizes scalars to even-Y, whereas arbitrary 32-byte scalars
    // via `DeviceIdentity::from_secret_bytes` cover both even-Y and odd-Y scalars in ECDH unwrap.
    let mut remaining: Vec<(DeviceIdentity, DeviceCert)> = Vec::new();
    let mut seen_even = false;
    let mut seen_odd = false;
    for attempt in 0..256u32 {
        let mut seed_bytes = [0u8; 32];
        let mut h = Sha256::new();
        h.update(b"t3-device-scalar");
        h.update(attempt.to_be_bytes());
        seed_bytes.copy_from_slice(&h.finalize());
        let Ok(sk) = k256::SecretKey::from_slice(&seed_bytes) else {
            continue;
        };
        let is_odd = sk.public_key().to_sec1_bytes()[0] == 0x03;
        let dev = DeviceIdentity::from_secret_bytes(seed_bytes).expect("from_secret_bytes");
        if remaining.len() < 10 {
            let cert = room.sign_device_cert(dev.device_pk, now_ms).expect("cert");
            seen_even |= !is_odd;
            seen_odd |= is_odd;
            remaining.push((dev, cert));
        } else if (!seen_even && !is_odd) || (!seen_odd && is_odd) {
            let cert = room.sign_device_cert(dev.device_pk, now_ms).expect("cert");
            remaining[9] = (dev, cert);
            seen_even |= !is_odd;
            seen_odd |= is_odd;
        }
        if remaining.len() == 10 && seen_even && seen_odd {
            break;
        }
    }
    assert!(seen_even && seen_odd, "must cover both even & odd Y parity");
    assert_eq!(remaining.len(), 10);

    let target_revoked = DeviceIdentity::generate().expect("target dev");
    let target_cert = room
        .sign_device_cert(target_revoked.device_pk, now_ms)
        .expect("target cert");

    // Start manifest with revoker + target, then fold RegisterDevice for the 10 remaining devices
    let mut manifest = RoomManifest::new_signed(
        &room,
        vec![
            TrustedDeviceEntry {
                device_pk: revoker.device_pk,
                device_name: "Revoker".to_string(),
                device_kind: DeviceKind::Desktop,
                cert: revoker_cert,
                added_at_ms: now_ms,
            },
            TrustedDeviceEntry {
                device_pk: target_revoked.device_pk,
                device_name: "Target".to_string(),
                device_kind: DeviceKind::Android,
                cert: target_cert,
                added_at_ms: now_ms,
            },
        ],
        now_ms,
    )
    .expect("initial signed manifest");

    for (idx, (dev, cert)) in remaining.iter().enumerate() {
        let reg = room
            .sign_register_device(dev.device_pk, cert.clone(), now_ms + idx as i64)
            .expect("sign RegisterDevice");
        assert!(reg.verify().is_ok(), "RegisterDevice signature valid");
        let changed = manifest
            .fold_register_device(
                &room,
                &reg,
                format!("Remaining-{idx}"),
                if idx % 2 == 0 {
                    DeviceKind::Desktop
                } else {
                    DeviceKind::Ios
                },
                now_ms + idx as i64,
            )
            .expect("merge RegisterDevice into RoomManifest");
        assert!(changed);
    }
    assert!(manifest.verify().is_ok());
    assert_eq!(manifest.trusted_devices.len(), 12); // revoker + target + 10 remaining

    // Revoke target_revoked and rotate GroupKey to epoch 2 for the 11 remaining devices (incl. revoker)
    let (revoke_msg, gk2, wrapped_keys) = room
        .revoke_device_and_rotate(&mut manifest, target_revoked.device_pk, 2, now_ms + 5000)
        .expect("revoke and rotate");
    assert_eq!(gk2.key_epoch, 2);
    assert!(manifest.verify().is_ok());
    assert!(manifest.is_revoked(&target_revoked.device_pk));
    assert_eq!(manifest.min_key_epoch, 2);
    assert_eq!(wrapped_keys.len(), 11);
    assert!(revoke_msg.verify(&wrapped_keys).is_ok());

    // Tampering wrapped_keys_hash or wrapped_keys payload must be rejected
    let mut tampered_revoke = revoke_msg.clone();
    tampered_revoke.wrapped_keys_hash[0] ^= 0x80;
    assert!(
        tampered_revoke.verify(&wrapped_keys).is_err(),
        "tampered wrapped_keys_hash must be rejected"
    );
    let mut tampered_list = wrapped_keys.clone();
    tampered_list[0].ciphertext[0] ^= 0x01;
    assert!(
        revoke_msg.verify(&tampered_list).is_err(),
        "tampered wrapped_keys payload must fail wrapped_keys_hash check"
    );

    // All 10 remaining devices unwrap the exact same GroupKey(epoch=2)
    for (idx, (dev, _)) in remaining.iter().enumerate() {
        let wrapped = wrapped_keys
            .iter()
            .find(|w| w.recipient_device_pk == dev.device_pk)
            .unwrap_or_else(|| panic!("missing wrapped key for device {idx}"));
        let unwrapped = unwrap_group_key(room.room_id(), 2, dev, wrapped)
            .unwrap_or_else(|e| panic!("device {idx} failed unwrap: {e}"));
        assert_eq!(unwrapped.key_epoch, 2);
        assert_eq!(*unwrapped.key, *gk2.key);
    }

    // Revoked device has NO wrapped key and cannot unwrap any other device's wrapped key or epoch 2 envelope
    assert!(
        !wrapped_keys
            .iter()
            .any(|w| w.recipient_device_pk == target_revoked.device_pk),
        "revoked device must not receive wrapped key"
    );
    for w in &wrapped_keys {
        assert!(
            unwrap_group_key(room.room_id(), 2, &target_revoked, w).is_err(),
            "revoked device must fail to unwrap another device's key"
        );
    }

    let secret_payload = E2ePayload::RemoteCommand {
        cmd_id: [0x99u8; 16],
        command: RemotePlaybackCmd::Pause,
    };
    let env_epoch2 = E2eEnvelope::seal(
        room.room_id(),
        &gk2,
        revoker.device_pk,
        1,
        1,
        &secret_payload,
    )
    .expect("seal epoch 2");
    assert!(
        env_epoch2.open(&gk1, manifest.min_key_epoch).is_err(),
        "old GroupKey(1) must fail to decrypt epoch 2 envelope"
    );
}

#[test]
fn t4_qr_pairing_uri_roundtrip_and_malformed_rejection() {
    let secret = [0xA5u8; 32];
    let relay_url = "wss://relay.example.com:8443/connect/v2?token=a&b=1";
    let device_name = "Студия ПК #1 & Bass (🏠)?=+%";

    let uri = encode_connect_pairing_uri(&secret, relay_url, device_name);
    assert!(uri.starts_with("noctune-connect://v2/pair?"));

    let parsed = parse_connect_pairing_uri(&uri).expect("valid pairing URI parses");
    assert_eq!(*parsed.room_secret, secret);
    assert_eq!(parsed.relay_url, relay_url);
    assert_eq!(parsed.host_name, device_name);

    let malformed_cases = [
        "",
        "http://v2/pair?r=AAAA&relay=wss://x.com",
        "noctune-connect://v1/pair?r=AAAA&relay=wss://x.com",
        "noctune-connect://v2/other?r=AAAA&relay=wss://x.com",
        "noctune-connect://v2/pair?relay=wss://x.com",
        "noctune-connect://v2/pair?r=short&relay=wss://x.com",
        "noctune-connect://v2/pair?r=!!!invalid!!!&relay=wss://x.com",
        "noctune-connect://v2/pair?r=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "noctune-connect://v2/pair?r=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&relay=ftp://bad.host",
    ];
    for bad in malformed_cases {
        assert!(
            parse_connect_pairing_uri(bad).is_none(),
            "malformed URI must be rejected: {bad:?}"
        );
    }
}

#[test]
fn t5_spake2_crypto_and_8_char_code_roundtrip_and_rejections() {
    // 1. Validate M and N constants: compressed SEC1 (33B), try-and-increment, non-identity, distinct, != G
    assert_eq!(SPAKE2_M_COMPRESSED.len(), 33);
    assert_eq!(SPAKE2_N_COMPRESSED.len(), 33);
    assert_ne!(SPAKE2_M_COMPRESSED, SPAKE2_N_COMPRESSED);
    assert_eq!(
        derive_spake2_generator(spake2::SPAKE2_M_SEED).expect("derive M"),
        SPAKE2_M_COMPRESSED
    );
    assert_eq!(
        derive_spake2_generator(spake2::SPAKE2_N_SEED).expect("derive N"),
        SPAKE2_N_COMPRESSED
    );
    let m_pt = validate_sec1_compressed_point(&SPAKE2_M_COMPRESSED).expect("M valid");
    let n_pt = validate_sec1_compressed_point(&SPAKE2_N_COMPRESSED).expect("N valid");
    assert_ne!(m_pt, n_pt);
    assert_ne!(m_pt, k256::ProjectivePoint::GENERATOR);
    assert_ne!(n_pt, k256::ProjectivePoint::GENERATOR);

    // 2. Code format & normalization
    let code = generate_spake2_code();
    let normalized = normalize_spake2_code(&code).expect("valid generated code");
    assert_eq!(normalized.len(), 8);
    for ch in normalized.bytes() {
        assert!(
            SPAKE2_ALPHABET.contains(&ch),
            "unexpected char {} in SPAKE2 code",
            ch as char
        );
    }
    let formatted_lower = format!("{}-{}", normalized[..4].to_lowercase(), &normalized[4..]);
    assert_eq!(
        normalize_spake2_code(&formatted_lower).expect("normalized"),
        normalized
    );

    // 3. Full SPAKE2 handshake & PairingBundle AEAD roundtrip
    let (host, p_a) = Spake2Initiator::start(&code).expect("initiator start");
    let (joiner, p_b) = Spake2Joiner::start(&normalized).expect("joiner start");

    let host_keys = host.finish(&p_b).expect("host finish");
    let joiner_keys = joiner.finish(&p_a).expect("joiner finish");
    assert_eq!(*host_keys.ke, *joiner_keys.ke);
    assert_eq!(*host_keys.kca, *joiner_keys.kca);
    assert_eq!(*host_keys.kcb, *joiner_keys.kcb);
    assert_eq!(host_keys.transcript, joiner_keys.transcript);

    let confirm_b = compute_confirm_b(&joiner_keys.kcb, &joiner_keys.transcript);
    assert!(verify_confirm_b(
        &host_keys.kcb,
        &host_keys.transcript,
        &confirm_b
    ));

    let (room, dev, cert) = make_room_and_device("t5-room", 1_700_000_200_000);
    let gk1 = room.initial_group_key().expect("initial gk");
    let manifest = RoomManifest::new_signed(
        &room,
        vec![TrustedDeviceEntry {
            device_pk: dev.device_pk,
            device_name: "Joiner".to_string(),
            device_kind: DeviceKind::Desktop,
            cert: cert.clone(),
            added_at_ms: 1_700_000_200_000,
        }],
        1_700_000_200_000,
    )
    .expect("manifest");

    let bundle = PairingBundle {
        room_secret: zeroize::Zeroizing::new(*room.room_secret()),
        group_key: gk1,
        relay_url: "wss://relay.noctune.test/v1/ws".to_string(),
        cert,
        manifest,
    };

    let (nonce, bundle_ct) = bundle
        .seal(&host_keys.ke, &host_keys.transcript)
        .expect("seal pairing bundle");
    let confirm_a = compute_confirm_a(&host_keys.kca, &host_keys.transcript);

    assert!(verify_confirm_a(
        &joiner_keys.kca,
        &joiner_keys.transcript,
        &confirm_a
    ));
    let opened_bundle = PairingBundle::open(&joiner_keys.ke, &joiner_keys.transcript, &nonce, &bundle_ct)
        .expect("open pairing bundle");
    assert_eq!(*opened_bundle.room_secret, *bundle.room_secret);
    assert_eq!(*opened_bundle.group_key.key, *bundle.group_key.key);
    assert_eq!(opened_bundle.relay_url, bundle.relay_url);
    assert_eq!(opened_bundle.cert, bundle.cert);

    // 4. Wrong code fails confirm_b and PairingBundle decryption
    let wrong_code = if let Some(rest) = normalized.strip_prefix('2') {
        format!("3{rest}")
    } else {
        format!("2{}", &normalized[1..])
    };
    let (host_wrong, pw_a) = Spake2Initiator::start(&code).expect("host");
    let (joiner_wrong, pw_b) = Spake2Joiner::start(&wrong_code).expect("joiner");
    let host_wrong_keys = host_wrong.finish(&pw_b).expect("host finish");
    let joiner_wrong_keys = joiner_wrong.finish(&pw_a).expect("joiner finish");
    let bad_confirm_b = compute_confirm_b(&joiner_wrong_keys.kcb, &joiner_wrong_keys.transcript);
    assert!(
        !verify_confirm_b(
            &host_wrong_keys.kcb,
            &host_wrong_keys.transcript,
            &bad_confirm_b
        ),
        "wrong code must fail confirm_b verification"
    );
    let (w_nonce, w_ct) = bundle
        .seal(&host_wrong_keys.ke, &host_wrong_keys.transcript)
        .expect("seal bundle");
    assert!(
        PairingBundle::open(
            &joiner_wrong_keys.ke,
            &joiner_wrong_keys.transcript,
            &w_nonce,
            &w_ct
        )
        .is_err(),
        "wrong code must fail PairingBundle AEAD open"
    );

    // 5. Invalid & identity SEC1 points rejected
    assert!(validate_sec1_compressed_point(&[0u8; 33]).is_err());
    assert!(validate_sec1_compressed_point(&[0x04; 33]).is_err());
    let mut off_curve = [0u8; 33];
    off_curve[0] = 0x02;
    for x_byte in 1u8..=255 {
        off_curve[32] = x_byte;
        let ep = EncodedPoint::from_bytes(off_curve).expect("33 bytes");
        if !bool::from(k256::ProjectivePoint::from_encoded_point(&ep).is_some()) {
            break;
        }
    }
    assert!(
        validate_sec1_compressed_point(&off_curve).is_err(),
        "off-curve SEC1 point must be rejected"
    );
    let (host_pts, _) = Spake2Initiator::start(&code).expect("host");
    let (joiner_pts, _) = Spake2Joiner::start(&normalized).expect("joiner");
    assert!(
        host_pts.finish(&off_curve).is_err(),
        "initiator must reject off-curve peer SEC1 point"
    );
    assert!(
        joiner_pts.finish(&[0u8; 33]).is_err(),
        "joiner must reject identity/zero peer SEC1 point"
    );
}

#[test]
fn t6_replay_guard_per_lane_reordering_ttl_and_capacity() {
    let dev_a = DeviceIdentity::generate().expect("dev_a").device_pk;
    let dev_b = DeviceIdentity::generate().expect("dev_b").device_pk;
    let mut guard = ReplayGuard::new();
    let t0 = 1_700_000_000_000i64;

    // Critical seq=10 arrives first
    let cmd1 = [1u8; 16];
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, 10, cmd1, t0)
            .is_ok()
    );

    // Cross-lane reordering: Bulk seq=3 arriving AFTER Critical seq=10 MUST succeed
    let cmd2 = [2u8; 16];
    assert!(
        guard
            .check_and_record(dev_a, Lane::Bulk, 3, cmd2, t0 + 10)
            .is_ok(),
        "Bulk lane with lower seq than Critical lane must succeed"
    );

    // Realtime seq=1 arriving after Critical=10 & Bulk=3 succeeds
    let cmd3 = [3u8; 16];
    assert!(
        guard
            .check_and_record(dev_a, Lane::Realtime, 1, cmd3, t0 + 20)
            .is_ok()
    );

    // Different device starts independently
    let cmd4 = [4u8; 16];
    assert!(
        guard
            .check_and_record(dev_b, Lane::Critical, 1, cmd4, t0 + 30)
            .is_ok()
    );

    // Replay same (device, lane, seq) rejected
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, 10, [5u8; 16], t0 + 40)
            .is_err(),
        "duplicate seq on same (device, lane) must be rejected"
    );
    // Lower seq on same (device, lane) rejected
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, 9, [6u8; 16], t0 + 50)
            .is_err(),
        "lower seq on same (device, lane) must be rejected"
    );

    // Duplicate cmd_id within 120s TTL rejected even with higher seq
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, 11, cmd1, t0 + SEEN_CMD_TTL_MS - 1)
            .is_err(),
        "duplicate cmd_id within 120s TTL must be rejected"
    );

    // After 120s TTL expires, cmd_id is evicted and accepted with fresh higher seq
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, 12, cmd1, t0 + SEEN_CMD_TTL_MS + 1)
            .is_ok(),
        "cmd_id past 120s TTL must be evicted"
    );

    // Capacity eviction: inserting SEEN_CMD_MAX_ENTRIES + 10 unique cmd_ids evicts oldest
    let mut seq = 100u64;
    let t_cap = t0 + SEEN_CMD_TTL_MS + 1000;
    let first_evictable_cmd = [0xEEu8; 16];
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, seq, first_evictable_cmd, t_cap)
            .is_ok()
    );
    for i in 0..(SEEN_CMD_MAX_ENTRIES + 10) {
        seq += 1;
        let mut cid = [0u8; 16];
        cid[..8].copy_from_slice(&(i as u64 + 1).to_be_bytes());
        cid[8] = 0x77;
        assert!(
            guard
                .check_and_record(dev_a, Lane::Critical, seq, cid, t_cap + 1)
                .is_ok()
        );
    }
    seq += 1;
    assert!(
        guard
            .check_and_record(dev_a, Lane::Critical, seq, first_evictable_cmd, t_cap + 2)
            .is_ok(),
        "oldest cmd_id beyond SEEN_CMD_MAX_ENTRIES capacity should have been evicted"
    );
}

#[test]
fn t7_byzantine_pause_and_yield_proof_verification() {
    let now_ms = 1_700_000_300_000i64;
    let (room, dev_a, _cert_a) = make_room_and_device("t7-room", now_ms);
    let dev_b = DeviceIdentity::generate().expect("dev_b");
    let cert_b = room.sign_device_cert(dev_b.device_pk, now_ms).expect("cert B");
    let dev_c = DeviceIdentity::generate().expect("dev_c");
    let cert_c = room.sign_device_cert(dev_c.device_pk, now_ms).expect("cert C");
    let dev_revoked_signer = DeviceIdentity::generate().expect("dev_rev_signer");
    let cert_rev_signer = room
        .sign_device_cert(dev_revoked_signer.device_pk, now_ms)
        .expect("cert revoked signer");
    let dev_revoked_target = DeviceIdentity::generate().expect("dev_rev_target");

    let mut revoked = HashSet::new();
    revoked.insert(dev_revoked_signer.device_pk);
    revoked.insert(dev_revoked_target.device_pk);

    let my_playback_epoch = 5u64;
    let mut guard = ReplayGuard::new();

    // 1. Valid 3rd-device initiation: C signs transfer A -> B, even with >5 min clock skew (+2 hours)
    let proof_c_to_b = dev_c
        .sign_transfer_proof_with_ts(
            cert_c.clone(),
            dev_b.device_pk,
            [0x11u8; 16],
            6,
            now_ms + 7_200_000,
            false,
        )
        .expect("sign 3rd-device proof");
    assert!(
        verify_pause_and_yield_envelope(
            Some(&proof_c_to_b),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_ok(),
        "valid 3rd-device TransferProof under clock skew must be accepted"
    );

    // Replaying the exact same TransferProof cmd_id must fail
    assert!(
        verify_pause_and_yield_envelope(
            Some(&proof_c_to_b),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms + 1000,
        )
        .is_err(),
        "replayed TransferProof cmd_id must be rejected"
    );

    // 2. Missing proof rejected
    assert!(
        verify_pause_and_yield_envelope(
            None,
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_err(),
        "PauseAndYield without TransferProof must be rejected"
    );

    // 3. Wrong room_pk rejected
    let (other_room, _, _) = make_room_and_device("t7-other", now_ms);
    let cert_b_other = other_room
        .sign_device_cert(dev_b.device_pk, now_ms)
        .expect("cert b other");
    let wrong_room_proof = dev_b
        .sign_transfer_proof(
            other_room.room_id(),
            cert_b_other,
            dev_b.device_pk,
            [0x12u8; 16],
            6,
            false,
        )
        .expect("sign");
    assert!(
        verify_pause_and_yield_envelope(
            Some(&wrong_room_proof),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_err(),
        "wrong room_pk proof must be rejected"
    );

    // 4. Revoked signer_device_pk rejected
    let revoked_signer_proof = dev_revoked_signer
        .sign_transfer_proof(
            room.room_id(),
            cert_rev_signer,
            dev_b.device_pk,
            [0x13u8; 16],
            6,
            false,
        )
        .expect("sign");
    assert!(
        verify_pause_and_yield_envelope(
            Some(&revoked_signer_proof),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_err(),
        "revoked signer_device_pk must be rejected"
    );

    // 5. Revoked target_device_pk rejected
    let revoked_target_proof = dev_c
        .sign_transfer_proof(
            room.room_id(),
            cert_c,
            dev_revoked_target.device_pk,
            [0x14u8; 16],
            6,
            false,
        )
        .expect("sign");
    assert!(
        verify_pause_and_yield_envelope(
            Some(&revoked_target_proof),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_err(),
        "revoked target_device_pk must be rejected"
    );

    // 6. Stale expected_playback_epoch rejected
    let stale_epoch_proof = dev_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b.clone(),
            dev_b.device_pk,
            [0x15u8; 16],
            my_playback_epoch,
            false,
        )
        .expect("sign");
    assert!(
        verify_pause_and_yield_envelope(
            Some(&stale_epoch_proof),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_err(),
        "stale expected_playback_epoch must be rejected"
    );

    // 7. Invalid signer_sig rejected (and mutated target rejected)
    let mut bad_sig_proof = dev_b
        .sign_transfer_proof(
            room.room_id(),
            cert_b,
            dev_b.device_pk,
            [0x16u8; 16],
            6,
            false,
        )
        .expect("sign");
    bad_sig_proof.signer_sig.0[0] ^= 0xff;
    assert!(
        verify_pause_and_yield_envelope(
            Some(&bad_sig_proof),
            room.room_id(),
            my_playback_epoch,
            &revoked,
            &mut guard,
            now_ms,
        )
        .is_err(),
        "invalid signer_sig must be rejected"
    );
    let _ = dev_a;
}

#[test]
fn t8_queue_manifest_2000_tracks_chunking_zip_bomb_and_deltas() {
    // 1. 2,000-track manifest deflate + chunking + out-of-order reassembly
    let items: Vec<QueueItemRef> = (1..=2000u64)
        .map(|i| QueueItemRef {
            queue_item_id: 10_000 + i,
            track_id: format!("track_long_identifier_for_compression_test_{i:05}"),
        })
        .collect();
    let shuffle_order: Vec<u64> = items.iter().rev().map(|x| x.queue_item_id).collect();
    let manifest = QueueManifest {
        queue_rev: 42,
        items,
        active_item_id: Some(10_500),
        shuffle_order: Some(shuffle_order),
        repeat: RepeatModeWire::Playlist,
        context: PlaybackContext::MyWave {
            wave_session_id: Some("wave-sess-123".to_string()),
            seeds: vec!["user:onyourwave".to_string(), "mood:calm".to_string()],
            mood_level: 3,
            energy_level: 4,
            filters: WaveFiltersSnapshot {
                incognito: false,
                ai_reduced: false,
                allow_explicit: true,
                child_safe: false,
                title: "Моя волна".to_string(),
            },
        },
        ai_injected_ids: vec!["track_ai_1".to_string()],
    };

    let compressed = encode_manifest_compressed(&manifest).expect("compress 2000-track manifest");
    let decoded = decode_manifest_compressed(&compressed).expect("decode 2000-track manifest");
    assert_eq!(decoded, manifest);

    // Split into BulkChunks (>40 KiB payload exercises multi-chunk splitting) and feed out-of-order
    let large_payload: Vec<u8> = if compressed.len() > BULK_COMPRESS_THRESHOLD_BYTES {
        compressed
    } else {
        vec![0xABu8; 90 * 1024]
    };
    let chunks =
        split_into_bulk_chunks(777, manifest.queue_rev, &large_payload).expect("split chunks");
    assert!(chunks.len() >= 2, "must split into multiple <=32 KiB chunks");
    for ch in &chunks {
        assert!(ch.data.len() <= CHUNK_DATA_MAX);
    }

    let mut assembler = BulkAssembler::new();
    let mut assembled = None;
    for (step, ch) in chunks.into_iter().rev().enumerate() {
        if let Some(done) = assembler
            .push(ch, 1_700_000_000_000 + step as i64)
            .expect("push chunk")
        {
            assembled = Some(done);
        }
    }
    let (reassembled_rev, assembled_bytes) =
        assembled.expect("BulkAssembler must finish after all out-of-order chunks arrive");
    assert_eq!(reassembled_rev, manifest.queue_rev);
    assert_eq!(assembled_bytes, large_payload);

    // 2. Zip-bomb guard (> 4 MiB decompressed)
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    let zeros = vec![0u8; MAX_DECOMPRESSED_BYTES + 4096];
    enc.write_all(&zeros).expect("write zeros");
    let bomb = enc.finish().expect("finish bomb");
    assert!(
        bomb.len() < 64 * 1024,
        "zip bomb compresses small on wire ({} bytes)",
        bomb.len()
    );
    assert!(
        matches!(
            decode_manifest_compressed(&bomb),
            Err(ProtoError::PayloadTooLarge { .. })
        ),
        "zip-bomb exceeding MAX_DECOMPRESSED_BYTES (4 MiB) must be rejected"
    );

    // 3. QueueDelta by queue_item_id preserving duplicate track_ids + Shuffle/Repeat + base_rev mismatch
    let mut q = QueueManifest {
        queue_rev: 1,
        items: vec![
            QueueItemRef {
                queue_item_id: 101,
                track_id: "dup-track".to_string(),
            },
            QueueItemRef {
                queue_item_id: 102,
                track_id: "dup-track".to_string(),
            },
            QueueItemRef {
                queue_item_id: 103,
                track_id: "other-track".to_string(),
            },
        ],
        active_item_id: Some(101),
        shuffle_order: Some(vec![102, 101, 103]),
        repeat: RepeatModeWire::None,
        context: PlaybackContext::Liked,
        ai_injected_ids: Vec::new(),
    };

    // InsertAfter
    q.apply_delta(&QueueDelta {
        base_rev: 1,
        new_rev: 2,
        active_item_id: Some(101),
        op: QueueDeltaOp::InsertAfter {
            after_item_id: Some(101),
            items: vec![QueueItemRef {
                queue_item_id: 104,
                track_id: "dup-track".to_string(),
            }],
        },
    })
    .expect("InsertAfter succeeds");
    assert_eq!(
        q.items.iter().map(|i| i.queue_item_id).collect::<Vec<_>>(),
        vec![101, 104, 102, 103]
    );

    // MoveAfter (move 103 after 101)
    q.apply_delta(&QueueDelta {
        base_rev: 2,
        new_rev: 3,
        active_item_id: Some(101),
        op: QueueDeltaOp::MoveAfter {
            item_id: 103,
            after_item_id: Some(101),
        },
    })
    .expect("MoveAfter succeeds");
    assert_eq!(
        q.items.iter().map(|i| i.queue_item_id).collect::<Vec<_>>(),
        vec![101, 103, 104, 102]
    );

    // Remove only 102 (one of the duplicate "dup-track" entries); 101 & 104 stay
    q.apply_delta(&QueueDelta {
        base_rev: 3,
        new_rev: 4,
        active_item_id: Some(101),
        op: QueueDeltaOp::Remove {
            item_ids: vec![102],
        },
    })
    .expect("Remove succeeds");
    assert_eq!(
        q.items.iter().map(|i| i.queue_item_id).collect::<Vec<_>>(),
        vec![101, 103, 104]
    );

    // SetRepeat & SetShuffleOrder
    q.apply_delta(&QueueDelta {
        base_rev: 4,
        new_rev: 5,
        active_item_id: Some(101),
        op: QueueDeltaOp::SetRepeat {
            repeat: RepeatModeWire::Track,
        },
    })
    .expect("SetRepeat");
    assert_eq!(q.repeat, RepeatModeWire::Track);

    q.apply_delta(&QueueDelta {
        base_rev: 5,
        new_rev: 6,
        active_item_id: Some(101),
        op: QueueDeltaOp::SetShuffleOrder {
            shuffle_order: Some(vec![104, 103, 101]),
        },
    })
    .expect("SetShuffleOrder");
    assert_eq!(q.shuffle_order, Some(vec![104, 103, 101]));

    // base_rev mismatch must fail cleanly with QueueRevisionMismatch
    let err = q
        .apply_delta(&QueueDelta {
            base_rev: 99,
            new_rev: 100,
            active_item_id: Some(101),
            op: QueueDeltaOp::SetActive {
                active_item_id: Some(104),
            },
        })
        .expect_err("base_rev mismatch must fail");
    assert!(matches!(err, ProtoError::QueueRevisionMismatch { .. }));
}

#[test]
fn t9_playback_clock_rates_slew_snap_and_noop() {
    // Paused & Buffering enforce rate == 0.0
    let paused = PlaybackClock::new(12_000, 1_000_000, 1.5, ClockState::Paused);
    assert_eq!(paused.rate, 0.0, "Paused clock must force rate == 0.0");
    assert_eq!(paused.project_pos_ms(1_010_000), 12_000);

    let buffering = PlaybackClock::new(15_000, 1_000_000, 1.25, ClockState::Buffering);
    assert_eq!(buffering.rate, 0.0, "Buffering clock must force rate == 0.0");
    assert_eq!(buffering.project_pos_ms(1_020_000), 15_000);

    // Playing uses speed_pitch
    let playing = PlaybackClock::new(10_000, 1_000_000, 1.25, ClockState::Playing);
    assert!((playing.rate - 1.25).abs() < f32::EPSILON);
    assert_eq!(playing.project_pos_ms(1_004_000), 15_000);

    // Drift thresholds: <40ms -> Noop, 40..250ms -> Slew, >=250ms -> Snap
    let base = PlaybackClock::new(10_000, 1_000_000, 1.0, ClockState::Playing);
    let target_at_1001 = base.project_pos_ms(1_001_000); // 11_000

    assert_eq!(
        base.sync_action(target_at_1001 + 39, 1_001_000),
        ClockSyncAction::Noop
    );
    assert_eq!(
        base.sync_action(target_at_1001 - 39, 1_001_000),
        ClockSyncAction::Noop
    );

    match base.sync_action(target_at_1001 - 100, 1_001_000) {
        ClockSyncAction::Slew { rate_factor } => {
            assert!(rate_factor > 1.0, "behind target must speed up slightly");
        }
        other => panic!("expected Slew for 100ms drift, got {other:?}"),
    }
    match base.sync_action(target_at_1001 + 249, 1_001_000) {
        ClockSyncAction::Slew { rate_factor } => {
            assert!(rate_factor < 1.0, "ahead of target must slow down slightly");
        }
        other => panic!("expected Slew for -249ms drift, got {other:?}"),
    }

    assert_eq!(
        base.sync_action(target_at_1001 - 250, 1_001_000),
        ClockSyncAction::Snap {
            target_pos_ms: target_at_1001
        }
    );
    assert_eq!(
        base.sync_action(target_at_1001 + 500, 1_001_000),
        ClockSyncAction::Snap {
            target_pos_ms: target_at_1001
        }
    );
}

#[test]
fn t10_device_kind_speaker_and_v087_backward_forward_compatibility() {
    // 1. DeviceKind::Speaker wire serialization, tag byte, and Russian label
    assert_eq!(
        serde_json::to_string(&DeviceKind::Speaker).expect("serialize Speaker"),
        r#""speaker""#
    );
    assert_eq!(
        serde_json::from_str::<DeviceKind>(r#""speaker""#).expect("deserialize Speaker"),
        DeviceKind::Speaker
    );
    assert_eq!(DeviceKind::Speaker.as_tag_byte(), 5);
    assert_eq!(DeviceKind::Speaker.label_ru(), "Колонка");

    // 2. Exact v0.8.7-beta variant preservation (JSON + tag bytes 1, 2, 3, 4, 0)
    let legacy_variants = [
        (DeviceKind::Desktop, r#""desktop""#, 1u8, "ПК"),
        (DeviceKind::Android, r#""android""#, 2u8, "Android"),
        (DeviceKind::Ios, r#""ios""#, 3u8, "iPhone / iPad"),
        (DeviceKind::Web, r#""web""#, 4u8, "Веб"),
        (DeviceKind::Unknown, r#""unknown""#, 0u8, "Устройство"),
    ];
    for (kind, expected_json, expected_tag, expected_label) in legacy_variants {
        assert_eq!(serde_json::to_string(&kind).expect("serialize"), expected_json);
        assert_eq!(
            serde_json::from_str::<DeviceKind>(expected_json).expect("deserialize"),
            kind
        );
        assert_eq!(kind.as_tag_byte(), expected_tag);
        assert_eq!(kind.label_ru(), expected_label);
    }

    // 3. RoomManifest signing & verification works with both legacy and Speaker entries
    let now_ms = 1_700_000_500_000i64;
    let (room, dev, cert) = make_room_and_device("t10-room", now_ms);
    let manifest = RoomManifest::new_signed(
        &room,
        vec![TrustedDeviceEntry {
            device_pk: dev.device_pk,
            device_name: "Living Room Speaker".to_string(),
            device_kind: DeviceKind::Speaker,
            cert: cert.clone(),
            added_at_ms: now_ms,
        }],
        now_ms,
    )
    .expect("sign manifest with Speaker");
    assert!(manifest.verify().is_ok());

    // 4. Forward compatibility: unknown future device_kind strings deserialize to DeviceKind::Unknown
    // across all wire & pairing structs, while "speaker" roundtrips cleanly as DeviceKind::Speaker.
    let room_dev = RoomDeviceInfo {
        device_pk: dev.device_pk,
        device_id: dev.device_id.clone(),
        device_name: "Speaker".to_string(),
        device_kind: DeviceKind::Speaker,
        capabilities: DeviceCapabilities::default(),
        is_sleeping: false,
        volume: 0.7,
        muted: false,
        connected_at_ms: now_ms,
        yt_gateway: None,
    };
    let mut room_dev_val = serde_json::to_value(&room_dev).expect("to_value RoomDeviceInfo");
    assert_eq!(room_dev_val["device_kind"], "speaker");
    assert_eq!(
        serde_json::from_value::<RoomDeviceInfo>(room_dev_val.clone())
            .expect("roundtrip Speaker RoomDeviceInfo")
            .device_kind,
        DeviceKind::Speaker
    );
    room_dev_val["device_kind"] = serde_json::json!("car_audio");
    let room_dev_future: RoomDeviceInfo =
        serde_json::from_value(room_dev_val.clone()).expect("future RoomDeviceInfo");
    assert_eq!(room_dev_future.device_kind, DeviceKind::Unknown);

    // TrustedDeviceEntry
    let trusted = TrustedDeviceEntry {
        device_pk: dev.device_pk,
        device_name: "Kitchen".to_string(),
        device_kind: DeviceKind::Speaker,
        cert: cert.clone(),
        added_at_ms: now_ms,
    };
    let mut trusted_val = serde_json::to_value(&trusted).expect("to_value TrustedDeviceEntry");
    assert_eq!(trusted_val["device_kind"], "speaker");
    trusted_val["device_kind"] = serde_json::json!("smart_tv");
    let trusted_future: TrustedDeviceEntry =
        serde_json::from_value(trusted_val).expect("future TrustedDeviceEntry");
    assert_eq!(trusted_future.device_kind, DeviceKind::Unknown);

    // WireMessage::AuthResponse
    let auth_resp = WireMessage::AuthResponse {
        room_id: room.room_id(),
        device_pk: dev.device_pk,
        device_name: "Kitchen".to_string(),
        device_kind: DeviceKind::Speaker,
        cert,
        capabilities: DeviceCapabilities::default(),
        last_playback_epoch: 1,
        sig: Sig64::default(),
    };
    let mut auth_val = serde_json::to_value(&auth_resp).expect("to_value AuthResponse");
    assert_eq!(auth_val["device_kind"], "speaker");
    assert!(matches!(
        serde_json::from_value::<WireMessage>(auth_val.clone()).expect("roundtrip AuthResponse"),
        WireMessage::AuthResponse {
            device_kind: DeviceKind::Speaker,
            ..
        }
    ));
    auth_val["device_kind"] = serde_json::json!("future_watch");
    assert!(matches!(
        serde_json::from_value::<WireMessage>(auth_val).expect("future AuthResponse"),
        WireMessage::AuthResponse {
            device_kind: DeviceKind::Unknown,
            ..
        }
    ));

    // WireMessage::RoomPresence
    let presence = WireMessage::RoomPresence {
        session_version: SessionVersion {
            relay_epoch: 1,
            playback_epoch: 2,
            state_revision: 3,
        },
        active_device_pk: Some(dev.device_pk),
        devices: vec![room_dev],
    };
    let mut presence_val = serde_json::to_value(&presence).expect("to_value RoomPresence");
    assert_eq!(presence_val["devices"][0]["device_kind"], "speaker");
    presence_val["devices"][0] = room_dev_val;
    match serde_json::from_value::<WireMessage>(presence_val).expect("future RoomPresence") {
        WireMessage::RoomPresence { devices, .. } => {
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0].device_kind, DeviceKind::Unknown);
        }
        other => panic!("expected RoomPresence, got {other:?}"),
    }

    // PairRequest::Confirm
    let pair_confirm = PairRequest::Confirm {
        code: "23456789".to_string(),
        join_token: "tok".to_string(),
        confirm_b: [0x11u8; 32],
        device_pk: dev.device_pk,
        device_name: "Speaker".to_string(),
        device_kind: DeviceKind::Speaker,
    };
    let mut confirm_val = serde_json::to_value(&pair_confirm).expect("to_value PairRequest::Confirm");
    assert_eq!(confirm_val["device_kind"], "speaker");
    assert!(matches!(
        serde_json::from_value::<PairRequest>(confirm_val.clone()).expect("roundtrip PairRequest"),
        PairRequest::Confirm {
            device_kind: DeviceKind::Speaker,
            ..
        }
    ));
    confirm_val["device_kind"] = serde_json::json!("vr_headset");
    assert!(matches!(
        serde_json::from_value::<PairRequest>(confirm_val).expect("future PairRequest::Confirm"),
        PairRequest::Confirm {
            device_kind: DeviceKind::Unknown,
            ..
        }
    ));

    // PairPollResponse
    let poll_resp = PairPollResponse {
        ready: true,
        p_b: Some(SPAKE2_N_COMPRESSED),
        confirm_b: Some([0x22u8; 32]),
        device_pk: Some(dev.device_pk),
        device_name: Some("Speaker".to_string()),
        device_kind: Some(DeviceKind::Speaker),
    };
    let mut poll_val = serde_json::to_value(&poll_resp).expect("to_value PairPollResponse");
    assert_eq!(poll_val["device_kind"], "speaker");
    assert_eq!(
        serde_json::from_value::<PairPollResponse>(poll_val.clone())
            .expect("roundtrip PairPollResponse")
            .device_kind,
        Some(DeviceKind::Speaker)
    );
    poll_val["device_kind"] = serde_json::json!("quantum_dac");
    let poll_future: PairPollResponse =
        serde_json::from_value(poll_val).expect("future PairPollResponse");
    assert_eq!(poll_future.device_kind, Some(DeviceKind::Unknown));
}

#[test]
fn t11_spake2_nc_prefix_normalization_and_handshake() {
    assert_eq!(
        normalize_spake2_code("NC-2345-6789").expect("NC- uppercase"),
        "23456789"
    );
    assert_eq!(
        normalize_spake2_code(" nc-2345 6789 ").expect("nc- lowercase with spaces"),
        "23456789"
    );
    assert_eq!(
        normalize_spake2_code("Nc-23456789").expect("Nc- mixed case"),
        "23456789"
    );
    assert_eq!(
        format_spake2_code("NC-2345-6789").expect("format with NC- prefix"),
        "2345-6789"
    );
    // Code starting with NC without '-' stays 8 chars
    assert_eq!(
        normalize_spake2_code("NC23-4567").expect("NC without dash is part of code"),
        "NC234567"
    );
    assert!(normalize_spake2_code("NC-2345").is_err());

    // Handshake between host ("2345-6789") and speaker joiner ("NC-2345-6789") must match
    let (host, p_a) = Spake2Initiator::start("2345-6789").expect("host start");
    let (joiner, p_b) = Spake2Joiner::start(" nc-2345 6789 ").expect("joiner start");
    let host_keys = host.finish(&p_b).expect("host finish");
    let joiner_keys = joiner.finish(&p_a).expect("joiner finish");
    assert_eq!(*host_keys.ke, *joiner_keys.ke);
    assert_eq!(*host_keys.kca, *joiner_keys.kca);
    assert_eq!(*host_keys.kcb, *joiner_keys.kcb);
    assert_eq!(host_keys.transcript, joiner_keys.transcript);
}

#[test]
fn t12_connect_uncensor_policy_sanitization_and_backward_compat() {
    use std::collections::BTreeMap;

    // 1. Sanitization strips file://, bare paths, ftp://, empty host, whitespace, and enforces caps
    let mut raw_urls = vec![
        "https://example.com/list_v2.json".to_string(),
        "  https://example.com/list_v2.json  ".to_string(), // duplicate after trim
        "http://127.0.0.1:8080/local.json".to_string(),
        "file:///etc/passwd".to_string(),
        "/home/user/list_v2.json".to_string(),
        r"C:\Users\alice\list_v2.json".to_string(),
        "ftp://example.com/list.json".to_string(),
        "https:///etc/passwd".to_string(),
        "https://bad host.com/list.json".to_string(),
        format!("https://example.com/{}", "a".repeat(MAX_CONNECT_UNCENSOR_URL_BYTES)),
    ];
    for i in 0..30 {
        raw_urls.push(format!("https://cdn.example.com/m{i}.json"));
    }

    let mut raw_overrides = BTreeMap::new();
    raw_overrides.insert("100".to_string(), "200".to_string());
    raw_overrides.insert("bad/path".to_string(), "300".to_string());
    raw_overrides.insert("400".to_string(), r"C:\evil.flac".to_string());
    raw_overrides.insert("".to_string(), "500".to_string());
    for i in 0..80 {
        raw_overrides.insert(format!("tr_{i:03}"), format!("exp_{i:03}"));
    }

    let policy = ConnectUncensorPolicy {
        enabled: true,
        manifest_urls: raw_urls,
        track_overrides: raw_overrides,
    };
    let clean = policy.sanitized();
    assert!(clean.enabled);
    assert_eq!(clean.manifest_urls.len(), MAX_CONNECT_UNCENSOR_MANIFEST_URLS);
    assert_eq!(clean.manifest_urls[0], "https://example.com/list_v2.json");
    assert_eq!(clean.manifest_urls[1], "http://127.0.0.1:8080/local.json");
    assert!(clean.manifest_urls.iter().all(|u| {
        (u.starts_with("http://") || u.starts_with("https://"))
            && !u.contains("passwd")
            && !u.contains("alice")
    }));
    assert_eq!(clean.track_overrides.len(), MAX_CONNECT_UNCENSOR_OVERRIDES);
    assert_eq!(clean.track_overrides.get("100").map(String::as_str), Some("200"));
    assert!(!clean.track_overrides.contains_key("bad/path"));
    assert!(!clean.track_overrides.contains_key("400"));

    // 2. Roundtrip SetUncensor, PlayTrackList, StartWave, and StateSnapshot with uncensor policy
    let small_policy = ConnectUncensorPolicy {
        enabled: true,
        manifest_urls: vec!["https://example.com/list_v2.json".to_string()],
        track_overrides: BTreeMap::from([("12345".to_string(), "99999".to_string())]),
    };
    let set_cmd = RemotePlaybackCmd::SetUncensor {
        policy: small_policy.clone(),
    };
    let set_json = serde_json::to_string(&set_cmd).expect("serialize SetUncensor");
    assert_eq!(
        serde_json::from_str::<RemotePlaybackCmd>(&set_json).expect("deserialize SetUncensor"),
        set_cmd
    );

    // 3. Backward-compatible deserialization of legacy v0.8.7-beta/beta2 JSON lacking `uncensor`
    let legacy_play_json = r#"{
        "cmd": "play_track_list",
        "tracks": [],
        "start_index": 0,
        "shuffle": false,
        "smart_shuffle": false,
        "dj_mix": false,
        "context": { "context_kind": "none" }
    }"#;
    let legacy_play: RemotePlaybackCmd =
        serde_json::from_str(legacy_play_json).expect("legacy PlayTrackList deserializes");
    assert!(matches!(
        legacy_play,
        RemotePlaybackCmd::PlayTrackList { uncensor: None, .. }
    ));

    let legacy_wave_json = r#"{
        "cmd": "start_wave",
        "seeds": ["user:onyourwave"],
        "title": "Моя волна",
        "session_id": null,
        "continue_from_current": false
    }"#;
    let legacy_wave: RemotePlaybackCmd =
        serde_json::from_str(legacy_wave_json).expect("legacy StartWave deserializes");
    assert!(matches!(
        legacy_wave,
        RemotePlaybackCmd::StartWave { uncensor: None, .. }
    ));

    let legacy_snap_json = r#"{
        "type": "state_snapshot",
        "cmd_id": "0102030405060708090a0b0c0d0e0f10",
        "clock": {
            "anchor_pos_ms": 12000,
            "anchor_server_ms": 1700000000000,
            "rate": 1.0,
            "state": { "kind": "playing" }
        },
        "queue_rev": 3,
        "active_item_id": null,
        "current_track": null,
        "context": { "context_kind": "none" },
        "shuffle": false,
        "smart_shuffle": false,
        "repeat": "none",
        "dj_enabled": false,
        "volume": 0.75,
        "muted": false,
        "speed_pitch": 1.0
    }"#;
    let legacy_snap: E2ePayload =
        serde_json::from_str(legacy_snap_json).expect("legacy StateSnapshot deserializes");
    assert!(matches!(
        legacy_snap,
        E2ePayload::StateSnapshot { uncensor: None, .. }
    ));
}

#[test]
fn t13_youtube_music_proto_extensions_and_backward_compat() {
    // 1. E2eMsgKind discriminants & lanes remain unchanged (relay compatibility)
    assert_eq!(E2eMsgKind::StateSnapshot.as_u16(), 1);
    assert_eq!(E2eMsgKind::ClockSync.as_u16(), 2);
    assert_eq!(E2eMsgKind::QueueManifestCompressed.as_u16(), 3);
    assert_eq!(E2eMsgKind::BulkChunk.as_u16(), 4);
    assert_eq!(E2eMsgKind::QueueWindow.as_u16(), 5);
    assert_eq!(E2eMsgKind::RequestQueueManifest.as_u16(), 6);
    assert_eq!(E2eMsgKind::QueueDelta.as_u16(), 7);
    assert_eq!(E2eMsgKind::RemoteCommand.as_u16(), 8);
    assert_eq!(E2eMsgKind::TransferProof.as_u16(), 9);
    assert_eq!(E2eMsgKind::RemoteCommand.lane(), Lane::Critical);

    // 2. Round-trip serialization of TrackSourceWire, PlaybackOriginWire, YtGatewayInfo, DevicePresence
    let src_ym = TrackSourceWire::default();
    assert_eq!(src_ym, TrackSourceWire::Yandex);
    let src_yt = TrackSourceWire::YouTube {
        video_id: "dQw4w9WgXcQ".to_string(),
    };
    for src in [&src_ym, &src_yt] {
        let json = serde_json::to_string(src).expect("serialize TrackSourceWire");
        let parsed: TrackSourceWire =
            serde_json::from_str(&json).expect("deserialize TrackSourceWire");
        assert_eq!(&parsed, src);
    }

    for origin in [
        PlaybackOriginWire::YmFlac,
        PlaybackOriginWire::Yt,
        PlaybackOriginWire::YtFallback,
        PlaybackOriginWire::YtUncut,
    ] {
        let json = serde_json::to_string(&origin).expect("serialize PlaybackOriginWire");
        let parsed: PlaybackOriginWire =
            serde_json::from_str(&json).expect("deserialize PlaybackOriginWire");
        assert_eq!(parsed, origin);
    }
    assert_eq!(PlaybackOriginWire::default(), PlaybackOriginWire::YmFlac);

    let gw_info = YtGatewayInfo {
        lan_addrs: vec![
            "192.168.1.50:47480".to_string(),
            "10.0.0.12:47480".to_string(),
        ],
        healthy: true,
        egress: "socks5h://127.0.0.1:1080".to_string(),
        device_kind: DeviceKind::Speaker,
    };
    let presence = DevicePresence {
        device_id: "speaker-living-room".to_string(),
        device_name: "Гостиная".to_string(),
        device_kind: DeviceKind::Speaker,
        yt_gateway: Some(gw_info.clone()),
    };
    let presence_json = serde_json::to_string(&presence).expect("serialize DevicePresence");
    let presence_rt: DevicePresence =
        serde_json::from_str(&presence_json).expect("deserialize DevicePresence");
    assert_eq!(presence_rt, presence);

    // Empty JSON objects deserialize cleanly via #[serde(default)]
    let default_gw: YtGatewayInfo = serde_json::from_str("{}").expect("empty YtGatewayInfo");
    assert_eq!(default_gw, YtGatewayInfo::default());
    let default_presence: DevicePresence =
        serde_json::from_str("{}").expect("empty DevicePresence");
    assert_eq!(default_presence, DevicePresence::default());

    // 3. CompactTrackMeta::effective_source() across explicit fields, yt_video_id, and yt: IDs
    let explicit_yt = CompactTrackMeta {
        id: "123456".to_string(),
        canonical_track_id: "123456".to_string(),
        source: Some(TrackSourceWire::YouTube {
            video_id: "abcDEF12345".to_string(),
        }),
        yt_video_id: Some("ignored_when_source_set".to_string()),
        playback_origin: Some(PlaybackOriginWire::YtFallback),
        ..Default::default()
    };
    assert_eq!(
        explicit_yt.effective_source(),
        TrackSourceWire::YouTube {
            video_id: "abcDEF12345".to_string()
        }
    );

    let explicit_ym = CompactTrackMeta {
        id: "987654".to_string(),
        canonical_track_id: "987654".to_string(),
        source: Some(TrackSourceWire::Yandex),
        playback_origin: Some(PlaybackOriginWire::YmFlac),
        ..Default::default()
    };
    assert_eq!(explicit_ym.effective_source(), TrackSourceWire::Yandex);

    let via_yt_video_id = CompactTrackMeta {
        id: "555666".to_string(),
        canonical_track_id: "555666".to_string(),
        source: None,
        yt_video_id: Some("  vid_from_field  ".to_string()),
        playback_origin: Some(PlaybackOriginWire::YtUncut),
        ..Default::default()
    };
    assert_eq!(
        via_yt_video_id.effective_source(),
        TrackSourceWire::YouTube {
            video_id: "vid_from_field".to_string()
        }
    );

    let via_id_prefix = CompactTrackMeta {
        id: "yt:dQw4w9WgXcQ".to_string(),
        canonical_track_id: "yt:dQw4w9WgXcQ".to_string(),
        ..Default::default()
    };
    assert_eq!(
        via_id_prefix.effective_source(),
        TrackSourceWire::YouTube {
            video_id: "dQw4w9WgXcQ".to_string()
        }
    );

    let via_canonical_prefix = CompactTrackMeta {
        id: "tmp_placeholder".to_string(),
        canonical_track_id: "yt:canonVid99".to_string(),
        ..Default::default()
    };
    assert_eq!(
        via_canonical_prefix.effective_source(),
        TrackSourceWire::YouTube {
            video_id: "canonVid99".to_string()
        }
    );

    let empty_yt_prefix = CompactTrackMeta {
        id: "yt:   ".to_string(),
        canonical_track_id: "yt:".to_string(),
        yt_video_id: Some("  ".to_string()),
        ..Default::default()
    };
    assert_eq!(empty_yt_prefix.effective_source(), TrackSourceWire::Yandex);

    // CompactTrackMeta round-trip with YT fields + skip_serializing_if when None
    let yt_meta_json = serde_json::to_value(&explicit_yt).expect("serialize yt CompactTrackMeta");
    assert_eq!(yt_meta_json["playback_origin"], "yt_fallback");
    assert_eq!(yt_meta_json["source"]["source"], "you_tube");
    assert_eq!(yt_meta_json["source"]["video_id"], "abcDEF12345");
    let yt_meta_rt: CompactTrackMeta =
        serde_json::from_value(yt_meta_json).expect("roundtrip yt CompactTrackMeta");
    assert_eq!(yt_meta_rt, explicit_yt);

    let plain_ym_meta = CompactTrackMeta {
        id: "112233".to_string(),
        title: "Legacy YM Track".to_string(),
        canonical_track_id: "112233".to_string(),
        available: true,
        ..Default::default()
    };
    let plain_val = serde_json::to_value(&plain_ym_meta).expect("serialize plain CompactTrackMeta");
    assert!(plain_val.get("source").is_none());
    assert!(plain_val.get("yt_video_id").is_none());
    assert!(plain_val.get("playback_origin").is_none());

    // 4. Backward-compatible deserialization of legacy JSON without new fields
    let legacy_compact_ym_json = r#"{
        "id": "445566",
        "title": "Old Track",
        "version": null,
        "artists": [{ "id": "1", "name": "Artist" }],
        "albums": [],
        "duration_ms": 180000,
        "cover_uri": null,
        "explicit": false,
        "available": true,
        "r128": null,
        "canonical_track_id": "445566"
    }"#;
    let legacy_compact_ym: CompactTrackMeta =
        serde_json::from_str(legacy_compact_ym_json).expect("legacy CompactTrackMeta");
    assert_eq!(legacy_compact_ym.source, None);
    assert_eq!(legacy_compact_ym.yt_video_id, None);
    assert_eq!(legacy_compact_ym.playback_origin, None);
    assert_eq!(legacy_compact_ym.effective_source(), TrackSourceWire::Yandex);

    let legacy_compact_yt_json = r#"{
        "id": "yt:legacyVid01",
        "title": "Legacy YT ID Track",
        "version": null,
        "artists": [],
        "albums": [],
        "duration_ms": 200000,
        "cover_uri": null,
        "explicit": false,
        "available": true,
        "r128": null,
        "canonical_track_id": "yt:legacyVid01"
    }"#;
    let legacy_compact_yt: CompactTrackMeta =
        serde_json::from_str(legacy_compact_yt_json).expect("legacy yt: CompactTrackMeta");
    assert_eq!(
        legacy_compact_yt.effective_source(),
        TrackSourceWire::YouTube {
            video_id: "legacyVid01".to_string()
        }
    );

    let (room, dev, _cert) = make_room_and_device("t13-room", 1_700_000_600_000);
    let legacy_room_dev_json = serde_json::json!({
        "device_pk": dev.device_pk,
        "device_id": dev.device_id,
        "device_name": "Old Desktop",
        "device_kind": "desktop",
        "capabilities": DeviceCapabilities::default(),
        "is_sleeping": false,
        "volume": 0.8,
        "muted": false,
        "connected_at_ms": 1700000600000i64
    });
    let legacy_room_dev: RoomDeviceInfo =
        serde_json::from_value(legacy_room_dev_json).expect("legacy RoomDeviceInfo");
    assert_eq!(legacy_room_dev.yt_gateway, None);

    let room_dev_with_gw = RoomDeviceInfo {
        device_pk: dev.device_pk,
        device_id: dev.device_id.clone(),
        device_name: "Speaker Host".to_string(),
        device_kind: DeviceKind::Speaker,
        capabilities: DeviceCapabilities::default(),
        is_sleeping: false,
        volume: 0.9,
        muted: false,
        connected_at_ms: 1_700_000_600_000,
        yt_gateway: Some(gw_info),
    };
    let room_dev_json =
        serde_json::to_value(&room_dev_with_gw).expect("serialize RoomDeviceInfo with yt_gateway");
    assert_eq!(room_dev_json["yt_gateway"]["healthy"], true);
    let room_dev_rt: RoomDeviceInfo =
        serde_json::from_value(room_dev_json).expect("roundtrip RoomDeviceInfo with yt_gateway");
    assert_eq!(room_dev_rt, room_dev_with_gw);

    // 5. UpdateDevicePresence inside E2ePayload::RemoteCommand + E2eEnvelope + WireMessage::CommandCritical
    let gk = room.initial_group_key().expect("initial group key");
    let cmd_id = [0xA7u8; 16];
    let payload = E2ePayload::RemoteCommand {
        cmd_id,
        command: RemotePlaybackCmd::UpdateDevicePresence {
            presence: presence.clone(),
        },
    };
    assert_eq!(payload.msg_kind(), E2eMsgKind::RemoteCommand);
    assert_eq!(payload.cmd_id(), cmd_id);

    let env = E2eEnvelope::seal(room.room_id(), &gk, dev.device_pk, 2, 1, &payload)
        .expect("seal UpdateDevicePresence");
    let wire_msg = WireMessage::CommandCritical(env);
    let frame_bytes = wire_msg.to_frame_bytes().expect("to_frame_bytes");
    assert!(frame_bytes.len() <= MAX_FRAME_BYTES);

    let decoded_wire = WireMessage::from_frame_bytes(&frame_bytes).expect("from_frame_bytes");
    let decoded_env = match decoded_wire {
        WireMessage::CommandCritical(e) => e,
        other => panic!("expected CommandCritical, got {other:?}"),
    };
    let opened = decoded_env.open(&gk, 1).expect("open E2eEnvelope");
    assert_eq!(opened, payload);

    // Legacy/minimal UpdateDevicePresence without explicit presence field defaults cleanly
    let minimal_presence_cmd: RemotePlaybackCmd =
        serde_json::from_str(r#"{"cmd":"update_device_presence"}"#)
            .expect("minimal UpdateDevicePresence");
    assert_eq!(
        minimal_presence_cmd,
        RemotePlaybackCmd::UpdateDevicePresence {
            presence: DevicePresence::default()
        }
    );

    // 6. StateSnapshot with YT CompactTrackMeta round-trips through E2eEnvelope
    let snap_payload = E2ePayload::StateSnapshot {
        cmd_id: [0x55u8; 16],
        clock: PlaybackClock::new(12_345, 1_700_000_600_000, 1.0, ClockState::Playing),
        queue_rev: 9,
        active_item_id: Some(77),
        current_track: Some(via_yt_video_id),
        context: PlaybackContext::None,
        shuffle: false,
        smart_shuffle: false,
        repeat: RepeatModeWire::None,
        dj_enabled: false,
        volume: 0.85,
        muted: false,
        speed_pitch: 1.0,
        uncensor: None,
    };
    let snap_env = E2eEnvelope::seal(room.room_id(), &gk, dev.device_pk, 2, 2, &snap_payload)
        .expect("seal YT StateSnapshot");
    assert_eq!(
        snap_env.open(&gk, 1).expect("open YT StateSnapshot"),
        snap_payload
    );
}
