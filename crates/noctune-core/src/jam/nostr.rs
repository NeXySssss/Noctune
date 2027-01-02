use super::JamWireMessage;
use super::crypto::{JAM_NOSTR_KIND, NostrEvent, RoomCrypto};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use noctune_api::Track;

/// Built-in pool of public NIP-01 relays (no auth, no payment, no PoW, reachable over WSS:443).
pub const DEFAULT_NOSTR_RELAYS: &[&str] = &[
    "wss://relay.primal.net",
    "wss://nos.lol",
    "wss://nostr.mom",
    "wss://relay.damus.io",
    "wss://relay.snort.social",
];

const DEDUP_CAP: usize = 512;
const NOSTR_QUEUE_WINDOW: usize = 36;
const NOSTR_WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const NOSTR_WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);
const NOSTR_WS_CLOSE_TIMEOUT: Duration = Duration::from_millis(500);
const NOSTR_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(25);
const NOSTR_PONG_TIMEOUT: Duration = Duration::from_secs(15);
const NOSTR_REQ_SINCE_SKEW_SECS: i64 = 60;

async fn ws_send<S>(ws_tx: &mut S, msg: Message, timeout: Duration) -> bool
where
    S: SinkExt<Message> + Unpin,
{
    matches!(
        tokio::time::timeout(timeout, ws_tx.send(msg)).await,
        Ok(Ok(()))
    )
}

/// Encrypted application envelope carried inside a kind-25410 Nostr ephemeral event.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum NostrEnvelope {
    HostOffer {
        sender_id: String,
        #[cfg(feature = "jam-p2p")]
        iroh_addr: Option<iroh::EndpointAddr>,
        #[cfg(not(feature = "jam-p2p"))]
        #[serde(default)]
        iroh_addr: Option<serde_json::Value>,
        state: Option<JamWireMessage>,
        peer_count: usize,
    },
    HostState {
        sender_id: String,
        state: JamWireMessage,
    },
    HostPeers {
        sender_id: String,
        count: usize,
    },
    HostClosed {
        sender_id: String,
    },
    GuestHello {
        sender_id: String,
    },
    GuestPing {
        sender_id: String,
    },
    GuestAddTrack {
        sender_id: String,
        track: Track,
    },
    GuestBye {
        sender_id: String,
    },
}

impl NostrEnvelope {
    pub fn sender_id(&self) -> &str {
        match self {
            Self::HostOffer { sender_id, .. }
            | Self::HostState { sender_id, .. }
            | Self::HostPeers { sender_id, .. }
            | Self::HostClosed { sender_id }
            | Self::GuestHello { sender_id }
            | Self::GuestPing { sender_id }
            | Self::GuestAddTrack { sender_id, .. }
            | Self::GuestBye { sender_id } => sender_id,
        }
    }
}

/// Trims a `SyncState` queue to a compact window centered on `queue_index` so the
/// encrypted Nostr event stays well below public relay 128 KiB message caps.
pub fn compact_sync_for_nostr(msg: &JamWireMessage) -> JamWireMessage {
    match msg {
        JamWireMessage::SyncState {
            track,
            position_secs,
            is_playing,
            queue,
            queue_index,
            sent_at_ms,
        } => {
            if queue.len() <= NOSTR_QUEUE_WINDOW {
                return msg.clone();
            }
            let clamped = (*queue_index).min(queue.len().saturating_sub(1));
            let half = NOSTR_QUEUE_WINDOW / 2;
            let start = clamped
                .saturating_sub(half)
                .min(queue.len().saturating_sub(NOSTR_QUEUE_WINDOW));
            let end = (start + NOSTR_QUEUE_WINDOW).min(queue.len());
            JamWireMessage::SyncState {
                track: track.clone(),
                position_secs: *position_secs,
                is_playing: *is_playing,
                queue: queue[start..end].to_vec(),
                queue_index: clamped.saturating_sub(start),
                sent_at_ms: *sent_at_ms,
            }
        }
        other => other.clone(),
    }
}

struct EventDedup {
    seen: HashSet<String>,
    order: VecDeque<String>,
}

