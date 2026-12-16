use gpui::{
    hash, App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, Window,
};
use std::collections::HashMap;
use std::sync::Arc;

const MAX_CACHED_IMAGES: usize = 48;

/// Bounded LRU `ImageCache` preventing GPUI's default `RetainAllImageCache` from accumulating
/// dozens of decoded RGBA cover textures (1.4 MiB each) across scrolling & page transitions.
pub struct LruImageCache {
    entries: HashMap<u64, (ImageCacheItem, u64)>,
    clock: u64,
}

impl LruImageCache {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| Self {
            entries: HashMap::with_capacity(MAX_CACHED_IMAGES),
            clock: 0,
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
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;

        if let Some((item, last_used)) = self.entries.get_mut(&key) {
            *last_used = stamp;
            return item.use_image(window);
        }

        if self.entries.len() >= MAX_CACHED_IMAGES {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| *k)
            {
                if let Some((old_item, _)) = self.entries.remove(&oldest_key) {
                    if let Some(Ok(image)) = old_item.get() {
                        cx.drop_image(image, Some(window));
                    }
                }
            }
        }

        let item = ImageCacheItem::new(resource, cx);
        let result = item.use_image(window);
        self.entries.insert(key, (item, stamp));
        result
    }
}
