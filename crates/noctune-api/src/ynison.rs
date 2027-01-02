use anyhow::Result;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};
use uuid::Uuid;

const YNISON_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const YNISON_IO_TIMEOUT: Duration = Duration::from_secs(5);
const YNISON_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

async fn recv_text_frame<S>(ws: &mut S, timeout_dur: Duration, label: &str) -> Result<String>
where
    S: Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Sink<Message>
        + Unpin,
{
    let deadline = tokio::time::Instant::now() + timeout_dur;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            anyhow::bail!("{label}: timed out waiting for text frame");
        }
        let next = tokio::time::timeout(remaining, ws.next())
            .await
            .map_err(|_| anyhow::anyhow!("{label}: timed out waiting for text frame"))?;
        match next {
            Some(Ok(Message::Text(txt))) => return Ok(txt.to_string()),
            Some(Ok(Message::Ping(payload))) => {
                let pong_remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if !pong_remaining.is_zero() {
                    let _ =
                        tokio::time::timeout(pong_remaining, ws.send(Message::Pong(payload))).await;
                }
            }
            Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_))) => continue,
            Some(Ok(Message::Binary(bin))) => {
                let txt = std::str::from_utf8(&bin)
                    .map_err(|e| anyhow::anyhow!("{label}: invalid UTF-8 binary frame: {e}"))?;
                return Ok(txt.to_string());
            }
            Some(Ok(Message::Close(frame))) => {
                anyhow::bail!("{label}: closed early ({frame:?})");
            }
            Some(Err(e)) => {
                anyhow::bail!("{label}: websocket error: {e}");
            }
            None => {
                anyhow::bail!("{label}: closed early");
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct YnisonSnapshot {
    pub active_device_name: Option<String>,
    pub active_device_id: Option<String>,
    pub current_track_id: Option<String>,
    pub progress_ms: u64,
    pub paused: bool,
    pub device_count: usize,
}

#[derive(Debug, Clone)]
pub struct YnisonClient {
    token: String,
    device_id: String,
}

impl YnisonClient {
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            device_id: format!("noctune-{}", &Uuid::new_v4().to_string()[..12]),
        }
    }

    fn build_ws_proto(&self, redirect_ticket: Option<&str>) -> String {
        let device_info = json!({
            "app_name": "YandexMusicDesktop",
            "type": 1
        })
        .to_string();
        let mut map = serde_json::Map::new();
        map.insert("Ynison-Device-Id".into(), json!(self.device_id));
        map.insert("Ynison-Device-Info".into(), json!(device_info));
        map.insert("Authorization".into(), json!(format!("OAuth {}", self.token)));
        if let Some(ticket) = redirect_ticket {
            map.insert("Ynison-Redirect-Ticket".into(), json!(ticket));
        }
        let encoded = serde_json::Value::Object(map).to_string();
        format!("Bearer, v2, {}", encoded)
    }

    /// Fetch redirect ticket & hub host from Ynison redirector, then open a brief sync handshake
    /// to read the active device state (and optionally publish ours).
    pub async fn pull_state(&self) -> Result<YnisonSnapshot> {
        let redirect_url =
            "wss://ynison.music.yandex.ru/redirector.YnisonRedirectService/GetRedirectToYnison";
        let mut req = redirect_url.into_client_request()?;
        req.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            HeaderValue::from_str(&self.build_ws_proto(None))?,
        );
        req.headers_mut()
            .insert("Origin", HeaderValue::from_static("https://music.yandex.ru"));

        let (mut ws, _) = tokio::time::timeout(
            YNISON_CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async(req),
        )
        .await
        .map_err(|_| anyhow::anyhow!("Ynison redirector connect timed out"))??;
        let redirect_text = recv_text_frame(&mut ws, YNISON_IO_TIMEOUT, "Ynison redirector").await;
        let _ = tokio::time::timeout(YNISON_CLOSE_TIMEOUT, ws.close(None)).await;
        let redirect_json: serde_json::Value = serde_json::from_str(&redirect_text?)
            .map_err(|e| anyhow::anyhow!("Invalid Ynison redirector JSON: {e}"))?;
        let host = redirect_json
            .get("host")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing Ynison hub host"))?;
        let ticket = redirect_json
            .get("redirect_ticket")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing Ynison redirect_ticket"))?;

        let hub_url = format!("wss://{host}/ynison_state.YnisonStateService/PutYnisonState");
        let mut hub_req = hub_url.into_client_request()?;
        hub_req.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            HeaderValue::from_str(&self.build_ws_proto(Some(ticket)))?,
        );
        hub_req
            .headers_mut()
            .insert("Origin", HeaderValue::from_static("https://music.yandex.ru"));

        let (mut hub_ws, _) = tokio::time::timeout(
            YNISON_CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async(hub_req),
        )
        .await
        .map_err(|_| anyhow::anyhow!("Ynison hub connect timed out"))??;

        let now_ms = chrono::Utc::now().timestamp_millis();
        let hello = json!({
            "update_full_state": {
                "player_state": {
                    "player_queue": {
                        "current_playable_index": -1,
                        "entity_id": "",
                        "entity_type": "VARIOUS",
                        "playable_list": [],
                        "options": { "repeat_mode": "NONE" },
                        "entity_context": "BASED_ON_ENTITY_BY_DEFAULT",
                        "version": { "device_id": self.device_id, "version": 0, "timestamp_ms": 0 }
                    },
                    "status": {
                        "duration_ms": 0,
                        "paused": true,
                        "playback_speed": 1.0,
                        "progress_ms": 0,
                        "version": { "device_id": self.device_id, "version": 0, "timestamp_ms": 0 }
                    }
                },
                "device": {
                    "capabilities": {
                        "can_be_player": true,
                        "can_be_remote_controller": true,
                        "volume_granularity": 100
                    },
                    "info": {
                        "device_id": self.device_id,
                        "type": "WEB",
                        "title": "Noctune",
                        "app_name": "YandexMusicDesktop"
                    },
                    "volume_info": { "volume": 0.5 },
                    "is_shadow": true
                },
                "is_currently_active": false
            },
            "rid": Uuid::new_v4().to_string(),
            "player_action_timestamp_ms": now_ms,
            "activity_interception_type": "DO_NOT_INTERCEPT_BY_DEFAULT"
        });
        tokio::time::timeout(
            YNISON_IO_TIMEOUT,
            hub_ws.send(Message::Text(hello.to_string().into())),
        )
        .await
        .map_err(|_| anyhow::anyhow!("Ynison hub send timed out"))??;

        let reply_result = recv_text_frame(&mut hub_ws, YNISON_IO_TIMEOUT, "Ynison hub").await;
        let _ = tokio::time::timeout(YNISON_CLOSE_TIMEOUT, hub_ws.close(None)).await;
        let reply_text = reply_result?;
        let v: serde_json::Value = serde_json::from_str(&reply_text)
            .map_err(|e| anyhow::anyhow!("Invalid Ynison hub JSON: {e}"))?;
        Ok(parse_ynison_state(&v))
    }
}