impl EventDedup {
    fn new() -> Self {
        Self {
            seen: HashSet::with_capacity(DEDUP_CAP),
            order: VecDeque::with_capacity(DEDUP_CAP),
        }
    }

    fn contains(&self, id: &str) -> bool {
        self.seen.contains(id)
    }

    /// Returns `true` if this event ID is new and has been recorded.
    fn insert(&mut self, id: String) -> bool {
        if !self.seen.insert(id.clone()) {
            return false;
        }
        self.order.push_back(id);
        while self.order.len() > DEDUP_CAP {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }
}

/// Handle to a multi-relay encrypted Nostr pub/sub room.
pub struct NostrMesh {
    crypto: Arc<RoomCrypto>,
    publish_tx: broadcast::Sender<String>,
    connected_relays: Arc<AtomicUsize>,
}

impl NostrMesh {
    /// Spawns resilient relay worker tasks for all `relays` and returns the mesh handle
    /// plus channels for incoming decrypted envelopes and live connected-relay count.
    pub fn spawn(
        rt: &tokio::runtime::Handle,
        crypto: Arc<RoomCrypto>,
        self_sender_id: String,
        relays: Vec<String>,
        shut_rx: watch::Receiver<bool>,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<NostrEnvelope>,
        watch::Receiver<usize>,
    ) {
        let (publish_tx, _) = broadcast::channel::<String>(128);
        let (incoming_tx, incoming_rx) = mpsc::unbounded_channel::<NostrEnvelope>();
        let (relay_count_tx, relay_count_rx) = watch::channel(0usize);
        let connected_relays = Arc::new(AtomicUsize::new(0));
        let dedup = Arc::new(Mutex::new(EventDedup::new()));

        for url in relays {
            let ctx = RelayWorkerCtx {
                url,
                crypto: crypto.clone(),
                self_sender_id: self_sender_id.clone(),
                publish_tx: publish_tx.clone(),
                incoming_tx: incoming_tx.clone(),
                dedup: dedup.clone(),
                connected_relays: connected_relays.clone(),
                relay_count_tx: relay_count_tx.clone(),
                shut_rx: shut_rx.clone(),
            };
            rt.spawn(async move {
                run_relay_worker(ctx).await;
            });
        }

        let mesh = Self {
            crypto,
            publish_tx,
            connected_relays,
        };
        (mesh, incoming_rx, relay_count_rx)
    }

    pub fn connected_relays(&self) -> usize {
        self.connected_relays.load(Ordering::SeqCst)
    }

