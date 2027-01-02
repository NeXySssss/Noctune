use crate::connect::transport::{
    AuthOkPayload, BoxFuture, ConnectTransport, TransportConnectError, TransportConnectParams,
    TransportConnection, TransportEvent, TransportSession,
};
use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use noctune_cache::{
    ConnectConfig, OFFICIAL_UNAVAILABLE_ERROR_RU, relay_pair_url, relay_resolve_url,
    save_connect_config,
};
use noctune_connect_proto::{
    DeviceIdentity, DeviceKind, GroupKey, MAX_FRAME_BYTES, PAIRING_TTL_SECS, PairCreateResponse,
    PairJoinResponse, PairOkResponse, PairPollResponse, PairRequest, PairResultResponse,
    PairingBundle, PubKey32, RoomAssignment, RoomId, RoomIdentity, RoomManifest,
    Spake2Initiator, Spake2Joiner, TrustedDeviceEntry, WireMessage, compute_confirm_a,
    compute_confirm_b, normalize_relay_ws_url, normalize_spake2_code, official_coordinator_pk,
    verify_confirm_a, verify_confirm_b,
};
use parking_lot::RwLock;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use uuid::Uuid;
use zeroize::Zeroizing;

const PRE_AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(6);
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WS_PING_INTERVAL: Duration = Duration::from_secs(10);
const WS_PONG_TIMEOUT: Duration = Duration::from_secs(22);
const WS_SEND_TIMEOUT: Duration = Duration::from_secs(8);
const PAIR_HTTP_TIMEOUT: Duration = Duration::from_secs(18);
const PAIR_RETRY_INITIAL_BACKOFF: Duration = Duration::from_millis(200);
const PAIR_RETRY_MAX_BACKOFF: Duration = Duration::from_secs(2);
const MAX_PAIR_RESPONSE_BYTES: usize = MAX_FRAME_BYTES;
const MAX_RESOLVE_RESPONSE_BYTES: usize = MAX_FRAME_BYTES;

enum BoundedReadError {
    TooLarge(anyhow::Error),
    Io(anyhow::Error),
}

enum PairPostError {
    Transient(anyhow::Error),
    Terminal(anyhow::Error),
}

impl PairPostError {
    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::Transient(err) | Self::Terminal(err) => err,
        }
    }
}

fn is_transient_pair_status(status: reqwest::StatusCode) -> bool {
    status.is_server_error()
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || status == reqwest::StatusCode::REQUEST_TIMEOUT
}

fn next_pair_retry_delay(backoff: &mut Duration) -> Duration {
    let delay = (*backoff).clamp(PAIR_RETRY_INITIAL_BACKOFF, PAIR_RETRY_MAX_BACKOFF);
    *backoff = delay.saturating_mul(2).min(PAIR_RETRY_MAX_BACKOFF);
    delay
}

async fn read_response_bytes_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> std::result::Result<Vec<u8>, BoundedReadError> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(BoundedReadError::TooLarge(anyhow!(
            "Ответ {label} превышает лимит размера ({len} > {max_bytes} байт)"
        )));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|err| BoundedReadError::Io(anyhow!("Ошибка чтения ответа {label}: {err}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(BoundedReadError::TooLarge(anyhow!(
                "Ответ {label} превышает лимит размера ({max_bytes} байт)"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn shared_http_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(PAIR_HTTP_TIMEOUT)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

/// Active host-side 2-round SPAKE2 pairing session created via `POST /v1/pair`.
pub struct Spake2HostSession {
    pub base_url: String,
    pub code: String,
    pub host_token: String,
    pub expires_at_ms: i64,
    initiator: Spake2Initiator,
}

impl std::fmt::Debug for Spake2HostSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spake2HostSession")
            .field("base_url", &self.base_url)
            .field("code", &self.code)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize)]
struct PairErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
}

/// Exponential reconnect backoff that avoids hot-spinning when the official relay is unreachable.
#[derive(Debug, Default)]
pub struct ReconnectBackoff {
    attempt: u32,
    official_unavailable_streak: u32,
}

impl ReconnectBackoff {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
        self.official_unavailable_streak = 0;
    }

    pub fn next_delay(&mut self, err: &TransportConnectError) -> Duration {
        let jitter_ms = (Uuid::new_v4().as_u128() % 450) as u64;
        match err {
            TransportConnectError::OfficialUnavailable(_) => {
                self.official_unavailable_streak = self.official_unavailable_streak.saturating_add(1);
                let base_secs = match self.official_unavailable_streak {
                    1 => 5,
                    2 => 15,
                    _ => 60,
                };
                Duration::from_secs(base_secs) + Duration::from_millis(jitter_ms)
            }
            TransportConnectError::KeyMismatch(_) | TransportConnectError::AuthRejected { .. } => {
                // Auth/key rejections are non-transient; wait conservatively before rechecking.
                Duration::from_secs(60)
            }
            TransportConnectError::Transient(_) => {
                self.official_unavailable_streak = 0;
                self.attempt = self.attempt.saturating_add(1);
                let base_secs = match self.attempt {
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 8,
                    5 => 15,
                    _ => 30,
                };
                Duration::from_secs(base_secs) + Duration::from_millis(jitter_ms)
            }
        }
    }
}

/// WebSocket + HTTP relay transport implementing [`ConnectTransport`] against `noctune-relay`.
pub struct WsRelayTransport {
    config: Arc<RwLock<ConnectConfig>>,
    http: reqwest::Client,
    coordinator_pk_override: Option<PubKey32>,
    persist_tofu_to_disk: bool,
}

impl WsRelayTransport {
    pub fn new(config: ConnectConfig) -> Self {
        crate::init_tls_crypto_provider();
        let http = shared_http_client();
        Self {
            config: Arc::new(RwLock::new(config)),
            http,
            coordinator_pk_override: None,
            persist_tofu_to_disk: true,
        }
    }

    pub fn with_coordinator_pk_override(mut self, pk: Option<PubKey32>) -> Self {
        self.coordinator_pk_override = pk;
        self
    }

    pub fn with_persist_tofu_to_disk(mut self, persist: bool) -> Self {
        self.persist_tofu_to_disk = persist;
        self
    }

    pub fn update_config(&self, config: ConnectConfig) {
        *self.config.write() = config;
    }

    pub fn config(&self) -> ConnectConfig {
        self.config.read().clone()
    }

    pub fn effective_http_base(&self) -> std::result::Result<String, TransportConnectError> {
        let cfg = self.config.read();
        cfg.effective_base_url().ok_or_else(|| {
            if cfg.relay_mode.is_private() {
                TransportConnectError::Transient(
                    "Укажите адрес своего relay-сервера (https:// или wss://)".to_string(),
                )
            } else {
                TransportConnectError::OfficialUnavailable(
                    OFFICIAL_UNAVAILABLE_ERROR_RU.to_string(),
                )
            }
        })
    }

    pub fn effective_ws_url(&self) -> std::result::Result<String, TransportConnectError> {
        let base = self.effective_http_base()?;
        normalize_relay_ws_url(&base)
            .map_err(|e| TransportConnectError::Transient(format!("Некорректный URL relay: {e}")))
    }

