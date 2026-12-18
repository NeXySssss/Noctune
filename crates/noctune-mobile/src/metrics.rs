//! Optional local frame and performance counters. No track, account, or request data.

use std::cell::Cell;
use std::time::Instant;

#[derive(Default)]
pub struct Metrics {
    pub enabled: bool,
    pub lists: Cell<u32>,
    pub covers: u32,
    pub syncs: u32,
    pub frames: u32,
    pub slow: u32,
    pub longest: f64,
    pub last: Option<Instant>,
    pub start: Option<Instant>,
    pub blocks: u64,
    pub scroll: f64,
}

impl Metrics {
    pub fn reset_enabled(&mut self, enabled: bool) {
        let blocks = noctune_audio::sink::OUTPUT_SHORT_BLOCKS
            .load(std::sync::atomic::Ordering::Relaxed);
        *self = Self {
            enabled,
            blocks,
            ..Default::default()
        };
    }

    pub fn draw(&mut self, scroll: f64) {
        let now = Instant::now();
        self.start.get_or_insert(now);
        self.scroll = scroll;
        if let Some(last) = self.last.replace(now) {
            let ms = now.duration_since(last).as_secs_f64() * 1000.0;
            if ms < 250.0 {
                self.frames += 1;
                self.slow += u32::from(ms > 20.0);
                self.longest = self.longest.max(ms);
            }
        }
    }

    pub fn report(&mut self) -> Option<String> {
        if self.start?.elapsed().as_secs() < 5 {
            return None;
        }
        let blocks = noctune_audio::sink::OUTPUT_SHORT_BLOCKS
            .load(std::sync::atomic::Ordering::Relaxed);
        let text = format!(
            "{} кадров · >20 мс {} · макс {:.0} мс · UI {} · списки {} · обложки {} · Y {:.0} · аудио {}",
            self.frames,
            self.slow,
            self.longest,
            self.syncs,
            self.lists.get(),
            self.covers,
            self.scroll,
            blocks.saturating_sub(self.blocks)
        );
        *self = Self {
            enabled: true,
            blocks,
            ..Default::default()
        };
        Some(text)
    }
}
