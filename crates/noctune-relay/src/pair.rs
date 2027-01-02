use noctune_connect_proto::{
    DeviceKind, PAIRING_TTL_SECS, PairCreateResponse, PairJoinResponse, PairOkResponse,
    PairPollResponse, PairRequest, PairResultResponse, PubKey32, format_spake2_code,
    generate_spake2_code, normalize_spake2_code, validate_sec1_compressed_point,
};
use parking_lot::Mutex;
use rand::Rng;
use rand::rngs::SysRng;
use rand::rand_core::UnwrapErr;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::Notify;

pub const PAIRING_TTL: Duration = Duration::from_secs(PAIRING_TTL_SECS);
pub const PAIRING_POLL_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_PAIRING_SLOTS: usize = 4096;
pub const DEFAULT_MAX_SLOTS_PER_IP: usize = 8;
pub const MAX_PAIRING_BUNDLE_CT_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone)]
pub struct PairHttpResponse {
    pub status: u16,
    pub body: serde_json::Value,
}

impl PairHttpResponse {
    fn ok<T: serde::Serialize>(body: &T) -> Self {
        Self {
            status: 200,
            body: serde_json::to_value(body).unwrap_or_else(|_| serde_json::json!({ "ok": true })),
        }
    }

    fn err(status: u16, code: &str, message: &str) -> Self {
        Self {
            status,
            body: serde_json::json!({
                "error": code,
                "message": message,
            }),
        }
    }
}

struct PairingSlot {
    creator_ip: IpAddr,
    host_token: [u8; 16],
    join_token: Option<[u8; 16]>,
    p_a: Option<[u8; 33]>,
    p_b: Option<[u8; 33]>,
    confirm_b: Option<[u8; 32]>,
    device_pk: Option<PubKey32>,
    device_name: Option<String>,
    device_kind: Option<DeviceKind>,
    nonce: Option<[u8; 24]>,
    bundle_ct: Option<Vec<u8>>,
    confirm_a: Option<[u8; 32]>,
    join_attempted: bool,
    expires_at: Instant,
    notify_host: Arc<Notify>,
    notify_joiner: Arc<Notify>,
}

#[derive(Clone)]
pub struct PairingManager {
    slots: Arc<Mutex<HashMap<String, PairingSlot>>>,
    max_slots_per_ip: usize,
}

impl Default for PairingManager {
    fn default() -> Self {
        Self::with_max_slots_per_ip(DEFAULT_MAX_SLOTS_PER_IP)
    }
}

