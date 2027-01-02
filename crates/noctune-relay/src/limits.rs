use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_HTTP_PAIR_BODY_BYTES: usize = 16 * 1024;
pub const MAX_DEVICES_PER_ROOM: usize = crate::config::DEFAULT_MAX_DEVICES_PER_ROOM;
pub const MAX_CONNS_PER_IP: usize = crate::config::DEFAULT_MAX_CONNS_PER_IP;
pub const MAX_TOTAL_CONNS: usize = crate::config::DEFAULT_MAX_TOTAL_CONNS;
pub const HTTP_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub const HTTP_BODY_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub const PRE_AUTH_TIMEOUT: Duration = Duration::from_secs(5);
pub const WS_PING_INTERVAL: Duration = Duration::from_secs(20);
pub const WS_IDLE_TIMEOUT: Duration = Duration::from_secs(55);

pub const HANDSHAKE_BURST_DEFAULT: f64 = crate::config::DEFAULT_HANDSHAKE_BURST as f64;
pub const HANDSHAKE_REFILL_DEFAULT: f64 = crate::config::DEFAULT_HANDSHAKE_REFILL_PER_SEC;

pub const DEVICE_MSG_BURST: f64 = 60.0;
pub const DEVICE_MSG_REFILL_PER_SEC: f64 = 30.0;
pub const DEVICE_BYTES_BURST: f64 = 256.0 * 1024.0;
pub const DEVICE_BYTES_REFILL_PER_SEC: f64 = 128.0 * 1024.0;

pub const ROOM_BYTES_BURST: f64 = 1024.0 * 1024.0;
pub const ROOM_BYTES_REFILL_PER_SEC: f64 = 512.0 * 1024.0;

const MAX_IP_BUCKETS: usize = 65_536;
const IP_BUCKET_IDLE_TTL: Duration = Duration::from_secs(300);
const IP_BUCKET_IDLE_EVICT_BATCH: usize = 64;

#[derive(Debug, Clone)]
pub struct TokenBucket {
    capacity: f64,
    tokens: f64,
    refill_per_sec: f64,
    last_refill: Instant,
}

impl TokenBucket {
    pub fn new(capacity: f64, refill_per_sec: f64) -> Self {
        Self::with_now(capacity, refill_per_sec, Instant::now())
    }

    pub fn with_now(capacity: f64, refill_per_sec: f64, now: Instant) -> Self {
        let cap = if capacity.is_finite() {
            capacity.max(0.0)
        } else {
            0.0
        };
        let refill = if refill_per_sec.is_finite() {
            refill_per_sec.max(0.0)
        } else {
            0.0
        };
        Self {
            capacity: cap,
            tokens: cap,
            refill_per_sec: refill,
            last_refill: now,
        }
    }

    pub fn can_consume(&mut self, amount: f64, now: Instant) -> bool {
        self.refill(now);
        amount >= 0.0 && self.tokens >= amount
    }

    pub fn try_consume(&mut self, amount: f64, now: Instant) -> bool {
        self.refill(now);
        if amount < 0.0 || self.tokens < amount {
            return false;
        }
        self.tokens -= amount;
        true
    }

    pub fn last_seen(&self) -> Instant {
        self.last_refill
    }

    fn refill(&mut self, now: Instant) {
        if now > self.last_refill {
            let elapsed = now.duration_since(self.last_refill).as_secs_f64();
            self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
            self.last_refill = now;
        }
    }
}

#[derive(Debug)]
pub struct DeviceRateLimiter {
    msg_bucket: TokenBucket,
    byte_bucket: TokenBucket,
}

impl DeviceRateLimiter {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            msg_bucket: TokenBucket::with_now(DEVICE_MSG_BURST, DEVICE_MSG_REFILL_PER_SEC, now),
            byte_bucket: TokenBucket::with_now(DEVICE_BYTES_BURST, DEVICE_BYTES_REFILL_PER_SEC, now),
        }
    }

    pub fn allow(&mut self, frame_bytes: usize) -> bool {
        self.allow_at(frame_bytes, Instant::now())
    }

    pub fn allow_at(&mut self, frame_bytes: usize, now: Instant) -> bool {
        let bytes = frame_bytes as f64;
        if !self.msg_bucket.can_consume(1.0, now) || !self.byte_bucket.can_consume(bytes, now) {
            return false;
        }
        let _ = self.msg_bucket.try_consume(1.0, now);
        let _ = self.byte_bucket.try_consume(bytes, now);
        true
    }
}

