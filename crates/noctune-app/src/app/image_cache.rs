use gpui::{
    hash, App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, Window,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_CACHED_IMAGES: usize = 96;
const HARD_CAP_IMAGES: usize = 256;
const STALE_FRAME_GRACE: u64 = 6;
const MAX_REPORTED_FAILED_PATHS: usize = 128;
const FAILED_URI_TTL: Duration = Duration::from_secs(30);
const FAILED_PATH_TTL: Duration = Duration::from_secs(30);
const FAILED_EMBEDDED_TTL: Duration = Duration::from_secs(60);

struct FailedEntry {
    err: ImageCacheError,
    failed_frame: u64,
    expires_at: Instant,
}

fn failed_entry_ttl(resource: &Resource) -> Duration {
    match resource {
        Resource::Uri(_) => FAILED_URI_TTL,
        Resource::Path(_) => FAILED_PATH_TTL,
        Resource::Embedded(_) => FAILED_EMBEDDED_TTL,
    }
}

/// Select cache keys eligible for eviction once total count exceeds `max_cached`.
/// Never selects entries accessed within the last `grace` render frames so active-frame
/// images are never dropped mid-paint.
fn select_eviction_keys(
    entries: &[(u64, u64)],
    current_frame: u64,
    max_cached: usize,
    grace: u64,
) -> Vec<u64> {
    if entries.len() <= max_cached {
        return Vec::new();
    }
    let mut excess = entries.len() - max_cached;
    let mut stale: Vec<(u64, u64)> = entries
        .iter()
        .copied()
        .filter(|&(_, last_frame)| current_frame.saturating_sub(last_frame) > grace)
        .collect();
    stale.sort_by_key(|&(_, last_frame)| last_frame);
    if stale.len() > excess {
        stale.truncate(excess);
    } else {
        excess = stale.len();
    }
    stale.into_iter().take(excess).map(|(k, _)| k).collect()
}

/// Frame-aware bounded LRU `ImageCache`: keeps every image rendered in the active window
/// alive across the whole frame while sweeping stale off-screen textures above `MAX_CACHED_IMAGES`.
pub struct LruImageCache {
    entries: HashMap<u64, (ImageCacheItem, u64)>,
    failed_entries: HashMap<u64, FailedEntry>,
    current_frame: u64,
    failed_local_paths: VecDeque<PathBuf>,
    reported_failed: HashSet<PathBuf>,
    reported_failed_order: VecDeque<PathBuf>,
}

impl LruImageCache {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| Self {
            entries: HashMap::new(),
            failed_entries: HashMap::new(),
            current_frame: 1,
            failed_local_paths: VecDeque::new(),
            reported_failed: HashSet::new(),
            reported_failed_order: VecDeque::new(),
        });
        cx.observe_release(&entity, |cache, cx| {
            for (_, (item, _)) in cache.entries.drain() {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        entity
    }

    pub fn begin_frame(&mut self) {
        self.current_frame = self.current_frame.wrapping_add(1);
    }

    pub fn sweep_stale(&mut self, window: &mut Window, cx: &mut App) {
        if self.entries.len() <= MAX_CACHED_IMAGES {
            return;
        }
        let snapshot: Vec<(u64, u64)> = self
            .entries
            .iter()
            .map(|(&k, &(_, ts))| (k, ts))
            .collect();
        for key in select_eviction_keys(&snapshot, self.current_frame, MAX_CACHED_IMAGES, STALE_FRAME_GRACE) {
            if let Some((old_item, _)) = self.entries.remove(&key)
                && let Some(Ok(image)) = old_item.get() {
                    cx.drop_image(image, Some(window));
                }
        }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for (_, (item, _)) in self.entries.drain() {
            if let Some(Ok(image)) = item.get() {
                cx.drop_image(image, Some(window));
            }
        }
        self.failed_entries.clear();
        self.failed_local_paths.clear();
        self.reported_failed.clear();
        self.reported_failed_order.clear();
    }

    fn lookup_failed_entry(&mut self, key: u64, now: Instant) -> Option<ImageCacheError> {
        if let Some(entry) = self.failed_entries.get(&key) {
            if now >= entry.expires_at {
                self.failed_entries.remove(&key);
                return None;
            }
            return Some(entry.err.clone());
        }
        None
    }

    fn insert_failed_entry(
        &mut self,
        key: u64,
        err: ImageCacheError,
        frame: u64,
        now: Instant,
        ttl: Duration,
    ) {
        if self.failed_entries.len() >= HARD_CAP_IMAGES
            && !self.failed_entries.contains_key(&key)
        {
            self.failed_entries.retain(|_, entry| entry.expires_at > now);
        }
        if self.failed_entries.len() >= HARD_CAP_IMAGES
            && !self.failed_entries.contains_key(&key)
            && let Some(oldest_key) = self
                .failed_entries
                .iter()
                .min_by_key(|&(_, entry)| (entry.failed_frame, entry.expires_at))
                .map(|(&k, _)| k)
        {
            self.failed_entries.remove(&oldest_key);
        }
        self.failed_entries.insert(
            key,
            FailedEntry {
                err,
                failed_frame: frame,
                expires_at: now + ttl,
            },
        );
    }

    pub fn clear_failed_for_path(&mut self, path: &Path) {
        let key = hash(&Resource::Path(Arc::<Path>::from(path)));
        self.failed_entries.remove(&key);
    }

    fn record_failed_resource(&mut self, resource: &Resource) {
        if let Resource::Path(path) = resource {
            let owned = path.to_path_buf();
            if self.reported_failed.contains(&owned) {
                return;
            }
            while self.reported_failed.len() >= MAX_REPORTED_FAILED_PATHS {
                let Some(oldest) = self.reported_failed_order.pop_front() else {
                    self.reported_failed.clear();
                    break;
                };
                self.reported_failed.remove(&oldest);
            }
            self.reported_failed.insert(owned.clone());
            self.reported_failed_order.push_back(owned.clone());
            if self.failed_local_paths.len() >= MAX_REPORTED_FAILED_PATHS {
                self.failed_local_paths.pop_front();
            }
            self.failed_local_paths.push_back(owned);
        }
    }

    fn mark_resource_recovered(&mut self, resource: &Resource) {
        if !self.reported_failed.is_empty()
            && let Resource::Path(path) = resource
            && self.reported_failed.remove(path.as_ref())
        {
            self.reported_failed_order.retain(|p| p.as_path() != path.as_ref());
        }
    }

    pub fn take_failed_local_paths(&mut self) -> Vec<PathBuf> {
        self.failed_local_paths.drain(..).collect()
    }
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        let frame = self.current_frame;
        let now = Instant::now();

        if let Some(err) = self.lookup_failed_entry(key, now) {
            return Some(Err(err));
        }

        if let Some((item, last_frame)) = self.entries.get_mut(&key) {
            *last_frame = frame;
            let result = item.use_image(window);
            match &result {
                Some(Err(err)) => {
                    self.entries.remove(&key);
                    self.insert_failed_entry(key, err.clone(), frame, now, failed_entry_ttl(resource));
                    self.record_failed_resource(resource);
                }
                Some(Ok(_)) => {
                    self.mark_resource_recovered(resource);
                }
                None => {}
            }
            return result;
        }

        // Safety valve only: never evict active-frame entries (or recent grace frames).
        if self.entries.len() >= HARD_CAP_IMAGES
            && let Some(oldest_key) = self
                .entries
                .iter()
                .filter(|&(_, &(_, ts))| ts != frame)
                .min_by_key(|&(_, &(_, ts))| ts)
                .map(|(&k, _)| k)
                && let Some((old_item, _)) = self.entries.remove(&oldest_key)
                    && let Some(Ok(image)) = old_item.get() {
                        cx.drop_image(image, Some(window));
                    }

        let item = ImageCacheItem::new(resource, cx);
        let result = item.use_image(window);
        match &result {
            Some(Err(err)) => {
                self.insert_failed_entry(key, err.clone(), frame, now, failed_entry_ttl(resource));
                self.record_failed_resource(resource);
            }
            Some(Ok(_)) => {
                self.mark_resource_recovered(resource);
                self.entries.insert(key, (item, frame));
            }
            None => {
                self.entries.insert(key, (item, frame));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HARD_CAP_IMAGES, LruImageCache, MAX_REPORTED_FAILED_PATHS, select_eviction_keys,
    };
    use gpui::{ImageCacheError, Resource, SharedString, SharedUri, hash};
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn select_eviction_keys_never_evicts_active_or_recent_frame_entries() {
        // 5 active entries in frame 100 while max_cached is 3 -> must NOT evict anything!
        let active: Vec<(u64, u64)> = (1..=5).map(|k| (k, 100)).collect();
        assert!(select_eviction_keys(&active, 100, 3, 6).is_empty());

        // Entries within grace (frames 94..=100) are still protected; stale (<94) are evicted oldest-first
        let mixed = vec![
            (1, 50),  // stale oldest
            (2, 80),  // stale 2nd
            (3, 94),  // within grace (100 - 94 == 6)
            (4, 100), // active
            (5, 100), // active
        ];
        // Need to evict 5 - 3 = 2 stale keys
        assert_eq!(select_eviction_keys(&mixed, 100, 3, 6), vec![1, 2]);
    }

    #[test]
    fn record_failed_resource_dedupes_rotates_and_ignores_non_paths() {
        let mut cache = LruImageCache {
            entries: HashMap::new(),
            failed_entries: HashMap::new(),
            current_frame: 1,
            failed_local_paths: VecDeque::new(),
            reported_failed: HashSet::new(),
            reported_failed_order: VecDeque::new(),
        };

        cache.record_failed_resource(&Resource::Uri(SharedUri::from("https://example.com/a.jpg")));
        cache.record_failed_resource(&Resource::Embedded(SharedString::from("icons/a.svg")));
        assert!(cache.take_failed_local_paths().is_empty());

        let p0 = PathBuf::from("/tmp/cover_0.jpg");
        let r0 = Resource::Path(Arc::<Path>::from(p0.as_path()));
        cache.record_failed_resource(&r0);
        cache.record_failed_resource(&r0);
        assert_eq!(cache.take_failed_local_paths(), vec![p0.clone()]);

        // Still deduplicated after draining while inside the bounded window.
        cache.record_failed_resource(&r0);
        assert!(cache.take_failed_local_paths().is_empty());

        // Once recovered, a subsequent failure is reported again.
        cache.mark_resource_recovered(&r0);
        cache.record_failed_resource(&r0);
        assert_eq!(cache.take_failed_local_paths(), vec![p0.clone()]);

        // Bounded FIFO rotation: new paths beyond MAX_REPORTED_FAILED_PATHS are still recovered.
        for i in 1..=(MAX_REPORTED_FAILED_PATHS + 20) {
            let path = PathBuf::from(format!("/tmp/cover_{i}.jpg"));
            cache.record_failed_resource(&Resource::Path(Arc::<Path>::from(path.as_path())));
        }
        let newest = PathBuf::from(format!("/tmp/cover_{}.jpg", MAX_REPORTED_FAILED_PATHS + 20));
        let drained = cache.take_failed_local_paths();
        assert_eq!(cache.reported_failed.len(), MAX_REPORTED_FAILED_PATHS);
        assert_eq!(drained.len(), MAX_REPORTED_FAILED_PATHS);
        assert!(drained.contains(&newest));
        assert!(!cache.reported_failed.contains(&p0));
    }

    #[test]
    fn negative_cache_caps_expires_and_does_not_refresh_on_hit() {
        let mut cache = LruImageCache {
            entries: HashMap::new(),
            failed_entries: HashMap::new(),
            current_frame: 1,
            failed_local_paths: VecDeque::new(),
            reported_failed: HashSet::new(),
            reported_failed_order: VecDeque::new(),
        };
        let make_err = || {
            ImageCacheError::Io(Arc::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "bad image",
            )))
        };
        let now = Instant::now();
        let ttl = Duration::from_secs(30);

        let p0 = PathBuf::from("/tmp/bad_0.jpg");
        let k0 = hash(&Resource::Path(Arc::<Path>::from(p0.as_path())));
        cache.insert_failed_entry(k0, make_err(), 1, now, ttl);
        assert!(cache.failed_entries.contains_key(&k0));

        cache.clear_failed_for_path(&p0);
        assert!(!cache.failed_entries.contains_key(&k0));

        // Hits must NOT refresh failed_frame or expires_at, and must expire once TTL passes.
        let uri_key = hash(&Resource::Uri(SharedUri::from("https://example.com/transient.jpg")));
        cache.insert_failed_entry(uri_key, make_err(), 10, now, ttl);
        assert!(cache.lookup_failed_entry(uri_key, now + Duration::from_secs(15)).is_some());
        let entry = cache.failed_entries.get(&uri_key).unwrap();
        assert_eq!(entry.failed_frame, 10);
        assert_eq!(entry.expires_at, now + ttl);
        assert!(cache.lookup_failed_entry(uri_key, now + ttl).is_none());
        assert!(!cache.failed_entries.contains_key(&uri_key));

        for i in 0..=(HARD_CAP_IMAGES + 10) {
            cache.insert_failed_entry(i as u64, make_err(), (i + 1) as u64, now, ttl);
        }
        assert_eq!(cache.failed_entries.len(), HARD_CAP_IMAGES);
        assert!(!cache.failed_entries.contains_key(&0));
        assert!(cache.failed_entries.contains_key(&(HARD_CAP_IMAGES as u64 + 10)));
    }
}