    fn verify_pinned_relay_pk(
        &self,
        relay_pk: PubKey32,
    ) -> std::result::Result<(), TransportConnectError> {
        let cfg = self.config.read();
        if !cfg.relay_mode.is_private() {
            return Ok(());
        }
        if let Some(ref pinned_hex) = cfg.pinned_relay_pk {
            let pinned_pk = PubKey32::from_hex(pinned_hex).map_err(|e| {
                TransportConnectError::KeyMismatch(format!("Некорректный pinned_relay_pk: {e}"))
            })?;
            if pinned_pk != relay_pk {
                return Err(TransportConnectError::KeyMismatch(format!(
                    "Relay key mismatch: ожидался {}, получен {}",
                    pinned_pk.to_hex(),
                    relay_pk.to_hex()
                )));
            }
        }
        Ok(())
    }

    fn record_tofu_pin_if_needed(&self, relay_pk: PubKey32) -> std::result::Result<Option<PubKey32>, TransportConnectError> {
        let mut cfg = self.config.write();
        if !cfg.relay_mode.is_private() {
            return Ok(None);
        }
        if let Some(ref pinned_hex) = cfg.pinned_relay_pk {
            let pinned_pk = PubKey32::from_hex(pinned_hex).map_err(|e| {
                TransportConnectError::KeyMismatch(format!("Некорректный pinned_relay_pk: {e}"))
            })?;
            if pinned_pk != relay_pk {
                return Err(TransportConnectError::KeyMismatch(format!(
                    "Relay key mismatch: ожидался {}, получен {}",
                    pinned_pk.to_hex(),
                    relay_pk.to_hex()
                )));
            }
            return Ok(None);
        }

        cfg.pinned_relay_pk = Some(relay_pk.to_hex());
        let updated = cfg.clone();
        drop(cfg);
        if self.persist_tofu_to_disk
            && let Err(err) = save_connect_config(&updated)
        {
            tracing::warn!(error = %err, "Failed to persist TOFU pinned_relay_pk");
        }
        Ok(Some(relay_pk))
    }

    async fn post_pair_classified<T: DeserializeOwned>(
        &self,
        base_url: &str,
        req: &PairRequest,
    ) -> std::result::Result<T, PairPostError> {
        let url = relay_pair_url(base_url).ok_or_else(|| {
            PairPostError::Terminal(anyhow!("Некорректный URL relay для /v1/pair: {base_url}"))
        })?;
        let resp = self
            .http
            .post(&url)
            .timeout(PAIR_HTTP_TIMEOUT)
            .json(req)
            .send()
            .await
            .map_err(|err| {
                let msg = if !self.config.read().relay_mode.is_private() {
                    anyhow!("{OFFICIAL_UNAVAILABLE_ERROR_RU} ({err})")
                } else {
                    anyhow!("Ошибка соединения с /v1/pair: {err}")
                };
                PairPostError::Transient(msg)
            })?;

        let status = resp.status();
        let body_bytes = read_response_bytes_bounded(resp, MAX_PAIR_RESPONSE_BYTES, "/v1/pair")
            .await
            .map_err(|err| match err {
                BoundedReadError::TooLarge(e) => PairPostError::Terminal(e),
                BoundedReadError::Io(e) => PairPostError::Transient(e),
            })?;

        if !status.is_success() {
            let err = if let Ok(err_body) = serde_json::from_slice::<PairErrorBody>(&body_bytes) {
                let code = err_body.error.trim();
                let msg = err_body.message.trim();
                if !msg.is_empty() {
                    anyhow!("{code}: {msg}")
                } else if !code.is_empty() {
                    anyhow!("{code}")
                } else {
                    anyhow!("Relay /v1/pair вернул HTTP {}", status.as_u16())
                }
            } else {
                anyhow!("Relay /v1/pair вернул HTTP {}", status.as_u16())
            };
            return if is_transient_pair_status(status) {
                Err(PairPostError::Transient(err))
            } else {
                Err(PairPostError::Terminal(err))
            };
        }

        serde_json::from_slice::<T>(&body_bytes)
            .context("Некорректный JSON-ответ от /v1/pair")
            .map_err(PairPostError::Terminal)
    }

    async fn post_pair<T: DeserializeOwned>(
        &self,
        base_url: &str,
        req: &PairRequest,
    ) -> Result<T> {
        self.post_pair_classified(base_url, req)
            .await
            .map_err(PairPostError::into_anyhow)
    }

    /// Host Step 1–2: create pairing slot and upload SPAKE2 `pA`.
    pub async fn pair_create_and_offer(&self) -> Result<Spake2HostSession> {
        let base_url = self
            .effective_http_base()
            .map_err(|e| anyhow!("{e}"))?;
        self.pair_create_and_offer_at(&base_url).await
    }

    /// Host Step 1–2 against an explicit relay HTTP base URL.
    pub async fn pair_create_and_offer_at(&self, base_url: &str) -> Result<Spake2HostSession> {
        let created: PairCreateResponse = self.post_pair(base_url, &PairRequest::Create).await?;
        let (initiator, p_a) = Spake2Initiator::start(&created.code)
            .map_err(|e| anyhow!("SPAKE2 init failed: {e}"))?;

        let offer_resp: PairOkResponse = self
            .post_pair(
                base_url,
                &PairRequest::Offer {
                    code: created.code.clone(),
                    host_token: created.host_token.clone(),
                    pake_msg: p_a,
                },
            )
            .await?;
        if !offer_resp.ok {
            anyhow::bail!("Relay rejected SPAKE2 offer");
        }

        let ttl_secs = created.expires_in_secs.clamp(1, PAIRING_TTL_SECS);
        let expires_at_ms = Utc::now()
            .timestamp_millis()
            .saturating_add((ttl_secs as i64).saturating_mul(1000));

        Ok(Spake2HostSession {
            base_url: base_url.to_string(),
            code: created.code,
            host_token: created.host_token,
            expires_at_ms,
            initiator,
        })
    }

