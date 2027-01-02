use std::collections::HashMap;
use std::num::NonZeroUsize;

use lru::LruCache;

use crate::crypto::PubKey32;
use crate::envelope::Lane;
use crate::{ProtoError, Result, SEEN_CMD_MAX_ENTRIES, SEEN_CMD_TTL_MS};

const SEEN_CMD_CAP: NonZeroUsize = NonZeroUsize::MIN.saturating_add(SEEN_CMD_MAX_ENTRIES - 1);

/// Anti-replay guard enforcing monotonic `sender_seq` per `(sender_device_pk, lane)`
/// and bounded LRU deduplication of `cmd_id` within `SEEN_CMD_TTL_MS` (2 minutes).
pub struct ReplayGuard {
    last_seq: HashMap<(PubKey32, Lane), u64>,
    seen_cmd_ids: LruCache<[u8; 16], i64>,
}

impl Default for ReplayGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ReplayGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplayGuard")
            .field("tracked_streams", &self.last_seq.len())
            .field("seen_cmd_count", &self.seen_cmd_ids.len())
            .finish()
    }
}

impl ReplayGuard {
    pub fn new() -> Self {
        Self {
            last_seq: HashMap::new(),
            seen_cmd_ids: LruCache::new(SEEN_CMD_CAP),
        }
    }

    /// Compute the restart-safe outgoing `sender_seq` seed from persisted checkpoint
    /// and wall-clock UTC milliseconds.
    pub fn seed_outgoing_seq(persisted_last_seq: u64, utc_now_ms: i64) -> u64 {
        const MAX_TIME_SEED_FLOOR: u64 = u64::MAX / 2;
        let time_floor = (utc_now_ms.max(0) as u64)
            .saturating_mul(1024)
            .min(MAX_TIME_SEED_FLOOR);
        persisted_last_seq
            .saturating_add(10_000)
            .max(time_floor)
            .max(1)
    }

    /// Verify and record both `(sender_device_pk, lane) -> sender_seq` monotonicity
    /// and `cmd_id` uniqueness within `SEEN_CMD_TTL_MS`.
    pub fn check_and_record(
        &mut self,
        sender_device_pk: PubKey32,
        lane: Lane,
        sender_seq: u64,
        cmd_id: [u8; 16],
        now_ms: i64,
    ) -> Result<()> {
        self.check_seq_only(sender_device_pk, lane, sender_seq)?;
        self.check_and_record_cmd_id(cmd_id, now_ms)?;
        self.last_seq.insert((sender_device_pk, lane), sender_seq);
        Ok(())
    }

    /// Validate that `sender_seq` is strictly greater than the last accepted sequence
    /// for `(sender_device_pk, lane)` (without mutating state yet).
    fn check_seq_only(
        &self,
        sender_device_pk: PubKey32,
        lane: Lane,
        sender_seq: u64,
    ) -> Result<()> {
        if sender_seq == 0 {
            return Err(ProtoError::Replay(
                "sender_seq must be >= 1".to_string(),
            ));
        }
        if let Some(&prev) = self.last_seq.get(&(sender_device_pk, lane))
            && sender_seq <= prev
        {
            return Err(ProtoError::Replay(format!(
                "non-monotonic sender_seq {sender_seq} <= {prev} for lane {lane:?}"
            )));
        }
        Ok(())
    }

    /// Remove expired `cmd_id` entries older than `SEEN_CMD_TTL_MS`, then reject
    /// duplicates seen within the TTL window and record `cmd_id`.
    pub fn check_and_record_cmd_id(&mut self, cmd_id: [u8; 16], now_ms: i64) -> Result<()> {
        self.prune_expired_cmds(now_ms);
        if let Some(&seen_at) = self.seen_cmd_ids.peek(&cmd_id)
            && now_ms.saturating_sub(seen_at) < SEEN_CMD_TTL_MS
        {
            return Err(ProtoError::Replay(
                "duplicate cmd_id within 2-minute replay window".to_string(),
            ));
        }
        self.seen_cmd_ids.put(cmd_id, now_ms);
        Ok(())
    }

    pub fn last_seq_for(&self, sender_device_pk: PubKey32, lane: Lane) -> Option<u64> {
        self.last_seq.get(&(sender_device_pk, lane)).copied()
    }

