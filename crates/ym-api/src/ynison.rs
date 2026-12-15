use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};
use uuid::Uuid;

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
            device_id: format!("ym-native-{}", &Uuid::new_v4().to_string()[..12]),
        }
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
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

        let (mut ws, _) = tokio_tungstenite::connect_async(req).await?;
        let msg = ws
            .next()
            .await
            .ok_or_else(|| anyhow::anyhow!("Ynison redirector closed early"))??;
        let redirect_json: serde_json::Value = serde_json::from_str(msg.to_text()?)?;
        let host = redirect_json
            .get("host")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing Ynison hub host"))?;
        let ticket = redirect_json
            .get("redirect_ticket")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing Ynison redirect_ticket"))?;
        let _ = ws.close(None).await;

        let hub_url = format!("wss://{host}/ynison_state.YnisonStateService/PutYnisonState");
        let mut hub_req = hub_url.into_client_request()?;
        hub_req.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            HeaderValue::from_str(&self.build_ws_proto(Some(ticket)))?,
        );
        hub_req
            .headers_mut()
            .insert("Origin", HeaderValue::from_static("https://music.yandex.ru"));

        let (mut hub_ws, _) = tokio_tungstenite::connect_async(hub_req).await?;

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
                        "title": "Yandex Music Native (Linux)",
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
        hub_ws.send(Message::Text(hello.to_string().into())).await?;

        let mut snap = YnisonSnapshot::default();
        if let Some(Ok(reply)) =
            tokio::time::timeout(std::time::Duration::from_secs(5), hub_ws.next())
                .await
                .ok()
                .flatten()
        {
            if let Ok(txt) = reply.to_text() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(txt) {
                    snap = parse_ynison_state(&v);
                }
            }
        }
        let _ = hub_ws.close(None).await;
        Ok(snap)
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
        if idx >= 0 {
            if let Some(list) = pq.get("playable_list").and_then(|x| x.as_array()) {
                if let Some(item) = list.get(idx as usize) {
                    snap.current_track_id = item
                        .get("playable_id")
                        .and_then(|x| x.as_str())
                        .map(str::to_string);
                }
            }
        }
    }
    snap
}