    /// Encrypts, signs, and fans out `envelope` across all connected relays.
    pub fn publish(&self, envelope: &NostrEnvelope) {
        let Ok(plaintext) = serde_json::to_vec(envelope) else {
            return;
        };
        let Ok(ev) = self.crypto.seal_nostr_event(&plaintext) else {
            return;
        };
        if let Ok(frame) = serde_json::to_string(&("EVENT", &ev)) {
            let _ = self.publish_tx.send(frame);
        }
    }
}

struct RelayWorkerCtx {
    url: String,
    crypto: Arc<RoomCrypto>,
    self_sender_id: String,
    publish_tx: broadcast::Sender<String>,
    incoming_tx: mpsc::UnboundedSender<NostrEnvelope>,
    dedup: Arc<Mutex<EventDedup>>,
    connected_relays: Arc<AtomicUsize>,
    relay_count_tx: watch::Sender<usize>,
    shut_rx: watch::Receiver<bool>,
}

async fn run_relay_worker(mut ctx: RelayWorkerCtx) {
    let mut backoff_secs = 1u64;
    let tag = ctx.crypto.room_tag();
    let sub_prefix = tag.get(..8).unwrap_or(tag);
    let sub_id = format!("nj-{sub_prefix}");

    loop {
        if *ctx.shut_rx.borrow() {
            break;
        }

        let connect_fut = tokio::time::timeout(
            NOSTR_WS_CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async(&ctx.url),
        );
        let ws_stream = tokio::select! {
            biased;
            _ = ctx.shut_rx.changed() => break,
            res = connect_fut => match res {
                Ok(Ok((stream, _))) => stream,
                Ok(Err(err)) => {
                    tracing::debug!("Jam Nostr relay {} connect failed: {err}", ctx.url);
                    sleep_or_shutdown(&mut ctx.shut_rx, Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(15);
                    continue;
                }
                Err(_) => {
                    tracing::debug!("Jam Nostr relay {} connect timeout", ctx.url);
                    sleep_or_shutdown(&mut ctx.shut_rx, Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(15);
                    continue;
                }
            }
        };

        let mut publish_rx = ctx.publish_tx.subscribe();
        let (mut ws_tx, mut ws_rx) = ws_stream.split();

        let since = chrono::Utc::now()
            .timestamp()
            .saturating_sub(NOSTR_REQ_SINCE_SKEW_SECS);
        let req_msg = serde_json::json!([
            "REQ",
            &sub_id,
            {
                "kinds": [JAM_NOSTR_KIND],
                "#t": [ctx.crypto.room_tag()],
                "since": since
            }
        ])
        .to_string();

        if !ws_send(&mut ws_tx, Message::Text(req_msg.into()), NOSTR_WS_SEND_TIMEOUT).await {
            sleep_or_shutdown(&mut ctx.shut_rx, Duration::from_secs(backoff_secs)).await;
            backoff_secs = (backoff_secs * 2).min(15);
            continue;
        }

        backoff_secs = 1;
        let mut now_online = 0usize;
        ctx.relay_count_tx.send_modify(|c| {
            *c = c.saturating_add(1);
            ctx.connected_relays.store(*c, Ordering::SeqCst);
            now_online = *c;
        });
        tracing::debug!("Jam Nostr relay connected: {} (active: {now_online})", ctx.url);

        let mut keepalive = tokio::time::interval(NOSTR_KEEPALIVE_INTERVAL);
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let _ = keepalive.tick().await;
        let mut pong_deadline: Option<tokio::time::Instant> = None;

        loop {
            tokio::select! {
                biased;
                changed = ctx.shut_rx.changed() => {
                    if changed.is_err() || *ctx.shut_rx.borrow() {
                        let _ = ws_send(
                            &mut ws_tx,
                            Message::Text(serde_json::json!(["CLOSE", &sub_id]).to_string().into()),
                            NOSTR_WS_CLOSE_TIMEOUT,
                        ).await;
                        let _ = ws_send(&mut ws_tx, Message::Close(None), NOSTR_WS_CLOSE_TIMEOUT).await;
                        break;
                    }
                }
                _ = async {
                    match pong_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    tracing::debug!("Jam Nostr relay {} pong timeout", ctx.url);
                    break;
                }
                _ = keepalive.tick() => {
                    if pong_deadline.is_some() {
                        tracing::debug!("Jam Nostr relay {} missed pong", ctx.url);
                        break;
                    }
                    if !ws_send(
                        &mut ws_tx,
                        Message::Ping(Vec::new().into()),
                        NOSTR_WS_SEND_TIMEOUT,
                    )
                    .await
                    {
                        break;
                    }
                    pong_deadline = Some(tokio::time::Instant::now() + NOSTR_PONG_TIMEOUT);
                }
                outgoing = publish_rx.recv() => {
                    match outgoing {
                        Ok(frame) => {
                            if !ws_send(
                                &mut ws_tx,
                                Message::Text(frame.into()),
                                NOSTR_WS_SEND_TIMEOUT,
                            )
                            .await
                            {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                incoming = ws_rx.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            handle_relay_text(&ctx, text.as_str());
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            if !ws_send(&mut ws_tx, Message::Pong(payload), NOSTR_WS_SEND_TIMEOUT).await {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {
                            pong_deadline = None;
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Ok(_)) => {}
                        Some(Err(err)) => {
                            tracing::debug!("Jam Nostr relay {} read error: {err}", ctx.url);
                            break;
                        }
                    }
                }
            }
        }

        let mut after = 0usize;
        ctx.relay_count_tx.send_modify(|c| {
            *c = c.saturating_sub(1);
            ctx.connected_relays.store(*c, Ordering::SeqCst);
            after = *c;
        });
        tracing::debug!("Jam Nostr relay disconnected: {} (active: {after})", ctx.url);

        if *ctx.shut_rx.borrow() {
            return;
        }

        sleep_or_shutdown(&mut ctx.shut_rx, Duration::from_secs(backoff_secs)).await;
        backoff_secs = (backoff_secs * 2).min(15);
    }
}

struct RelayEventMsg(Option<NostrEvent>);

impl<'de> Deserialize<'de> for RelayEventMsg {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = RelayEventMsg;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a NIP-01 relay message array")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let Some(kind) = seq.next_element::<String>()? else {
                    return Ok(RelayEventMsg(None));
                };
                if kind != "EVENT" {
                    while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                    return Ok(RelayEventMsg(None));
                }
                let _sub_id = seq.next_element::<serde::de::IgnoredAny>()?;
                let ev = seq.next_element::<NostrEvent>()?;
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(RelayEventMsg(ev))
            }
        }
        deserializer.deserialize_seq(Visitor)
    }
}

fn handle_relay_text(ctx: &RelayWorkerCtx, raw: &str) {
    let Ok(RelayEventMsg(Some(ev))) = serde_json::from_str::<RelayEventMsg>(raw) else {
        return;
    };
    if ctx.dedup.lock().contains(&ev.id) {
        return;
    }
    let Some(plaintext) = ctx.crypto.open_nostr_event(&ev) else {
        return;
    };
    let Ok(envelope) = serde_json::from_slice::<NostrEnvelope>(&plaintext) else {
        return;
    };
    if !ctx.dedup.lock().insert(ev.id) {
        return;
    }
    if envelope.sender_id() == ctx.self_sender_id {
        return;
    }
    let _ = ctx.incoming_tx.send(envelope);
}

async fn sleep_or_shutdown(shut_rx: &mut watch::Receiver<bool>, dur: Duration) {
    tokio::select! {
        biased;
        _ = shut_rx.changed() => {}
        _ = tokio::time::sleep(dur) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_sync_trims_huge_queue_and_preserves_current_index() {
        let tracks: Vec<Track> = (0..100)
            .map(|i| Track {
                id: format!("t{i}"),
                title: format!("Track {i}"),
                ..Default::default()
            })
            .collect();
        let msg = JamWireMessage::SyncState {
            track: Some(tracks[75].clone()),
            position_secs: 12.0,
            is_playing: true,
            queue: tracks,
            queue_index: 75,
            sent_at_ms: 999,
        };
        let compacted = compact_sync_for_nostr(&msg);
        match compacted {
            JamWireMessage::SyncState {
                queue, queue_index, ..
            } => {
                assert_eq!(queue.len(), NOSTR_QUEUE_WINDOW);
                assert_eq!(queue[queue_index].id, "t75");
            }
            _ => panic!("expected SyncState"),
        }
    }

    #[test]
    fn relay_event_msg_parses_event_and_skips_other_frames() {
        let eose: RelayEventMsg = serde_json::from_str(r#"["EOSE","nj-12345678"]"#).expect("eose");
        assert!(eose.0.is_none());

        let notice: RelayEventMsg =
            serde_json::from_str(r#"["NOTICE","rate limited"]"#).expect("notice");
        assert!(notice.0.is_none());

        let ok: RelayEventMsg = serde_json::from_str(r#"["OK","abcd",true,""]"#).expect("ok");
        assert!(ok.0.is_none());

        let ev_raw = r#" [ "EVENT", "nj-12345678", {"id":"deadbeef","pubkey":"00","created_at":1,"kind":25410,"tags":[],"content":"abc","sig":"11"} ] "#;
        let parsed: RelayEventMsg = serde_json::from_str(ev_raw).expect("event");
        let ev = parsed.0.expect("expected NostrEvent");
        assert_eq!(ev.id, "deadbeef");
        assert_eq!(ev.kind, 25410);
    }

    #[test]
    fn dedup_contains_does_not_insert_or_evict() {
        let mut dedup = EventDedup::new();
        assert!(dedup.insert("valid-0".to_string()));
        assert!(dedup.contains("valid-0"));
        assert!(!dedup.contains("forged-1"));
        assert!(dedup.contains("valid-0"));
    }
}