impl Default for DeviceRateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug)]
struct BucketNode {
    ip: IpAddr,
    bucket: TokenBucket,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Bounded O(1) LRU cache of per-IP token buckets.
///
/// Only entries idle for at least `IP_BUCKET_IDLE_TTL` are evicted from the tail
/// (in small bounded batches). When full with active entries, unseen IPs share a
/// dedicated `overflow` bucket instead of triggering O(N) scans or resetting an
/// active IP's tokens back to full burst.
#[derive(Debug)]
struct IpBucketCache {
    map: HashMap<IpAddr, usize>,
    nodes: Vec<BucketNode>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    overflow: TokenBucket,
    max_entries: usize,
}

impl IpBucketCache {
    fn new(max_entries: usize, overflow_burst: f64, overflow_refill: f64) -> Self {
        Self {
            map: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            overflow: TokenBucket::new(overflow_burst, overflow_refill),
            max_entries: max_entries.max(1),
        }
    }

    fn consume(&mut self, ip: IpAddr, burst: f64, refill: f64, now: Instant) -> bool {
        if let Some(&idx) = self.map.get(&ip) {
            self.move_to_front(idx);
            return self
                .nodes
                .get_mut(idx)
                .is_some_and(|node| node.bucket.try_consume(1.0, now));
        }

        if self.map.len() >= self.max_entries {
            self.evict_idle_tail_batch(now, IP_BUCKET_IDLE_EVICT_BATCH);
        }
        if self.map.len() >= self.max_entries {
            return self.overflow.try_consume(1.0, now);
        }

        let mut bucket = TokenBucket::with_now(burst, refill, now);
        let allowed = bucket.try_consume(1.0, now);
        let idx = if let Some(slot) = self.free.pop() {
            if let Some(node) = self.nodes.get_mut(slot) {
                *node = BucketNode {
                    ip,
                    bucket,
                    prev: None,
                    next: None,
                };
            }
            slot
        } else {
            let slot = self.nodes.len();
            self.nodes.push(BucketNode {
                ip,
                bucket,
                prev: None,
                next: None,
            });
            slot
        };
        self.attach_front(idx);
        self.map.insert(ip, idx);
        allowed
    }

    fn evict_idle_tail_batch(&mut self, now: Instant, max_evict: usize) {
        for _ in 0..max_evict {
            let Some(tail_idx) = self.tail else {
                break;
            };
            let Some(node) = self.nodes.get(tail_idx) else {
                break;
            };
            if now.saturating_duration_since(node.bucket.last_seen()) < IP_BUCKET_IDLE_TTL {
                break;
            }
            let ip = node.ip;
            self.detach(tail_idx);
            self.map.remove(&ip);
            self.free.push(tail_idx);
        }
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.attach_front(idx);
    }

    fn detach(&mut self, idx: usize) {
        let (prev, next) = match self.nodes.get(idx) {
            Some(node) => (node.prev, node.next),
            None => return,
        };
        if let Some(p) = prev {
            if let Some(pnode) = self.nodes.get_mut(p) {
                pnode.next = next;
            }
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            if let Some(nnode) = self.nodes.get_mut(n) {
                nnode.prev = prev;
            }
        } else {
            self.tail = prev;
        }
        if let Some(node) = self.nodes.get_mut(idx) {
            node.prev = None;
            node.next = None;
        }
    }