impl PairingManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_slots_per_ip(max_slots_per_ip: usize) -> Self {
        Self {
            slots: Arc::new(Mutex::new(HashMap::new())),
            max_slots_per_ip: max_slots_per_ip.max(1),
        }
    }

    pub fn active_slots(&self) -> usize {
        let mut slots = self.slots.lock();
        let now = Instant::now();
        slots.retain(|_, s| s.expires_at > now);
        slots.len()
    }

    #[cfg(test)]
    pub(crate) fn expire_slot_for_test(&self, code: &str) {
        if let Ok(norm) = normalize_spake2_code(code) {
            let mut slots = self.slots.lock();
            if let Some(slot) = slots.get_mut(&norm) {
                slot.expires_at = Instant::now() - Duration::from_secs(1);
            }
        }
    }

    pub async fn handle(&self, req: PairRequest) -> PairHttpResponse {
        self.handle_for_ip(req, IpAddr::V4(Ipv4Addr::UNSPECIFIED))
            .await
    }

    pub async fn handle_for_ip(&self, req: PairRequest, client_ip: IpAddr) -> PairHttpResponse {
        match req {
            PairRequest::Create => self.handle_create(client_ip),
            PairRequest::Offer {
                code,
                host_token,
                pake_msg,
            } => self.handle_offer(&code, &host_token, pake_msg),
            PairRequest::Join { code, pake_msg } => self.handle_join(&code, pake_msg),
            PairRequest::Confirm {
                code,
                join_token,
                confirm_b,
                device_pk,
                device_name,
                device_kind,
            } => self.handle_confirm(
                &code,
                &join_token,
                confirm_b,
                device_pk,
                device_name,
                device_kind,
            ),
            PairRequest::Poll { code, host_token } => self.handle_poll(&code, &host_token).await,
            PairRequest::Complete {
                code,
                host_token,
                nonce,
                bundle_ct,
                confirm_a,
            } => self.handle_complete(&code, &host_token, nonce, bundle_ct, confirm_a),
            PairRequest::Result { code, join_token } => {
                self.handle_result(&code, &join_token).await
            }
            PairRequest::Abort { code, host_token } => self.handle_abort(&code, &host_token),
        }
    }

    fn handle_create(&self, creator_ip: IpAddr) -> PairHttpResponse {
        let now = Instant::now();
        let mut slots = self.slots.lock();
        slots.retain(|_, s| s.expires_at > now);

        if slots.len() >= MAX_PAIRING_SLOTS {
            return PairHttpResponse::err(
                503,
                "pairing_slots_full",
                "too many active pairing sessions",
            );
        }
        let ip_active = slots
            .values()
            .filter(|s| s.creator_ip == creator_ip)
            .count();
        if ip_active >= self.max_slots_per_ip {
            return PairHttpResponse::err(
                429,
                "too_many_pairing_slots",
                "per-IP active pairing slot limit reached",
            );
        }

        let mut normalized = String::new();
        for _ in 0..16 {
            let formatted = generate_spake2_code();
            if let Ok(cand) = normalize_spake2_code(&formatted)
                && !slots.contains_key(&cand)
            {
                normalized = cand;
                break;
            }
        }
        if normalized.is_empty() {
            return PairHttpResponse::err(
                503,
                "code_generation_failed",
                "failed to allocate unique pairing code",
            );
        }

        let mut host_token = [0u8; 16];
        UnwrapErr(SysRng).fill_bytes(&mut host_token);
        let host_token_hex = encode_hex(&host_token);

        slots.insert(
            normalized.clone(),
            PairingSlot {
                creator_ip,
                host_token,
                join_token: None,
                p_a: None,
                p_b: None,
                confirm_b: None,
                device_pk: None,
                device_name: None,
                device_kind: None,
                nonce: None,
                bundle_ct: None,
                confirm_a: None,
                join_attempted: false,
                expires_at: now + PAIRING_TTL,
                notify_host: Arc::new(Notify::new()),
                notify_joiner: Arc::new(Notify::new()),
            },
        );

        let display_code = format_spake2_code(&normalized).unwrap_or(normalized);
        PairHttpResponse::ok(&PairCreateResponse {
            code: display_code,
            host_token: host_token_hex,
            expires_in_secs: PAIRING_TTL_SECS,
        })
    }

    fn handle_offer(
        &self,
        code: &str,
        host_token: &str,
        pake_msg: [u8; 33],
    ) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };
        let Some(token_bytes) = decode_hex_16(host_token) else {
            return PairHttpResponse::err(401, "invalid_token", "invalid host_token");
        };
        if validate_sec1_compressed_point(&pake_msg).is_err() {
            return PairHttpResponse::err(
                400,
                "invalid_pake_msg",
                "pake_msg must be a valid 33-byte compressed secp256k1 point",
            );
        }

        let now = Instant::now();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get_mut(&norm_code) else {
            return PairHttpResponse::err(404, "not_found", "pairing slot not found");
        };
        if slot.expires_at <= now {
            slots.remove(&norm_code);
            return PairHttpResponse::err(410, "expired", "pairing slot expired");
        }
        if slot.host_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
            return PairHttpResponse::err(403, "forbidden", "invalid host_token");
        }
        if slot.p_a.is_some() {
            return PairHttpResponse::err(409, "already_offered", "offer already submitted");
        }

        slot.p_a = Some(pake_msg);
        PairHttpResponse::ok(&PairOkResponse { ok: true })
    }

    fn handle_join(&self, code: &str, pake_msg: [u8; 33]) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };

        let now = Instant::now();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get_mut(&norm_code) else {
            return PairHttpResponse::err(404, "not_found", "pairing slot not found");
        };
        if slot.expires_at <= now {
            slots.remove(&norm_code);
            return PairHttpResponse::err(410, "expired", "pairing slot expired");
        }
        if slot.join_attempted {
            // Strict 1-attempt anti-bruteforce guarantee: destroy slot on any 2nd join.
            let notify_h = Arc::clone(&slot.notify_host);
            let notify_j = Arc::clone(&slot.notify_joiner);
            slots.remove(&norm_code);
            notify_h.notify_waiters();
            notify_j.notify_waiters();
            return PairHttpResponse::err(
                410,
                "slot_exhausted",
                "pairing slot destroyed after second join attempt",
            );
        }
        let Some(p_a) = slot.p_a else {
            return PairHttpResponse::err(409, "offer_not_ready", "host offer not ready yet");
        };

        // Mark attempt consumed before validating pB so malformed probes cannot retry.
        slot.join_attempted = true;

        if validate_sec1_compressed_point(&pake_msg).is_err() {
            return PairHttpResponse::err(
                400,
                "invalid_pake_msg",
                "pake_msg must be a valid 33-byte compressed secp256k1 point",
            );
        }

        let mut join_token = [0u8; 16];
        UnwrapErr(SysRng).fill_bytes(&mut join_token);
        slot.p_b = Some(pake_msg);
        slot.join_token = Some(join_token);

        PairHttpResponse::ok(&PairJoinResponse {
            p_a,
            join_token: encode_hex(&join_token),
        })
    }

    fn handle_confirm(
        &self,
        code: &str,
        join_token: &str,
        confirm_b: [u8; 32],
        device_pk: PubKey32,
        device_name: String,
        device_kind: DeviceKind,
    ) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };
        let Some(token_bytes) = decode_hex_16(join_token) else {
            return PairHttpResponse::err(401, "invalid_token", "invalid join_token");
        };
        if device_pk.to_verifying_key().is_err() {
            return PairHttpResponse::err(400, "invalid_device_pk", "invalid BIP-340 device_pk");
        }
        let trimmed_device_name = device_name.trim();
        if trimmed_device_name.is_empty() || device_name.len() > 128 {
            return PairHttpResponse::err(400, "invalid_device_info", "invalid device_name");
        }

        let now = Instant::now();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get_mut(&norm_code) else {
            return PairHttpResponse::err(404, "not_found", "pairing slot not found");
        };
        if slot.expires_at <= now {
            slots.remove(&norm_code);
            return PairHttpResponse::err(410, "expired", "pairing slot expired");
        }
        let Some(expected_join_token) = slot.join_token else {
            return PairHttpResponse::err(409, "not_joined", "slot has not been joined");
        };
        if expected_join_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
            return PairHttpResponse::err(403, "forbidden", "invalid join_token");
        }
        if slot.confirm_b.is_some() {
            return PairHttpResponse::err(409, "already_confirmed", "confirm already submitted");
        }

        slot.confirm_b = Some(confirm_b);
        slot.device_pk = Some(device_pk);
        slot.device_name = Some(trimmed_device_name.to_string());
        slot.device_kind = Some(device_kind);
        let notify = Arc::clone(&slot.notify_host);
        drop(slots);
        notify.notify_waiters();

        PairHttpResponse::ok(&PairOkResponse { ok: true })
    }

    async fn handle_poll(&self, code: &str, host_token: &str) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };
        let Some(token_bytes) = decode_hex_16(host_token) else {
            return PairHttpResponse::err(401, "invalid_token", "invalid host_token");
        };

        let notify_holder: Arc<Notify>;
        let wait_until: Instant;
        let notified = {
            let now = Instant::now();
            let mut slots = self.slots.lock();
            let Some(slot) = slots.get(&norm_code) else {
                return PairHttpResponse::err(404, "not_found", "pairing slot not found");
            };
            if slot.expires_at <= now {
                slots.remove(&norm_code);
                return PairHttpResponse::err(410, "expired", "pairing slot expired");
            }
            if slot.host_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
                return PairHttpResponse::err(403, "forbidden", "invalid host_token");
            }
            if let Some(resp) = build_poll_ready_response(slot) {
                return resp;
            }
            notify_holder = Arc::clone(&slot.notify_host);
            wait_until = (now + PAIRING_POLL_TIMEOUT).min(slot.expires_at);
            // Register and enable notification BEFORE dropping slots lock to prevent lost wakeups.
            let mut n = Box::pin(notify_holder.notified());
            n.as_mut().enable();
            n
        };
        let _ = tokio::time::timeout_at(tokio::time::Instant::from_std(wait_until), notified).await;

        let now = Instant::now();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get(&norm_code) else {
            return PairHttpResponse::err(410, "aborted", "pairing slot closed");
        };
        if slot.expires_at <= now {
            slots.remove(&norm_code);
            return PairHttpResponse::err(410, "expired", "pairing slot expired");
        }
        if slot.host_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
            return PairHttpResponse::err(403, "forbidden", "invalid host_token");
        }
        build_poll_ready_response(slot).unwrap_or_else(|| {
            PairHttpResponse::ok(&PairPollResponse {
                ready: false,
                p_b: None,
                confirm_b: None,
                device_pk: None,
                device_name: None,
                device_kind: None,
            })
        })
    }

    fn handle_complete(
        &self,
        code: &str,
        host_token: &str,
        nonce: [u8; 24],
        bundle_ct: Vec<u8>,
        confirm_a: [u8; 32],
    ) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };
        let Some(token_bytes) = decode_hex_16(host_token) else {
            return PairHttpResponse::err(401, "invalid_token", "invalid host_token");
        };
        if bundle_ct.is_empty() || bundle_ct.len() > MAX_PAIRING_BUNDLE_CT_BYTES {
            return PairHttpResponse::err(
                400,
                "invalid_bundle",
                "bundle_ct must be non-empty and within size limit",
            );
        }

        let now = Instant::now();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get_mut(&norm_code) else {
            return PairHttpResponse::err(404, "not_found", "pairing slot not found");
        };
        if slot.expires_at <= now {
            slots.remove(&norm_code);
            return PairHttpResponse::err(410, "expired", "pairing slot expired");
        }
        if slot.host_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
            return PairHttpResponse::err(403, "forbidden", "invalid host_token");
        }
        if slot.confirm_b.is_none() {
            return PairHttpResponse::err(409, "confirm_not_ready", "joiner has not confirmed yet");
        }
        if slot.bundle_ct.is_some() {
            return PairHttpResponse::err(409, "already_completed", "complete already submitted");
        }

        slot.nonce = Some(nonce);
        slot.bundle_ct = Some(bundle_ct);
        slot.confirm_a = Some(confirm_a);
        let notify = Arc::clone(&slot.notify_joiner);
        drop(slots);
        notify.notify_waiters();

        PairHttpResponse::ok(&PairOkResponse { ok: true })
    }

    async fn handle_result(&self, code: &str, join_token: &str) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };
        let Some(token_bytes) = decode_hex_16(join_token) else {
            return PairHttpResponse::err(401, "invalid_token", "invalid join_token");
        };

        let notify_holder: Arc<Notify>;
        let wait_until: Instant;
        let notified = {
            let now = Instant::now();
            let mut slots = self.slots.lock();
            let Some(slot) = slots.get(&norm_code) else {
                return PairHttpResponse::err(404, "not_found", "pairing slot not found");
            };
            if slot.expires_at <= now {
                slots.remove(&norm_code);
                return PairHttpResponse::err(410, "expired", "pairing slot expired");
            }
            let Some(expected_join_token) = slot.join_token else {
                return PairHttpResponse::err(403, "forbidden", "slot has no join_token");
            };
            if expected_join_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
                return PairHttpResponse::err(403, "forbidden", "invalid join_token");
            }
            let deadline = (now + PAIRING_POLL_TIMEOUT).min(slot.expires_at);
            let notify = Arc::clone(&slot.notify_joiner);
            if let Some(resp) = take_result_if_ready(&mut slots, &norm_code) {
                return resp;
            }
            notify_holder = notify;
            wait_until = deadline;
            // Register and enable notification BEFORE dropping slots lock to prevent lost wakeups.
            let mut n = Box::pin(notify_holder.notified());
            n.as_mut().enable();
            n
        };
        let _ = tokio::time::timeout_at(tokio::time::Instant::from_std(wait_until), notified).await;

        let now = Instant::now();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get(&norm_code) else {
            return PairHttpResponse::err(410, "aborted", "pairing slot closed");
        };
        if slot.expires_at <= now {
            slots.remove(&norm_code);
            return PairHttpResponse::err(410, "expired", "pairing slot expired");
        }
        let Some(expected_join_token) = slot.join_token else {
            return PairHttpResponse::err(403, "forbidden", "slot has no join_token");
        };
        if expected_join_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
            return PairHttpResponse::err(403, "forbidden", "invalid join_token");
        }
        take_result_if_ready(&mut slots, &norm_code).unwrap_or_else(|| {
            PairHttpResponse::ok(&PairResultResponse {
                ready: false,
                nonce: None,
                bundle_ct: None,
                confirm_a: None,
            })
        })
    }

    fn handle_abort(&self, code: &str, host_token: &str) -> PairHttpResponse {
        let Ok(norm_code) = normalize_spake2_code(code) else {
            return PairHttpResponse::err(400, "invalid_code", "invalid pairing code format");
        };
        let Some(token_bytes) = decode_hex_16(host_token) else {
            return PairHttpResponse::err(401, "invalid_token", "invalid host_token");
        };

        let mut slots = self.slots.lock();
        let Some(slot) = slots.get(&norm_code) else {
            return PairHttpResponse::err(404, "not_found", "pairing slot not found");
        };
        if slot.host_token.ct_eq(&token_bytes).unwrap_u8() != 1 {
            return PairHttpResponse::err(403, "forbidden", "invalid host_token");
        }
        if let Some(removed) = slots.remove(&norm_code) {
            removed.notify_host.notify_waiters();
            removed.notify_joiner.notify_waiters();
        }
        PairHttpResponse::ok(&PairOkResponse { ok: true })
    }
}