    /// Clear tracked sequence state for a device (e.g. if revoked or reset).
    pub fn clear_sender(&mut self, sender_device_pk: PubKey32) {
        self.last_seq.retain(|(pk, _), _| *pk != sender_device_pk);
    }

    fn prune_expired_cmds(&mut self, now_ms: i64) {
        while let Some((_, &oldest_ts)) = self.seen_cmd_ids.peek_lru() {
            if now_ms.saturating_sub(oldest_ts) >= SEEN_CMD_TTL_MS {
                let _ = self.seen_cmd_ids.pop_lru();
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::DeviceIdentity;

    #[test]
    fn monotonic_seq_per_lane_allows_cross_lane_reordering() {
        let mut guard = ReplayGuard::new();
        let dev = DeviceIdentity::generate().unwrap().device_pk;
        let now = 1_000_000;

        // Critical seq 10 arrives first
        assert!(
            guard
                .check_and_record(dev, Lane::Critical, 10, [1u8; 16], now)
                .is_ok()
        );
        // Bulk seq 3 arrives after Critical seq 10 -> MUST succeed (separate lane)
        assert!(
            guard
                .check_and_record(dev, Lane::Bulk, 3, [2u8; 16], now)
                .is_ok()
        );
        // Realtime seq 1 arrives -> MUST succeed
        assert!(
            guard
                .check_and_record(dev, Lane::Realtime, 1, [3u8; 16], now)
                .is_ok()
        );

        // Critical seq 10 or 9 MUST fail
        assert!(
            guard
                .check_and_record(dev, Lane::Critical, 10, [4u8; 16], now)
                .is_err()
        );
        assert!(
            guard
                .check_and_record(dev, Lane::Critical, 9, [5u8; 16], now)
                .is_err()
        );
    }

    #[test]
    fn seen_cmd_id_rejects_within_ttl_and_expires_after_ttl() {
        let mut guard = ReplayGuard::new();
        let dev = DeviceIdentity::generate().unwrap().device_pk;
        let cmd = [0x42u8; 16];

        assert!(
            guard
                .check_and_record(dev, Lane::Critical, 1, cmd, 10_000)
                .is_ok()
        );
        // Even with higher seq, same cmd_id within 120_000 ms is rejected
        assert!(
            guard
                .check_and_record(dev, Lane::Critical, 2, cmd, 129_999)
                .is_err()
        );
        // After TTL expires (>= 120_000 ms), cmd_id is evicted and accepted again
        assert!(
            guard
                .check_and_record(dev, Lane::Critical, 3, cmd, 130_000)
                .is_ok()
        );
    }

    #[test]
    fn outgoing_seed_stays_monotonic_across_clock_rollback() {
        let s1 = ReplayGuard::seed_outgoing_seq(0, 1_700_000_000_000);
        let s2 = ReplayGuard::seed_outgoing_seq(s1 + 50, 1_600_000_000_000);
        assert!(s2 > s1 + 50);

        let skewed = ReplayGuard::seed_outgoing_seq(0, i64::MAX);
        assert_eq!(skewed, u64::MAX / 2);
        let after_skew = ReplayGuard::seed_outgoing_seq(skewed, i64::MAX);
        assert!(after_skew > skewed);
    }

    #[test]
    fn duplicate_cmd_check_does_not_stall_ttl_pruning() {
        let mut guard = ReplayGuard::new();
        let oldest = [0x01u8; 16];
        let newer = [0x02u8; 16];

        assert!(guard.check_and_record_cmd_id(oldest, 10_000).is_ok());
        assert!(guard.check_and_record_cmd_id(newer, 100_000).is_ok());
        // Replay `oldest` within TTL: must reject without promoting `oldest` ahead of `newer`.
        assert!(guard.check_and_record_cmd_id(oldest, 110_000).is_err());
        // At 130_000 ms, `oldest` (10_000) is expired while `newer` (100_000) is still active.
        assert!(guard.check_and_record_cmd_id([0x03u8; 16], 130_000).is_ok());
        assert!(guard.check_and_record_cmd_id(newer, 130_001).is_err());
        assert!(guard.check_and_record_cmd_id(oldest, 130_002).is_ok());
    }
}