    /// Host Step 3: single long-poll call waiting for joiner's `pB` + `confirm_b`,
    /// retrying transient network/timeout/5xx errors with backoff until `session.expires_at_ms`.
    pub async fn pair_poll_once(&self, session: &Spake2HostSession) -> Result<PairPollResponse> {
        let mut backoff = PAIR_RETRY_INITIAL_BACKOFF;
        loop {
            match self
                .post_pair_classified(
                    &session.base_url,
                    &PairRequest::Poll {
                        code: session.code.clone(),
                        host_token: session.host_token.clone(),
                    },
                )
                .await
            {
                Ok(resp) => return Ok(resp),
                Err(PairPostError::Terminal(err)) => return Err(err),
                Err(PairPostError::Transient(err)) => {
                    let remaining_ms = session
                        .expires_at_ms
                        .saturating_sub(Utc::now().timestamp_millis());
                    if remaining_ms <= 0 {
                        return Err(err);
                    }
                    let delay = next_pair_retry_delay(&mut backoff)
                        .min(Duration::from_millis(remaining_ms as u64));
                    tracing::debug!(
                        error = %err,
                        delay_ms = delay.as_millis() as u64,
                        "Transient /v1/pair poll error; retrying"
                    );
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }

    /// Host Step 4: verify `confirm_b` in constant time, sign `DeviceCert`, update `RoomManifest`,
    /// encrypt `PairingBundle` under `Ke`, and post `complete` (or `abort` on confirmation mismatch).
    pub async fn pair_complete(
        &self,
        session: Spake2HostSession,
        poll: &PairPollResponse,
        room: &RoomIdentity,
        group_key: &GroupKey,
        relay_ws_url: &str,
        manifest: &RoomManifest,
    ) -> Result<(TrustedDeviceEntry, RoomManifest)> {
        let p_b = poll
            .p_b
            .ok_or_else(|| anyhow!("SPAKE2 poll response missing pB"))?;
        let confirm_b = poll
            .confirm_b
            .ok_or_else(|| anyhow!("SPAKE2 poll response missing confirm_b"))?;
        let device_pk = poll
            .device_pk
            .ok_or_else(|| anyhow!("SPAKE2 poll response missing device_pk"))?;
        let device_name = poll
            .device_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Noctune".to_string());
        let device_kind = poll.device_kind.unwrap_or(DeviceKind::Unknown);

        let keys = session
            .initiator
            .finish(&p_b)
            .map_err(|e| anyhow!("SPAKE2 finish failed: {e}"))?;

        if !verify_confirm_b(&keys.kcb, &keys.transcript, &confirm_b) {
            let _ = self
                .pair_abort(&session.base_url, &session.code, &session.host_token)
                .await;
            anyhow::bail!("Неверный код подтверждения (SPAKE2 key confirmation failed)");
        }

        let now_ms = Utc::now().timestamp_millis();
        let cert = room
            .sign_device_cert(device_pk, now_ms)
            .map_err(|e| anyhow!("Failed signing DeviceCert: {e}"))?;
        let entry = TrustedDeviceEntry {
            device_pk,
            device_name,
            device_kind,
            cert: cert.clone(),
            added_at_ms: now_ms,
        };

        let mut updated_manifest = manifest.clone();
        updated_manifest
            .trusted_devices
            .retain(|d| d.device_pk != device_pk);
        updated_manifest
            .revoked_pks
            .retain(|pk| *pk != device_pk);
        updated_manifest.trusted_devices.push(entry.clone());
        updated_manifest.manifest_seq = updated_manifest.manifest_seq.saturating_add(1);
        updated_manifest.updated_at_ms = now_ms.max(updated_manifest.updated_at_ms);
        room.sign_manifest(&mut updated_manifest)
            .map_err(|e| anyhow!("Failed signing RoomManifest: {e}"))?;

        let bundle = PairingBundle {
            room_secret: Zeroizing::new(*room.room_secret()),
            group_key: group_key.clone(),
            relay_url: relay_ws_url.to_string(),
            cert,
            manifest: updated_manifest.clone(),
        };
        let (nonce, bundle_ct) = bundle
            .seal(&keys.ke, &keys.transcript)
            .map_err(|e| anyhow!("Failed encrypting PairingBundle: {e}"))?;
        let confirm_a = compute_confirm_a(&keys.kca, &keys.transcript);

        let complete_resp: PairOkResponse = self
            .post_pair(
                &session.base_url,
                &PairRequest::Complete {
                    code: session.code,
                    host_token: session.host_token,
                    nonce,
                    bundle_ct,
                    confirm_a,
                },
            )
            .await?;

        if !complete_resp.ok {
            anyhow::bail!("Relay rejected SPAKE2 complete");
        }

        Ok((entry, updated_manifest))
    }

    pub async fn pair_abort(&self, base_url: &str, code: &str, host_token: &str) -> Result<()> {
        let _: PairOkResponse = self
            .post_pair(
                base_url,
                &PairRequest::Abort {
                    code: code.to_string(),
                    host_token: host_token.to_string(),
                },
            )
            .await?;
        Ok(())
    }

    /// Joiner full 2-round SPAKE2 exchange using the configured active relay URL.
    pub async fn pair_join_with_code(
        &self,
        code: &str,
        device: &DeviceIdentity,
        device_name: &str,
        device_kind: DeviceKind,
    ) -> Result<PairingBundle> {
        let base_url = self
            .effective_http_base()
            .map_err(|e| anyhow!("{e}"))?;
        self.pair_join_with_code_at(&base_url, code, device, device_name, device_kind)
            .await
    }

    /// Joiner full 2-round SPAKE2 exchange against an explicit relay HTTP base URL.
    pub async fn pair_join_with_code_at(
        &self,
        base_url: &str,
        code: &str,
        device: &DeviceIdentity,
        device_name: &str,
        device_kind: DeviceKind,
    ) -> Result<PairingBundle> {
        let norm_code = normalize_spake2_code(code)
            .map_err(|e| anyhow!("Некорректный формат кода: {e}"))?;
        let (joiner, p_b) = Spake2Joiner::start(&norm_code)
            .map_err(|e| anyhow!("SPAKE2 join init failed: {e}"))?;

        let join_resp: PairJoinResponse = self
            .post_pair(
                base_url,
                &PairRequest::Join {
                    code: norm_code.clone(),
                    pake_msg: p_b,
                },
            )
            .await?;

        let keys = joiner
            .finish(&join_resp.p_a)
            .map_err(|e| anyhow!("SPAKE2 key agreement failed: {e}"))?;
        let confirm_b = compute_confirm_b(&keys.kcb, &keys.transcript);

        let clean_name = if device_name.trim().is_empty() {
            "Noctune".to_string()
        } else {
            device_name.trim().chars().take(64).collect()
        };

        let confirm_resp: PairOkResponse = self
            .post_pair(
                base_url,
                &PairRequest::Confirm {
                    code: norm_code.clone(),
                    join_token: join_resp.join_token.clone(),
                    confirm_b,
                    device_pk: device.device_pk,
                    device_name: clean_name,
                    device_kind,
                },
            )
            .await?;
        if !confirm_resp.ok {
            anyhow::bail!("Relay rejected SPAKE2 confirm");
        }

        let deadline = Instant::now() + Duration::from_secs(PAIRING_TTL_SECS + 5);
        let mut backoff = PAIR_RETRY_INITIAL_BACKOFF;
        loop {
            if Instant::now() >= deadline {
                anyhow::bail!("Истекло время ожидания подтверждения от хоста");
            }
            let res: PairResultResponse = match self
                .post_pair_classified(
                    base_url,
                    &PairRequest::Result {
                        code: norm_code.clone(),
                        join_token: join_resp.join_token.clone(),
                    },
                )
                .await
            {
                Ok(r) => {
                    backoff = PAIR_RETRY_INITIAL_BACKOFF;
                    r
                }
                Err(PairPostError::Terminal(err)) => return Err(err),
                Err(PairPostError::Transient(err)) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        anyhow::bail!("Истекло время ожидания подтверждения от хоста: {err}");
                    }
                    let delay = next_pair_retry_delay(&mut backoff).min(remaining);
                    tracing::debug!(
                        error = %err,
                        delay_ms = delay.as_millis() as u64,
                        "Transient /v1/pair result error; retrying"
                    );
                    tokio::time::sleep(delay).await;
                    continue;
                }
            };
            if !res.ready {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    anyhow::bail!("Истекло время ожидания подтверждения от хоста");
                }
                tokio::time::sleep(Duration::from_millis(200).min(remaining)).await;
                continue;
            }

            let nonce = res
                .nonce
                .ok_or_else(|| anyhow!("SPAKE2 result missing nonce"))?;
            let bundle_ct = res
                .bundle_ct
                .ok_or_else(|| anyhow!("SPAKE2 result missing bundle_ct"))?;
            let confirm_a = res
                .confirm_a
                .ok_or_else(|| anyhow!("SPAKE2 result missing confirm_a"))?;

            if !verify_confirm_a(&keys.kca, &keys.transcript, &confirm_a) {
                anyhow::bail!("Неверный код или подтверждение хоста (confirm_a mismatch)");
            }

            let bundle = PairingBundle::open(&keys.ke, &keys.transcript, &nonce, &bundle_ct)
                .map_err(|e| anyhow!("Не удалось расшифровать PairingBundle: {e}"))?;
            return Ok(bundle);
        }
    }
}