fn build_poll_ready_response(slot: &PairingSlot) -> Option<PairHttpResponse> {
    let p_b = slot.p_b?;
    let confirm_b = slot.confirm_b?;
    let device_pk = slot.device_pk?;
    let device_name = slot.device_name.clone()?;
    let device_kind = slot.device_kind?;

    Some(PairHttpResponse::ok(&PairPollResponse {
        ready: true,
        p_b: Some(p_b),
        confirm_b: Some(confirm_b),
        device_pk: Some(device_pk),
        device_name: Some(device_name),
        device_kind: Some(device_kind),
    }))
}

fn take_result_if_ready(
    slots: &mut HashMap<String, PairingSlot>,
    norm_code: &str,
) -> Option<PairHttpResponse> {
    let ready = slots
        .get(norm_code)
        .is_some_and(|s| s.nonce.is_some() && s.bundle_ct.is_some() && s.confirm_a.is_some());
    if !ready {
        return None;
    }
    let removed = slots.remove(norm_code)?;
    Some(PairHttpResponse::ok(&PairResultResponse {
        ready: true,
        nonce: removed.nonce,
        bundle_ct: removed.bundle_ct,
        confirm_a: removed.confirm_a,
    }))
}

fn decode_hex_16(raw: &str) -> Option<[u8; 16]> {
    let s = raw.trim();
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    let bytes = s.as_bytes();
    for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_connect_proto::{
        DeviceIdentity, PairingBundle, RoomIdentity, RoomManifest, Spake2Initiator, Spake2Joiner,
        TrustedDeviceEntry, compute_confirm_a, compute_confirm_b, verify_confirm_a,
        verify_confirm_b,
    };

    #[tokio::test]
    async fn full_spake2_pair_flow_and_single_attempt_slot_destruction() {
        let mgr = PairingManager::new();
        let room_secret =
            noctune_connect_proto::derive_room_secret_from_sync(b"test-pair-sync-secret").unwrap();
        let room = RoomIdentity::from_secret(*room_secret).unwrap();
        let host = DeviceIdentity::generate().unwrap();
        let joiner_dev = DeviceIdentity::generate().unwrap();

        // 1. create
        let create_resp = mgr.handle(PairRequest::Create).await;
        assert_eq!(create_resp.status, 200);
        let created: PairCreateResponse = serde_json::from_value(create_resp.body).unwrap();

        // 2. offer
        let (_spake_a, p_a) = Spake2Initiator::start(&created.code).unwrap();
        let offer_resp = mgr
            .handle(PairRequest::Offer {
                code: created.code.clone(),
                host_token: created.host_token.clone(),
                pake_msg: p_a,
            })
            .await;
        assert_eq!(offer_resp.status, 200);

        // 3. join (first attempt)
        let (_spake_b, p_b) = Spake2Joiner::start(&created.code).unwrap();
        let join_resp = mgr
            .handle(PairRequest::Join {
                code: created.code.clone(),
                pake_msg: p_b,
            })
            .await;
        assert_eq!(join_resp.status, 200);
        let joined: PairJoinResponse = serde_json::from_value(join_resp.body).unwrap();

        // Second join on same code must return 410 Gone and destroy slot.
        let (_, p_b2) = Spake2Joiner::start(&created.code).unwrap();
        let second_join = mgr
            .handle(PairRequest::Join {
                code: created.code.clone(),
                pake_msg: p_b2,
            })
            .await;
        assert_eq!(second_join.status, 410);
        assert_eq!(mgr.active_slots(), 0);

        // Now run complete happy path on a fresh slot.
        let create2 = mgr.handle(PairRequest::Create).await;
        let created2: PairCreateResponse = serde_json::from_value(create2.body).unwrap();
        let (spake_a2, p_a2) = Spake2Initiator::start(&created2.code).unwrap();
        assert_eq!(
            mgr.handle(PairRequest::Offer {
                code: created2.code.clone(),
                host_token: created2.host_token.clone(),
                pake_msg: p_a2,
            })
            .await
            .status,
            200
        );

        let (spake_b2, p_b2_ok) = Spake2Joiner::start(&created2.code).unwrap();
        let j2: PairJoinResponse = serde_json::from_value(
            mgr.handle(PairRequest::Join {
                code: created2.code.clone(),
                pake_msg: p_b2_ok,
            })
            .await
            .body,
        )
        .unwrap();

        let keys_b = spake_b2.finish(&j2.p_a).unwrap();
        let confirm_b = compute_confirm_b(&keys_b.kcb, &keys_b.transcript);

        // 4. confirm
        let conf_resp = mgr
            .handle(PairRequest::Confirm {
                code: created2.code.clone(),
                join_token: j2.join_token.clone(),
                confirm_b,
                device_pk: joiner_dev.device_pk,
                device_name: "Joiner PC".to_string(),
                device_kind: DeviceKind::Desktop,
            })
            .await;
        assert_eq!(conf_resp.status, 200);

        // 5. poll
        let poll_resp = mgr
            .handle(PairRequest::Poll {
                code: created2.code.clone(),
                host_token: created2.host_token.clone(),
            })
            .await;
        assert_eq!(poll_resp.status, 200);
        let polled: PairPollResponse = serde_json::from_value(poll_resp.body).unwrap();
        assert!(polled.ready);
        let keys_a = spake_a2.finish(&polled.p_b.unwrap()).unwrap();
        assert!(verify_confirm_b(
            &keys_a.kcb,
            &keys_a.transcript,
            &polled.confirm_b.unwrap()
        ));

        // 6. complete
        let cert_j = room.sign_device_cert(joiner_dev.device_pk, 1000).unwrap();
        let cert_h = room.sign_device_cert(host.device_pk, 1000).unwrap();
        let manifest = RoomManifest::new_signed(
            &room,
            vec![
                TrustedDeviceEntry {
                    device_pk: host.device_pk,
                    device_name: "Host".to_string(),
                    device_kind: DeviceKind::Desktop,
                    cert: cert_h,
                    added_at_ms: 1000,
                },
                TrustedDeviceEntry {
                    device_pk: joiner_dev.device_pk,
                    device_name: "Joiner PC".to_string(),
                    device_kind: DeviceKind::Desktop,
                    cert: cert_j.clone(),
                    added_at_ms: 1000,
                },
            ],
            1000,
        )
        .unwrap();
        let bundle = PairingBundle {
            room_secret: noctune_connect_proto::derive_room_secret_from_sync(
                b"test-pair-sync-secret",
            )
            .unwrap(),
            group_key: room.initial_group_key().unwrap(),
            relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            cert: cert_j,
            manifest,
        };
        let (nonce, bundle_ct) = bundle.seal(&keys_a.ke, &keys_a.transcript).unwrap();
        let confirm_a = compute_confirm_a(&keys_a.kca, &keys_a.transcript);

        let complete_resp = mgr
            .handle(PairRequest::Complete {
                code: created2.code.clone(),
                host_token: created2.host_token.clone(),
                nonce,
                bundle_ct,
                confirm_a,
            })
            .await;
        assert_eq!(complete_resp.status, 200);

        // 7. result (immediately deletes slot)
        let result_resp = mgr
            .handle(PairRequest::Result {
                code: created2.code.clone(),
                join_token: j2.join_token,
            })
            .await;
        assert_eq!(result_resp.status, 200);
        let res: PairResultResponse = serde_json::from_value(result_resp.body).unwrap();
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
        assert_eq!(mgr.active_slots(), 0);
        let _ = joined;
    }

    #[tokio::test]
    async fn expired_slot_rejects_late_join_with_410_and_cleans_up() {
        let mgr = PairingManager::new();
        let create_resp = mgr.handle(PairRequest::Create).await;
        assert_eq!(create_resp.status, 200);
        let created: PairCreateResponse = serde_json::from_value(create_resp.body).unwrap();

        let (_spake_a, p_a) = Spake2Initiator::start(&created.code).unwrap();
        assert_eq!(
            mgr.handle(PairRequest::Offer {
                code: created.code.clone(),
                host_token: created.host_token.clone(),
                pake_msg: p_a,
            })
            .await
            .status,
            200
        );

        // Simulate 180s TTL expiration deterministically.
        mgr.expire_slot_for_test(&created.code);

        let (_spake_b, p_b) = Spake2Joiner::start(&created.code).unwrap();
        let late_join = mgr
            .handle(PairRequest::Join {
                code: created.code.clone(),
                pake_msg: p_b,
            })
            .await;
        assert_eq!(late_join.status, 410);
        assert_eq!(late_join.body["error"], "expired");
        assert_eq!(mgr.active_slots(), 0);
    }

    #[tokio::test]
    async fn handle_confirm_trims_device_name() {
        let mgr = PairingManager::new();
        let joiner_dev = DeviceIdentity::generate().unwrap();

        let created: PairCreateResponse =
            serde_json::from_value(mgr.handle(PairRequest::Create).await.body).unwrap();
        let (_spake_a, p_a) = Spake2Initiator::start(&created.code).unwrap();
        assert_eq!(
            mgr.handle(PairRequest::Offer {
                code: created.code.clone(),
                host_token: created.host_token.clone(),
                pake_msg: p_a,
            })
            .await
            .status,
            200
        );
        let (spake_b, p_b) = Spake2Joiner::start(&created.code).unwrap();
        let joined: PairJoinResponse = serde_json::from_value(
            mgr.handle(PairRequest::Join {
                code: created.code.clone(),
                pake_msg: p_b,
            })
            .await
            .body,
        )
        .unwrap();
        let keys_b = spake_b.finish(&joined.p_a).unwrap();
        let confirm_b = compute_confirm_b(&keys_b.kcb, &keys_b.transcript);

        let conf_resp = mgr
            .handle(PairRequest::Confirm {
                code: created.code.clone(),
                join_token: joined.join_token,
                confirm_b,
                device_pk: joiner_dev.device_pk,
                device_name: "  Joiner PC  ".to_string(),
                device_kind: DeviceKind::Desktop,
            })
            .await;
        assert_eq!(conf_resp.status, 200);

        let polled: PairPollResponse = serde_json::from_value(
            mgr.handle(PairRequest::Poll {
                code: created.code,
                host_token: created.host_token,
            })
            .await
            .body,
        )
        .unwrap();
        assert_eq!(polled.device_name.as_deref(), Some("Joiner PC"));
    }
}
