use gpui::{
    hash, App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, Window,
};
use std::collections::HashMap;
use std::sync::Arc;

const MAX_CACHED_IMAGES: usize = 256;
const HARD_CAP_IMAGES: usize = 1024;
const STALE_FRAME_GRACE: u64 = 6;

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
    current_frame: u64,
}

impl LruImageCache {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| Self {
            entries: HashMap::with_capacity(MAX_CACHED_IMAGES),
            current_frame: 1,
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

        if let Some((item, last_frame)) = self.entries.get_mut(&key) {
            *last_frame = frame;
            return item.use_image(window);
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
        self.entries.insert(key, (item, frame));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::select_eviction_keys;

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
}