impl ConnectTransport for WsRelayTransport {
    fn kind(&self) -> &'static str {
        "ws_relay"
    }

    fn on_config_updated(&self, config: &ConnectConfig) {
        self.update_config(config.clone());
    }

    fn resolve_assignment(
        &self,
        room_id: RoomId,
    ) -> BoxFuture<'_, std::result::Result<RoomAssignment, TransportConnectError>> {
        Box::pin(async move {
            let base = self.effective_http_base()?;
            let is_private = self.config.read().relay_mode.is_private();
            let url = relay_resolve_url(&base, &room_id.to_hex()).ok_or_else(|| {
                TransportConnectError::Transient(format!("Некорректный URL relay: {base}"))
            })?;

            let resp = self
                .http
                .get(&url)
                .timeout(RESOLVE_TIMEOUT)
                .send()
                .await
                .map_err(|err| {
                    tracing::warn!(url = %url, error = %err, "Connect /v1/resolve failed");
                    if is_private {
                        TransportConnectError::Transient(format!(
                            "Relay недоступен ({base}): {err}"
                        ))
                    } else {
                        TransportConnectError::OfficialUnavailable(
                            OFFICIAL_UNAVAILABLE_ERROR_RU.to_string(),
                        )
                    }
                })?;

            if !resp.status().is_success() {
                let code = resp.status().as_u16();
                if !is_private && (code >= 500 || code == 404) {
                    return Err(TransportConnectError::OfficialUnavailable(
                        OFFICIAL_UNAVAILABLE_ERROR_RU.to_string(),
                    ));
                }
                return Err(TransportConnectError::Transient(format!(
                    "Relay /v1/resolve вернул HTTP {code}"
                )));
            }

            let body_bytes =
                read_response_bytes_bounded(resp, MAX_RESOLVE_RESPONSE_BYTES, "/v1/resolve")
                    .await
                    .map_err(|err| {
                        let e = match err {
                            BoundedReadError::TooLarge(e) | BoundedReadError::Io(e) => e,
                        };
                        TransportConnectError::Transient(format!(
                            "Некорректный ответ /v1/resolve: {e}"
                        ))
                    })?;
            let assignment: RoomAssignment =
                serde_json::from_slice(&body_bytes).map_err(|err| {
                    TransportConnectError::Transient(format!(
                        "Некорректный ответ /v1/resolve: {err}"
                    ))
                })?;

            if assignment.room_id != room_id {
                return Err(TransportConnectError::KeyMismatch(
                    "RoomAssignment room_id mismatch".to_string(),
                ));
            }

            let expected_coord_pk = if is_private {
                None
            } else {
                Some(
                    self.coordinator_pk_override
                        .unwrap_or_else(official_coordinator_pk),
                )
            };

            let now_ms = Utc::now().timestamp_millis();
            assignment
                .verify_with_now(expected_coord_pk, now_ms)
                .map_err(|err| {
                    TransportConnectError::KeyMismatch(format!(
                        "Недействительная подпись RoomAssignment: {err}"
                    ))
                })?;

            if is_private {
                self.verify_pinned_relay_pk(assignment.relay_pk)?;
            }

            Ok(assignment)
        })
    }

    fn connect(
        &self,
        assignment: &RoomAssignment,
        params: TransportConnectParams,
    ) -> BoxFuture<'_, std::result::Result<TransportConnection, TransportConnectError>> {
        let assignment = assignment.clone();
        Box::pin(async move {
            let is_private = self.config.read().relay_mode.is_private();
            let ws_url = normalize_relay_ws_url(&assignment.relay_url)
                .or_else(|_| self.effective_ws_url().map_err(|e| noctune_connect_proto::ProtoError::InvalidUrl(e.to_string())))
                .map_err(|e| TransportConnectError::Transient(format!("Некорректный WS URL: {e}")))?;

            let mut ws_config = WebSocketConfig::default();
            ws_config.max_message_size = Some(MAX_FRAME_BYTES);
            ws_config.max_frame_size = Some(MAX_FRAME_BYTES);

            let (ws_stream, _) = tokio::time::timeout(
                WS_CONNECT_TIMEOUT,
                tokio_tungstenite::connect_async_with_config(&ws_url, Some(ws_config), true),
            )
            .await
            .map_err(|_| {
                if is_private {
                    TransportConnectError::Transient(format!(
                        "Таймаут WebSocket подключения к {ws_url}"
                    ))
                } else {
                    TransportConnectError::OfficialUnavailable(
                        OFFICIAL_UNAVAILABLE_ERROR_RU.to_string(),
                    )
                }
            })?
            .map_err(|err| {
                tracing::warn!(ws_url = %ws_url, error = %err, "WS connect failed");
                if is_private {
                    TransportConnectError::Transient(format!(
                        "Ошибка WebSocket подключения к {ws_url}: {err}"
                    ))
                } else {
                    TransportConnectError::OfficialUnavailable(
                        OFFICIAL_UNAVAILABLE_ERROR_RU.to_string(),
                    )
                }
            })?;

            let (mut ws_sink, mut ws_rx) = ws_stream.split();

            // 1. Read AuthChallenge within PRE_AUTH_TIMEOUT (5s)
            let challenge_msg = read_wire_frame_timeout(&mut ws_rx, PRE_AUTH_TIMEOUT)
                .await
                .map_err(|e| {
                    TransportConnectError::Transient(format!(
                        "Не получен AuthChallenge от relay: {e}"
                    ))
                })?;

            let WireMessage::AuthChallenge {
                nonce,
                server_generation,
                server_time_ms: _,
                relay_pk,
            } = challenge_msg
            else {
                return Err(TransportConnectError::Transient(
                    "Ожидался AuthChallenge от relay".to_string(),
                ));
            };

            if relay_pk != assignment.relay_pk {
                return Err(TransportConnectError::KeyMismatch(format!(
                    "Relay key mismatch: AuthChallenge key {} != assignment {}",
                    relay_pk.to_hex(),
                    assignment.relay_pk.to_hex()
                )));
            }

            if let Some(expected) = params.expected_relay_pk
                && expected != relay_pk
            {
                return Err(TransportConnectError::KeyMismatch(format!(
                    "Relay key mismatch: ожидался {}, получен {}",
                    expected.to_hex(),
                    relay_pk.to_hex()
                )));
            }

            if params.allow_tofu {
                self.verify_pinned_relay_pk(relay_pk)?;
            }

            // 2. Sign challenge and send AuthResponse
            let sig = params
                .device_identity
                .sign_auth_challenge(params.room_id, &nonce, server_generation)
                .map_err(|e| {
                    TransportConnectError::Transient(format!(
                        "Ошибка подписи AuthChallenge: {e}"
                    ))
                })?;

            let auth_resp = WireMessage::AuthResponse {
                room_id: params.room_id,
                device_pk: params.device_identity.device_pk,
                device_name: params.device_name,
                device_kind: params.device_kind,
                cert: params.device_cert,
                capabilities: params.capabilities,
                last_playback_epoch: params.last_playback_epoch,
                sig,
            };
            let auth_resp_json = serde_json::to_string(&auth_resp).map_err(|e| {
                TransportConnectError::Transient(format!("Ошибка сериализации AuthResponse: {e}"))
            })?;
            ws_sink
                .send(Message::Text(auth_resp_json.into()))
                .await
                .map_err(|e| {
                    TransportConnectError::Transient(format!(
                        "Не удалось отправить AuthResponse: {e}"
                    ))
                })?;

            // 3. Await AuthOk or AuthError within PRE_AUTH_TIMEOUT
            let auth_reply = read_wire_frame_timeout(&mut ws_rx, PRE_AUTH_TIMEOUT)
                .await
                .map_err(|e| {
                    TransportConnectError::Transient(format!(
                        "Не получен AuthOk от relay: {e}"
                    ))
                })?;

            let auth_ok = match auth_reply {
                WireMessage::AuthOk {
                    server_generation,
                    session_version,
                    active_device_pk,
                    devices,
                    latest_state,
                    manifest_blob,
                    wrapped_key,
                    server_time_ms,
                } => AuthOkPayload {
                    server_generation,
                    session_version,
                    active_device_pk,
                    devices,
                    latest_state,
                    manifest_blob,
                    wrapped_key,
                    server_time_ms,
                },
                WireMessage::AuthError { code, message } => {
                    return Err(TransportConnectError::AuthRejected { code, message });
                }
                other => {
                    return Err(TransportConnectError::Transient(format!(
                        "Неожиданный ответ вместо AuthOk: {other:?}"
                    )));
                }
            };

            let tofu_newly_pinned_pk = if params.allow_tofu {
                self.record_tofu_pin_if_needed(relay_pk)?
            } else {
                None
            };

            // 4. Spawn bidirectional WebSocket session task
            let (outbound_tx, outbound_rx) = mpsc::channel::<WireMessage>(128);
            let (inbound_tx, inbound_rx) = mpsc::channel::<TransportEvent>(256);
            let (close_tx, close_rx) = watch::channel(false);
            let (closed_tx, closed_rx) = watch::channel(false);

            tokio::spawn(run_ws_session_loop(
                ws_sink,
                ws_rx,
                outbound_rx,
                inbound_tx,
                close_rx,
                closed_tx,
            ));

            Ok(TransportConnection {
                auth_ok,
                relay_pk,
                tofu_newly_pinned_pk,
                session: TransportSession::from_channels_with_closed(
                    outbound_tx,
                    inbound_rx,
                    close_tx,
                    closed_rx,
                ),
            })
        })
    }
}