    fn attach_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(node) = self.nodes.get_mut(idx) {
            node.prev = None;
            node.next = old_head;
        }
        if let Some(h) = old_head {
            if let Some(hnode) = self.nodes.get_mut(h) {
                hnode.prev = Some(idx);
            }
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }
}

#[derive(Debug)]
struct IpTableInner {
    active_conns: HashMap<IpAddr, usize>,
    total_conns: usize,
    handshake_buckets: IpBucketCache,
    resolve_buckets: IpBucketCache,
}

#[derive(Debug, Clone)]
pub struct IpLimiterTable {
    max_conns_per_ip: usize,
    max_total_conns: usize,
    handshake_burst: f64,
    handshake_refill_per_sec: f64,
    resolve_burst: f64,
    resolve_refill_per_sec: f64,
    inner: Arc<Mutex<IpTableInner>>,
}

impl IpLimiterTable {
    pub fn new(
        max_conns_per_ip: usize,
        handshake_burst: u32,
        handshake_refill_per_sec: f64,
    ) -> Self {
        Self::with_limits(
            max_conns_per_ip,
            MAX_TOTAL_CONNS,
            handshake_burst,
            handshake_refill_per_sec,
            crate::config::DEFAULT_RESOLVE_BURST,
            crate::config::DEFAULT_RESOLVE_REFILL_PER_SEC,
        )
    }

    pub fn with_limits(
        max_conns_per_ip: usize,
        max_total_conns: usize,
        handshake_burst: u32,
        handshake_refill_per_sec: f64,
        resolve_burst: u32,
        resolve_refill_per_sec: f64,
    ) -> Self {
        let hs_burst = f64::from(handshake_burst);
        let rs_burst = f64::from(resolve_burst);
        Self {
            max_conns_per_ip,
            max_total_conns,
            handshake_burst: hs_burst,
            handshake_refill_per_sec,
            resolve_burst: rs_burst,
            resolve_refill_per_sec,
            inner: Arc::new(Mutex::new(IpTableInner {
                active_conns: HashMap::new(),
                total_conns: 0,
                handshake_buckets: IpBucketCache::new(
                    MAX_IP_BUCKETS,
                    hs_burst,
                    handshake_refill_per_sec,
                ),
                resolve_buckets: IpBucketCache::new(
                    MAX_IP_BUCKETS,
                    rs_burst,
                    resolve_refill_per_sec,
                ),
            })),
        }
    }

    /// Acquire both global connection budget and per-IP connection slot (direct TCP clients).
    pub fn try_acquire_conn(&self, ip: IpAddr) -> Option<IpConnGuard> {
        let mut inner = self.inner.lock();
        if inner.total_conns >= self.max_total_conns {
            return None;
        }
        let current = inner.active_conns.get(&ip).copied().unwrap_or(0);
        if current >= self.max_conns_per_ip {
            return None;
        }
        inner.active_conns.insert(ip, current + 1);
        inner.total_conns = inner.total_conns.saturating_add(1);
        Some(IpConnGuard {
            ip: Some(ip),
            counts_total: true,
            table: Arc::clone(&self.inner),
        })
    }

    /// Acquire only the global connection budget (for trusted reverse-proxy TCP sockets whose
    /// real client IP is enforced per-request / per-WebSocket via `try_acquire_ip_conn`).
    pub fn try_acquire_global_conn(&self) -> Option<IpConnGuard> {
        let mut inner = self.inner.lock();
        if inner.total_conns >= self.max_total_conns {
            return None;
        }
        inner.total_conns = inner.total_conns.saturating_add(1);
        Some(IpConnGuard {
            ip: None,
            counts_total: true,
            table: Arc::clone(&self.inner),
        })
    }

    /// Acquire only a per-IP connection slot (used for upgraded WebSockets behind a trusted proxy,
    /// where `total_conns` is already held by the outer TCP guard).
    pub fn try_acquire_ip_conn(&self, ip: IpAddr) -> Option<IpConnGuard> {
        let mut inner = self.inner.lock();
        let current = inner.active_conns.get(&ip).copied().unwrap_or(0);
        if current >= self.max_conns_per_ip {
            return None;
        }
        inner.active_conns.insert(ip, current + 1);
        Some(IpConnGuard {
            ip: Some(ip),
            counts_total: false,
            table: Arc::clone(&self.inner),
        })
    }

    pub fn allow_handshake(&self, ip: IpAddr) -> bool {
        self.allow_handshake_at(ip, Instant::now())
    }

    pub fn allow_handshake_at(&self, ip: IpAddr, now: Instant) -> bool {
        let mut inner = self.inner.lock();
        inner.handshake_buckets.consume(
            ip,
            self.handshake_burst,
            self.handshake_refill_per_sec,
            now,
        )
    }

    pub fn allow_resolve(&self, ip: IpAddr) -> bool {
        self.allow_resolve_at(ip, Instant::now())
    }