fn parse_ynison_state(v: &serde_json::Value) -> YnisonSnapshot {
    let mut snap = YnisonSnapshot::default();
    if let Some(devs) = v.get("devices").and_then(|d| d.as_array()) {
        snap.device_count = devs.len();
        let active_id = v
            .get("active_device_id_optional")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        snap.active_device_id = active_id.clone();
        for d in devs {
            let id = d.pointer("/info/device_id").and_then(|x| x.as_str());
            if active_id.as_deref() == id {
                snap.active_device_name = d
                    .pointer("/info/title")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
            }
        }
    }
    if let Some(status) = v.pointer("/player_state/status") {
        snap.paused = status.get("paused").and_then(|x| x.as_bool()).unwrap_or(true);
        snap.progress_ms = status
            .get("progress_ms")
            .and_then(|x| x.as_str().and_then(|s| s.parse().ok()).or_else(|| x.as_u64()))
            .unwrap_or(0);
    }
    if let Some(pq) = v.pointer("/player_state/player_queue") {
        let idx = pq
            .get("current_playable_index")
            .and_then(|x| x.as_i64())
            .unwrap_or(-1);
        if idx >= 0
            && let Some(list) = pq.get("playable_list").and_then(|x| x.as_array())
                && let Some(item) = list.get(idx as usize) {
                    snap.current_track_id = item
                        .get("playable_id")
                        .and_then(|x| x.as_str())
                        .map(str::to_string);
                }
    }
    snap
}