async fn read_wire_frame_timeout<S>(ws_rx: &mut S, timeout: Duration) -> Result<WireMessage>
where
    S: futures_util::Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    tokio::time::timeout(timeout, async {
        while let Some(frame_res) = ws_rx.next().await {
            let frame = frame_res.map_err(|e| anyhow!("WS read error: {e}"))?;
            match frame {
                Message::Text(txt) => {
                    return WireMessage::from_frame_bytes(txt.as_bytes())
                        .map_err(|e| anyhow!("invalid WireMessage text frame: {e}"));
                }
                Message::Binary(bin) => {
                    return WireMessage::from_frame_bytes(&bin)
                        .map_err(|e| anyhow!("invalid WireMessage binary frame: {e}"));
                }
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Close(_) | Message::Frame(_) => {
                    anyhow::bail!("WS closed during handshake");
                }
            }
        }
        anyhow::bail!("WS EOF during handshake")
    })
    .await
    .map_err(|_| anyhow!("WS handshake timeout"))?
}

struct ClosedSignalGuard(Option<watch::Sender<bool>>);

impl ClosedSignalGuard {
    fn mark_closed(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(true);
        }
    }
}

impl Drop for ClosedSignalGuard {
    fn drop(&mut self) {
        self.mark_closed();
    }
}

#[derive(Default)]
struct OutboundPriorityQueue {
    /// Strict FIFO lane for all non-bulk frames (`CommandCritical`, `StateRealtime`,
    /// `Transfer*`, `DeviceSleep`, `Ping`, etc.) so protocol ordering invariants like
    /// `StateSnapshot` -> `TransferBegin` are preserved 100%.
    fast: std::collections::VecDeque<WireMessage>,
    /// Lower-priority FIFO lane for chunked `BulkTransfer` manifests/windows so large
    /// queue transfers never head-of-line block interactive controls.
    bulk: std::collections::VecDeque<WireMessage>,
}

impl OutboundPriorityQueue {
    fn push(&mut self, msg: WireMessage) {
        match msg {
            WireMessage::BulkTransfer(_) => self.bulk.push_back(msg),
            _ => self.fast.push_back(msg),
        }
    }

    fn drain_from(&mut self, rx: &mut mpsc::Receiver<WireMessage>) {
        while let Ok(msg) = rx.try_recv() {
            self.push(msg);
        }
    }

    fn pop(&mut self) -> Option<WireMessage> {
        self.fast.pop_front().or_else(|| self.bulk.pop_front())
    }

    fn is_empty(&self) -> bool {
        self.fast.is_empty() && self.bulk.is_empty()
    }
}

async fn send_wire_to_ws_sink<SinkT>(
    ws_sink: &mut SinkT,
    msg: WireMessage,
    send_timeout: Duration,
) -> Result<(), ()>
where
    SinkT: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let frame = match msg.to_frame_bytes() {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(txt) => Message::Text(txt.into()),
            Err(err) => Message::Binary(err.into_bytes().into()),
        },
        Err(err) => {
            tracing::warn!(error = %err, "Dropping oversized/unserializable outbound WireMessage");
            return Ok(());
        }
    };
    tokio::time::timeout(send_timeout, ws_sink.send(frame))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