    pub fn allow_resolve_at(&self, ip: IpAddr, now: Instant) -> bool {
        let mut inner = self.inner.lock();
        inner.resolve_buckets.consume(
            ip,
            self.resolve_burst,
            self.resolve_refill_per_sec,
            now,
        )
    }

    pub fn total_active_conns(&self) -> usize {
        self.inner.lock().total_conns
    }
}

#[derive(Debug)]
pub struct IpConnGuard {
    ip: Option<IpAddr>,
    counts_total: bool,
    table: Arc<Mutex<IpTableInner>>,
}

impl Drop for IpConnGuard {
    fn drop(&mut self) {
        let mut inner = self.table.lock();
        if self.counts_total {
            inner.total_conns = inner.total_conns.saturating_sub(1);
        }
        if let Some(ip) = self.ip
            && let Some(count) = inner.active_conns.get_mut(&ip)
        {
            if *count <= 1 {
                inner.active_conns.remove(&ip);
            } else {
                *count -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn token_bucket_refills_and_caps() {
        let start = Instant::now();
        let mut bucket = TokenBucket::with_now(10.0, 2.0, start);
        for _ in 0..10 {
            assert!(bucket.try_consume(1.0, start));
        }
        assert!(!bucket.try_consume(1.0, start));

        let later = start + Duration::from_millis(1000);
        assert!(bucket.try_consume(1.0, later));
        assert!(bucket.try_consume(1.0, later));
        assert!(!bucket.try_consume(1.0, later));

        let way_later = later + Duration::from_secs(60);
        assert!(bucket.try_consume(10.0, way_later));
        assert!(!bucket.try_consume(1.0, way_later));
    }

    #[test]
    fn ip_conn_limit_and_guard_drop() {
        let table = IpLimiterTable::new(2, 10, 2.0);
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let g1 = table.try_acquire_conn(ip).unwrap();
        let g2 = table.try_acquire_conn(ip).unwrap();
        assert!(table.try_acquire_conn(ip).is_none());
        assert_eq!(table.total_active_conns(), 2);

        drop(g1);
        assert_eq!(table.total_active_conns(), 1);
        let _g3 = table.try_acquire_conn(ip).unwrap();
        assert_eq!(table.total_active_conns(), 2);
        drop(g2);
    }

    #[test]
    fn device_rate_limiter_enforces_both_msg_and_byte_limits() {
        let mut rl = DeviceRateLimiter::new();
        let now = Instant::now();
        for _ in 0..60 {
            assert!(rl.allow_at(100, now));
        }
        assert!(!rl.allow_at(100, now));

        let mut rl_bytes = DeviceRateLimiter::new();
        for _ in 0..4 {
            assert!(rl_bytes.allow_at(64 * 1024, now));
        }
        assert!(!rl_bytes.allow_at(1024, now));
    }

    #[test]
    fn ip_bucket_cache_preserves_active_entries_and_evicts_idle_tail() {
        let mut cache = IpBucketCache::new(2, 1.0, 0.0);
        let start = Instant::now();
        let ip1 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
        let ip2 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
        let ip3 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 3));
        let ip4 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 4));

        // Exhaust burst for ip1 and ip2 while both remain active.
        assert!(cache.consume(ip1, 1.0, 0.0, start));
        assert!(cache.consume(ip2, 1.0, 0.0, start + Duration::from_secs(1)));
        assert_eq!(cache.map.len(), 2);

        // Cache full with active entries: ip3 shares overflow bucket (1 token total),
        // ip4 is denied, and ip1 is NOT evicted back to full burst.
        let t_active = start + Duration::from_secs(2);
        assert!(cache.consume(ip3, 1.0, 0.0, t_active));
        assert!(!cache.consume(ip4, 1.0, 0.0, t_active));
        assert!(!cache.consume(ip1, 1.0, 0.0, t_active));

        // After idle TTL, tail (ip2, since ip1 was just touched at t_active) is evicted.
        let t_expired = start + IP_BUCKET_IDLE_TTL + Duration::from_secs(1);
        assert!(cache.consume(ip3, 1.0, 0.0, t_expired));
        assert!(cache.map.contains_key(&ip3));
    }
}
