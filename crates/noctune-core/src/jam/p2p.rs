use super::JamWireMessage;
use anyhow::{Context, Result, anyhow};
use hmac::{Hmac, KeyInit, Mac};
use iroh::endpoint::{Connection, ReadExactError, RecvStream, SendStream, presets};
use iroh::{Endpoint, EndpointAddr};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

pub const JAM_ALPN: &[u8] = b"noctune-jam/1";
const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024;

/// Length-prefixed JSON frame carried over an `iroh` QUIC bidirectional stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "p2p", rename_all = "camelCase")]
pub enum P2pFrame {
    GuestHello {
        peer_id: String,
        #[serde(default)]
        auth_token: String,
    },
    Wire(Box<JamWireMessage>),
}

/// Derives a room-bound HMAC-SHA256 token proving the P2P guest knows the Jam room code.
pub fn compute_p2p_auth_token(room_code: &str, peer_id: &str) -> String {
    let mut key_hasher = Sha256::new();
    key_hasher.update(b"noctune-jam-v1:p2p-auth:");
    key_hasher.update(room_code.as_bytes());
    let key = key_hasher.finalize();
    let Ok(mut mac) = HmacSha256::new_from_slice(&key) else {
        return String::new();
    };
    mac.update(peer_id.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Constant-time verification of a guest's P2P room authentication token.
pub fn verify_p2p_auth_token(room_code: &str, peer_id: &str, token: &str) -> bool {
    let expected = compute_p2p_auth_token(room_code, peer_id);
    if expected.is_empty() {
        return false;
    }
    let a = expected.as_bytes();
    let b = token.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Lazily binds a host `iroh` QUIC endpoint.
/// In production (`use_n0 = true`), uses n0 relays + DNS lookup + UPnP/NAT-PMP portmapper.
/// In offline tests (`use_n0 = false`), uses `presets::Minimal` with zero external traffic.
pub async fn bind_host_endpoint(use_n0: bool) -> Result<Endpoint> {
    let ep = if use_n0 {
        Endpoint::builder(presets::N0)
            .alpns(vec![JAM_ALPN.to_vec()])
            .bind()
            .await
            .context("Failed to bind iroh host endpoint (N0)")?
    } else {
        Endpoint::builder(presets::Minimal)
            .alpns(vec![JAM_ALPN.to_vec()])
            .bind()
            .await
            .context("Failed to bind iroh host endpoint (Minimal)")?
    };
    Ok(ep)
}

/// Lazily binds a guest `iroh` QUIC endpoint.
pub async fn bind_guest_endpoint(use_n0: bool) -> Result<Endpoint> {
    let ep = if use_n0 {
        Endpoint::builder(presets::N0)
            .bind()
            .await
            .context("Failed to bind iroh guest endpoint (N0)")?
    } else {
        Endpoint::builder(presets::Minimal)
            .bind()
            .await
            .context("Failed to bind iroh guest endpoint (Minimal)")?
    };
    Ok(ep)
}

/// Dials a host `EndpointAddr` with the Noctune Jam ALPN.
pub async fn dial_host(endpoint: &Endpoint, addr: EndpointAddr) -> Result<Connection> {
    endpoint
        .connect(addr, JAM_ALPN)
        .await
        .context("Failed to establish iroh QUIC P2P connection")
}

/// Inspects the currently selected QUIC path: returns `(is_direct_ip, rtt_ms)`.
pub fn describe_conn_path(conn: &Connection) -> (bool, Option<u64>) {
    let paths = conn.paths();
    let selected = paths
        .iter()
        .find(|p| p.is_selected())
        .or_else(|| paths.iter().next());
    match selected {
        Some(p) => (p.is_ip(), Some(p.rtt().as_millis() as u64)),
        None => (false, None),
    }
}

/// Formats a concise Russian status string describing the live P2P QUIC link.
pub fn format_p2p_status(conn: &Connection) -> String {
    let (direct, rtt) = describe_conn_path(conn);
    match (direct, rtt) {
        (true, Some(ms)) if ms > 0 => format!("Прямое соединение · {ms} мс"),
        (true, _) => "Прямое соединение".to_string(),
        (false, Some(ms)) if ms > 0 => format!("Через сервер · {ms} мс"),
        (false, _) => "Через сервер".to_string(),
    }
}

/// Writes a length-prefixed JSON `P2pFrame` to a QUIC send stream.
pub async fn write_frame(send: &mut SendStream, frame: &P2pFrame) -> Result<()> {
    let payload = serde_json::to_vec(frame).context("Serialize P2pFrame")?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(anyhow!("P2pFrame exceeds max size ({} bytes)", payload.len()));
    }
    let len_be = (payload.len() as u32).to_be_bytes();
    send.write_all(&len_be)
        .await
        .context("Write P2pFrame length")?;
    send.write_all(&payload)
        .await
        .context("Write P2pFrame payload")?;
    Ok(())
}

/// Reads the next length-prefixed JSON `P2pFrame` from a QUIC recv stream.
/// Returns `Ok(None)` on clean EOF.
pub async fn read_frame(recv: &mut RecvStream) -> Result<Option<P2pFrame>> {
    let mut len_buf = [0u8; 4];
    match recv.read_exact(&mut len_buf).await {
        Ok(()) => {}
        Err(ReadExactError::FinishedEarly(_)) => return Ok(None),
        Err(err) => return Err(err).context("Read P2pFrame length"),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(anyhow!("Invalid P2pFrame length: {len}"));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .context("Read P2pFrame payload")?;
    let frame = serde_json::from_slice(&buf).context("Deserialize P2pFrame")?;
    Ok(Some(frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::Track;

    #[tokio::test]
    async fn iroh_p2p_frame_loopback_direct() {
        let host_ep = bind_host_endpoint(false).await.unwrap();
        let host_addr = host_ep.addr();
        let guest_ep = bind_guest_endpoint(false).await.unwrap();

        let accept_task = tokio::spawn(async move {
            let incoming = host_ep.accept().await.expect("incoming");
            let conn = incoming.await.expect("accept conn");
            let (mut send, mut recv) = conn.accept_bi().await.expect("accept bi");
            let hello = read_frame(&mut recv).await.unwrap().expect("hello");
            match hello {
                P2pFrame::GuestHello {
                    peer_id,
                    auth_token,
                } => {
                    assert_eq!(peer_id, "guest-1");
                    assert!(verify_p2p_auth_token("NOCT-7K4M-9P2X", &peer_id, &auth_token));
                    assert!(!verify_p2p_auth_token("NOCT-AAAA-BBBB", &peer_id, &auth_token));
                }
                other => panic!("unexpected frame: {other:?}"),
            }
            write_frame(
                &mut send,
                &P2pFrame::Wire(Box::new(JamWireMessage::SyncState {
                    track: Some(Track {
                        id: "777".into(),
                        title: "Direct QUIC".into(),
                        ..Default::default()
                    }),
                    position_secs: 42.5,
                    is_playing: true,
                    queue: Vec::new(),
                    queue_index: 0,
                    sent_at_ms: 123456,
                })),
            )
            .await
            .unwrap();
            let _ = send.finish();
            let _ = conn.closed().await;
            host_ep.close().await;
        });

        let conn = dial_host(&guest_ep, host_addr).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        write_frame(
            &mut send,
            &P2pFrame::GuestHello {
                peer_id: "guest-1".into(),
                auth_token: compute_p2p_auth_token("NOCT-7K4M-9P2X", "guest-1"),
            },
        )
        .await
        .unwrap();

        let reply = read_frame(&mut recv).await.unwrap().expect("sync reply");
        match reply {
            P2pFrame::Wire(wire) => match *wire {
                JamWireMessage::SyncState {
                    track,
                    position_secs,
                    is_playing,
                    ..
                } => {
                    assert_eq!(track.unwrap().id, "777");
                    assert!((position_secs - 42.5).abs() < 1e-6);
                    assert!(is_playing);
                }
                other => panic!("unexpected wire: {other:?}"),
            },
            other => panic!("unexpected reply: {other:?}"),
        }

        let (is_direct, _) = describe_conn_path(&conn);
        assert!(is_direct, "local loopback iroh connection must be direct IP");

        conn.close(0u32.into(), b"done");
        guest_ep.close().await;
        accept_task.await.unwrap();
    }
}