async fn drain_outbound_and_close_ws<SinkT>(
    ws_sink: &mut SinkT,
    outbound_rx: &mut mpsc::Receiver<WireMessage>,
    pq: &mut OutboundPriorityQueue,
    send_timeout: Duration,
) where
    SinkT: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    pq.drain_from(outbound_rx);
    while let Some(msg) = pq.pop() {
        if send_wire_to_ws_sink(ws_sink, msg, send_timeout)
            .await
            .is_err()
        {
            return;
        }
        pq.drain_from(outbound_rx);
    }
    let _ = tokio::time::timeout(send_timeout, ws_sink.flush()).await;
    let _ = tokio::time::timeout(send_timeout, ws_sink.send(Message::Close(None))).await;
    let _ = tokio::time::timeout(send_timeout, ws_sink.flush()).await;
}

#[derive(Clone, Copy)]
struct WsSessionTimeouts {
    ping_period: Duration,
    pong_timeout: Duration,
    send_timeout: Duration,
}

impl Default for WsSessionTimeouts {
    fn default() -> Self {
        Self {
            ping_period: WS_PING_INTERVAL,
            pong_timeout: WS_PONG_TIMEOUT,
            send_timeout: WS_SEND_TIMEOUT,
        }
    }
}

async fn run_ws_session_loop<SinkT, StreamT>(
    ws_sink: SinkT,
    ws_rx: StreamT,
    outbound_rx: mpsc::Receiver<WireMessage>,
    inbound_tx: mpsc::Sender<TransportEvent>,
    close_rx: watch::Receiver<bool>,
    closed_tx: watch::Sender<bool>,
) where
    SinkT: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    StreamT: futures_util::Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    run_ws_session_loop_with_timeouts(
        ws_sink,
        ws_rx,
        outbound_rx,
        inbound_tx,
        close_rx,
        closed_tx,
        WsSessionTimeouts::default(),
    )
    .await;
}

async fn run_ws_session_loop_with_timeouts<SinkT, StreamT>(
    mut ws_sink: SinkT,
    mut ws_rx: StreamT,
    mut outbound_rx: mpsc::Receiver<WireMessage>,
    inbound_tx: mpsc::Sender<TransportEvent>,
    mut close_rx: watch::Receiver<bool>,
    closed_tx: watch::Sender<bool>,
    timeouts: WsSessionTimeouts,
) where
    SinkT: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    StreamT: futures_util::Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let WsSessionTimeouts {
        ping_period,
        pong_timeout,
        send_timeout,
    } = timeouts;
    let mut closed_guard = ClosedSignalGuard(Some(closed_tx));
    let session_start = Instant::now();
    let last_inbound_ms = std::sync::atomic::AtomicU64::new(0);
    let (pong_tx, mut pong_rx) = mpsc::channel::<bytes::Bytes>(16);
    let mut close_rx_writer = close_rx.clone();

    // Run writer and reader concurrently via `tokio::select!` on this task so slow or
    // backpressured `BulkTransfer` sends NEVER starve inbound Pause/Seek/Volume/Skip
    // commands, WS `Pong`s, or heartbeat timeout checks.
    let writer_fut = async {
        let mut ping_interval = tokio::time::interval(ping_period);
        ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Skip immediate first tick at t=0
        ping_interval.tick().await;
        let mut pq = OutboundPriorityQueue::default();

        loop {
            if *close_rx_writer.borrow() {
                drain_outbound_and_close_ws(&mut ws_sink, &mut outbound_rx, &mut pq, send_timeout)
                    .await;
                break "local_close".to_string();
            }

            // Always answer peer WS Pings immediately before outbound data/bulk frames.
            if let Ok(payload) = pong_rx.try_recv() {
                if !matches!(
                    tokio::time::timeout(send_timeout, ws_sink.send(Message::Pong(payload))).await,
                    Ok(Ok(()))
                ) {
                    break "pong_send_failed".to_string();
                }
                continue;
            }

            // Pull all queued outbound frames so `CommandCritical` and `StateRealtime` always jump
            // ahead of queued `BulkTransfer` manifest chunks without blocking reads.
            pq.drain_from(&mut outbound_rx);
            if let Some(msg) = pq.pop() {
                if send_wire_to_ws_sink(&mut ws_sink, msg, send_timeout)
                    .await
                    .is_err()
                {
                    break "ws_send_failed".to_string();
                }
                if !pq.is_empty() {
                    continue;
                }
            }

            tokio::select! {
                biased;
                changed = close_rx_writer.changed() => {
                    if *close_rx_writer.borrow() || changed.is_err() {
                        drain_outbound_and_close_ws(&mut ws_sink, &mut outbound_rx, &mut pq, send_timeout).await;
                        break "local_close".to_string();
                    }
                }
                maybe_pong = pong_rx.recv() => {
                    if let Some(payload) = maybe_pong
                        && !matches!(
                            tokio::time::timeout(send_timeout, ws_sink.send(Message::Pong(payload))).await,
                            Ok(Ok(()))
                        )
                    {
                        break "pong_send_failed".to_string();
                    }
                }
                _ = ping_interval.tick() => {
                    let elapsed_ms = session_start.elapsed().as_millis() as u64;
                    let since_in_ms = elapsed_ms.saturating_sub(
                        last_inbound_ms.load(std::sync::atomic::Ordering::Acquire),
                    );
                    if Duration::from_millis(since_in_ms) >= pong_timeout {
                        break "pong_timeout".to_string();
                    }
                    let ping = WireMessage::Ping {
                        client_ms: Utc::now().timestamp_millis(),
                    };
                    if send_wire_to_ws_sink(&mut ws_sink, ping, send_timeout).await.is_err() {
                        break "ping_send_failed".to_string();
                    }
                }
                maybe_out = outbound_rx.recv() => {
                    let Some(msg) = maybe_out else {
                        let _ = tokio::time::timeout(send_timeout, ws_sink.flush()).await;
                        let _ = tokio::time::timeout(send_timeout, ws_sink.send(Message::Close(None))).await;
                        let _ = tokio::time::timeout(send_timeout, ws_sink.flush()).await;
                        break "outbound_dropped".to_string();
                    };
                    pq.push(msg);
                    pq.drain_from(&mut outbound_rx);
                    if let Some(first) = pq.pop()
                        && send_wire_to_ws_sink(&mut ws_sink, first, send_timeout).await.is_err()
                    {
                        break "ws_send_failed".to_string();
                    }
                }
            }
        }
    };

    let reader_fut = async {
        loop {
            tokio::select! {
                biased;
                changed = close_rx.changed() => {
                    if *close_rx.borrow() || changed.is_err() {
                        // Let writer_fut drain outbound frames and send WS Close cleanly.
                        std::future::pending::<()>().await;
                    }
                }
                maybe_in = ws_rx.next() => {
                    let Some(frame_res) = maybe_in else {
                        break "ws_eof".to_string();
                    };
                    let frame = match frame_res {
                        Ok(f) => f,
                        Err(err) => {
                            break format!("ws_read_error: {err}");
                        }
                    };
                    last_inbound_ms.store(
                        session_start.elapsed().as_millis() as u64,
                        std::sync::atomic::Ordering::Release,
                    );
                    match frame {
                        Message::Text(txt) => {
                            match WireMessage::from_frame_bytes(txt.as_bytes()) {
                                Ok(msg) => {
                                    if inbound_tx.send(TransportEvent::Message(Box::new(msg))).await.is_err() {
                                        break "engine_dropped".to_string();
                                    }
                                }
                                Err(err) => {
                                    tracing::debug!(error = %err, "Ignoring invalid WireMessage text frame");
                                }
                            }
                        }
                        Message::Binary(bin) => {
                            match WireMessage::from_frame_bytes(&bin) {
                                Ok(msg) => {
                                    if inbound_tx.send(TransportEvent::Message(Box::new(msg))).await.is_err() {
                                        break "engine_dropped".to_string();
                                    }
                                }
                                Err(err) => {
                                    tracing::debug!(error = %err, "Ignoring invalid WireMessage binary frame");
                                }
                            }
                        }
                        Message::Ping(payload) => {
                            // Never block reader if writer is backpressured.
                            let _ = pong_tx.try_send(payload);
                        }
                        Message::Pong(_) => {}
                        Message::Close(_) | Message::Frame(_) => {
                            break "ws_remote_close".to_string();
                        }
                    }
                }
            }
        }
    };

    let close_reason: String = tokio::select! {
        r = writer_fut => r,
        r = reader_fut => r,
    };

    closed_guard.mark_closed();
    let _ = inbound_tx
        .send(TransportEvent::Closed {
            reason: close_reason,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn ws_session_loop_drains_outbound_messages_before_sending_close() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let (_sink, mut rx) = ws.split();
            let mut received = Vec::new();
            let mut saw_close = false;
            while let Some(frame_res) = rx.next().await {
                match frame_res.unwrap() {
                    Message::Text(txt) => {
                        let msg = WireMessage::from_frame_bytes(txt.as_bytes()).unwrap();
                        received.push(msg);
                    }
                    Message::Close(_) => {
                        saw_close = true;
                        break;
                    }
                    _ => {}
                }
            }
            (received, saw_close)
        });

        let (client_ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        let (ws_sink, ws_rx) = client_ws.split();
        let (outbound_tx, outbound_rx) = mpsc::channel::<WireMessage>(16);
        let (inbound_tx, _inbound_rx) = mpsc::channel::<TransportEvent>(16);
        let (close_tx, close_rx) = watch::channel(false);
        let (closed_tx, closed_rx) = watch::channel(false);

        tokio::spawn(run_ws_session_loop(
            ws_sink,
            ws_rx,
            outbound_rx,
            inbound_tx,
            close_rx,
            closed_tx,
        ));

        let session = TransportSession::from_channels_with_closed(
            outbound_tx,
            mpsc::channel(1).1,
            close_tx,
            closed_rx,
        );
        let dev_pk = PubKey32([42u8; 32]);
        session
            .try_send(WireMessage::DeviceSleep { device_pk: dev_pk })
            .unwrap();
        session.close_and_wait(Duration::from_secs(2)).await;

        let (received, saw_close) = tokio::time::timeout(Duration::from_secs(2), server_task)
            .await
            .unwrap()
            .unwrap();
        assert!(saw_close, "server must observe WS Close frame");
        assert!(
            matches!(
                received.as_slice(),
                [WireMessage::DeviceSleep { device_pk: pk }] if *pk == dev_pk
            ),
            "DeviceSleep must be drained & flushed before WS Close: {received:?}"
        );
    }

    #[tokio::test]
    async fn ws_session_loop_disconnects_on_pong_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // Silent peer that accepts WS and never replies to Ping.
        let _silent_server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let (_sink, mut rx) = ws.split();
            while let Some(Ok(_)) = rx.next().await {}
        });

        let (client_ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        let (ws_sink, ws_rx) = client_ws.split();
        let (_outbound_tx, outbound_rx) = mpsc::channel::<WireMessage>(8);
        let (inbound_tx, mut inbound_rx) = mpsc::channel::<TransportEvent>(8);
        let (_close_tx, close_rx) = watch::channel(false);
        let (closed_tx, _closed_rx) = watch::channel(false);

        tokio::spawn(run_ws_session_loop_with_timeouts(
            ws_sink,
            ws_rx,
            outbound_rx,
            inbound_tx,
            close_rx,
            closed_tx,
            WsSessionTimeouts {
                ping_period: Duration::from_millis(20),
                pong_timeout: Duration::from_millis(55),
                send_timeout: Duration::from_secs(2),
            },
        ));

        let ev = tokio::time::timeout(Duration::from_secs(2), inbound_rx.recv())
            .await
            .expect("must time out silent peer quickly")
            .expect("must emit Closed event");
        match ev {
            TransportEvent::Closed { reason } => {
                assert_eq!(reason, "pong_timeout");
            }
            other => panic!("expected Closed(pong_timeout), got {other:?}"),
        }
    }

    #[test]
    fn outbound_priority_queue_sends_critical_and_realtime_ahead_of_bulk() {
        use noctune_connect_proto::{E2eEnvelope, E2ePayload, GroupKey, RoomId};

        let key = GroupKey::from_bytes(1, [7u8; 32]);
        let pk = PubKey32([9u8; 32]);
        let room = RoomId::from_pubkey(pk);
        let mk_env = |seq: u64| {
            E2eEnvelope::seal(
                room,
                &key,
                pk,
                1,
                seq,
                &E2ePayload::RequestQueueManifest {
                    cmd_id: [seq as u8; 16],
                    expected_rev: seq,
                },
            )
            .unwrap()
        };

        let mut pq = OutboundPriorityQueue::default();
        pq.push(WireMessage::BulkTransfer(mk_env(1)));
        pq.push(WireMessage::BulkTransfer(mk_env(2)));
        pq.push(WireMessage::StateRealtime(mk_env(3)));
        pq.push(WireMessage::CommandCritical(mk_env(4)));

        // Fast lane preserves strict FIFO between StateRealtime and CommandCritical while
        // jumping ahead of queued BulkTransfer manifest chunks.
        assert!(matches!(pq.pop(), Some(WireMessage::StateRealtime(_))));
        assert!(matches!(pq.pop(), Some(WireMessage::CommandCritical(_))));
        assert!(matches!(pq.pop(), Some(WireMessage::BulkTransfer(e)) if e.sender_seq == 1));
        assert!(matches!(pq.pop(), Some(WireMessage::BulkTransfer(e)) if e.sender_seq == 2));
        assert!(pq.pop().is_none());
    }

    #[tokio::test]
    async fn ws_session_loop_receives_inbound_while_bulk_sink_is_stalled() {
        use std::pin::Pin;
        use std::task::{Context, Poll};

        struct StalledSink {
            release: std::sync::Arc<tokio::sync::Notify>,
            entered: std::sync::Arc<tokio::sync::Notify>,
            did_stall: bool,
        }

        impl futures_util::Sink<Message> for StalledSink {
            type Error = tokio_tungstenite::tungstenite::Error;

            fn poll_ready(
                mut self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Result<(), Self::Error>> {
                if !self.did_stall {
                    self.did_stall = true;
                    self.entered.notify_one();
                }
                let _ = &self.release;
                Poll::Pending
            }

            fn start_send(self: Pin<&mut Self>, _item: Message) -> Result<(), Self::Error> {
                Ok(())
            }

            fn poll_flush(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Result<(), Self::Error>> {
                Poll::Pending
            }

            fn poll_close(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Result<(), Self::Error>> {
                Poll::Ready(Ok(()))
            }
        }

        let entered = std::sync::Arc::new(tokio::sync::Notify::new());
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let sink = StalledSink {
            entered: entered.clone(),
            release: release.clone(),
            did_stall: false,
        };
        let (ws_in_tx, ws_in_rx) =
            mpsc::channel::<Result<Message, tokio_tungstenite::tungstenite::Error>>(4);
        let ws_rx = futures_util::stream::unfold(ws_in_rx, |mut rx| async {
            rx.recv().await.map(|item| (item, rx))
        });
        let ws_rx = Box::pin(ws_rx);

        let (outbound_tx, outbound_rx) = mpsc::channel::<WireMessage>(8);
        let (inbound_tx, mut inbound_rx) = mpsc::channel::<TransportEvent>(8);
        let (_close_tx, close_rx) = watch::channel(false);
        let (closed_tx, _closed_rx) = watch::channel(false);

        tokio::spawn(run_ws_session_loop_with_timeouts(
            sink,
            ws_rx,
            outbound_rx,
            inbound_tx,
            close_rx,
            closed_tx,
            WsSessionTimeouts {
                ping_period: Duration::from_secs(30),
                pong_timeout: Duration::from_secs(60),
                send_timeout: Duration::from_secs(10),
            },
        ));

        // Queue a bulk frame that permanently stalls `ws_sink.send`.
        let key = noctune_connect_proto::GroupKey::from_bytes(1, [3u8; 32]);
        let pk = PubKey32([4u8; 32]);
        let env = noctune_connect_proto::E2eEnvelope::seal(
            noctune_connect_proto::RoomId::from_pubkey(pk),
            &key,
            pk,
            1,
            1,
            &noctune_connect_proto::E2ePayload::RequestQueueManifest {
                cmd_id: [1u8; 16],
                expected_rev: 1,
            },
        )
        .unwrap();
        outbound_tx
            .send(WireMessage::BulkTransfer(env))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .expect("writer must enter stalled sink");

        // Now deliver an inbound frame — reader MUST receive it immediately (<100ms).
        let pong_json = serde_json::to_string(&WireMessage::Pong {
            client_ms: 1,
            server_ms: 2,
        })
        .unwrap();
        let t0 = Instant::now();
        ws_in_tx
            .send(Ok(Message::Text(pong_json.into())))
            .await
            .unwrap();
        let ev = tokio::time::timeout(Duration::from_millis(200), inbound_rx.recv())
            .await
            .expect("inbound must NOT starve behind stalled bulk send")
            .expect("event expected");
        assert!(matches!(
            ev,
            TransportEvent::Message(ref m) if matches!(m.as_ref(), WireMessage::Pong { .. })
        ));
        assert!(
            t0.elapsed() < Duration::from_millis(100),
            "inbound delivery took {:?}",
            t0.elapsed()
        );
    }

    #[test]
    fn pair_retry_classification_and_backoff_bounds() {
        assert!(is_transient_pair_status(reqwest::StatusCode::INTERNAL_SERVER_ERROR));
        assert!(is_transient_pair_status(reqwest::StatusCode::BAD_GATEWAY));
        assert!(is_transient_pair_status(reqwest::StatusCode::SERVICE_UNAVAILABLE));
        assert!(is_transient_pair_status(reqwest::StatusCode::TOO_MANY_REQUESTS));
        assert!(is_transient_pair_status(reqwest::StatusCode::REQUEST_TIMEOUT));
        assert!(!is_transient_pair_status(reqwest::StatusCode::BAD_REQUEST));
        assert!(!is_transient_pair_status(reqwest::StatusCode::UNAUTHORIZED));
        assert!(!is_transient_pair_status(reqwest::StatusCode::FORBIDDEN));
        assert!(!is_transient_pair_status(reqwest::StatusCode::NOT_FOUND));
        assert!(!is_transient_pair_status(reqwest::StatusCode::CONFLICT));
        assert!(!is_transient_pair_status(reqwest::StatusCode::GONE));

        let mut backoff = PAIR_RETRY_INITIAL_BACKOFF;
        assert_eq!(next_pair_retry_delay(&mut backoff), Duration::from_millis(200));
        assert_eq!(next_pair_retry_delay(&mut backoff), Duration::from_millis(400));
        assert_eq!(next_pair_retry_delay(&mut backoff), Duration::from_millis(800));
        assert_eq!(next_pair_retry_delay(&mut backoff), Duration::from_millis(1600));
        assert_eq!(next_pair_retry_delay(&mut backoff), Duration::from_secs(2));
        assert_eq!(next_pair_retry_delay(&mut backoff), Duration::from_secs(2));
    }

    #[test]
    fn verify_pinned_relay_pk_does_not_suppress_tofu_pin_return() {
        let cfg = ConnectConfig {
            relay_mode: noctune_cache::ConnectRelayMode::Private,
            pinned_relay_pk: None,
            ..Default::default()
        };
        let transport = WsRelayTransport::new(cfg).with_persist_tofu_to_disk(false);
        let pk = PubKey32([7u8; 32]);
        let other = PubKey32([8u8; 32]);

        // Read-only verify before AuthOk does not write `pinned_relay_pk`.
        assert!(transport.verify_pinned_relay_pk(pk).is_ok());
        assert!(transport.config().pinned_relay_pk.is_none());

        // First TOFU pin returns `Some(pk)` so ConnectEngine persists it.
        assert_eq!(transport.record_tofu_pin_if_needed(pk).unwrap(), Some(pk));
        assert_eq!(
            transport.config().pinned_relay_pk.as_deref(),
            Some(pk.to_hex().as_str())
        );
        // Subsequent pin checks succeed with `Ok(None)` and reject mismatched keys.
        assert!(transport.verify_pinned_relay_pk(pk).is_ok());
        assert!(matches!(
            transport.verify_pinned_relay_pk(other),
            Err(TransportConnectError::KeyMismatch(_))
        ));
        assert_eq!(transport.record_tofu_pin_if_needed(pk).unwrap(), None);
        assert!(matches!(
            transport.record_tofu_pin_if_needed(other),
            Err(TransportConnectError::KeyMismatch(_))
        ));
    }
}
