//! A single playback-time transition drives scrolling, line brightness and word color.
use crate::theme;
use gpui::{HighlightStyle, Hsla, StyledText};
use noctune_api::TrackLyrics;

/// Interpolate the block-based audio clock between frames. Never run more
/// than 35 ms ahead of a stalled decoder, and follow seeks immediately.
#[derive(Default)]
pub(crate) struct PlaybackClock {
    previous: Option<f64>,
    shown: f64,
}

impl PlaybackClock {
    pub(crate) fn sample(&mut self, secs: f64, dt: f32, playing: bool, speed: f32) -> f64 {
        let previous = self.previous.replace(secs);
        let dt = f64::from(dt.max(0.0));
        let spd = f64::from(speed.clamp(0.25, 4.0));
        if !playing
            || dt <= 0.0
            || previous.is_none_or(|p| {
                let delta = secs - p;
                delta < -0.02 || delta > 0.25
            })
        {
            self.shown = secs;
        } else {
            let predicted = self.shown + dt * spd;
            let corrected = predicted + (secs - predicted) * (1.0 - (-10.0 * dt).exp());
            self.shown = corrected.max(self.shown).min(secs + 0.035 * spd);
        }
        self.shown
    }
}

/// The panel and the full player wrap the same lyrics differently.
#[derive(Default)]
pub(crate) struct Layout {
    last: std::cell::Cell<Option<(f32, f32, bool, f32)>>,
}

impl Layout {
    pub(crate) fn unchanged(
        &self,
        width: f32,
        scale: f32,
        centered: bool,
        transition: f32,
    ) -> bool {
        let key = (width, scale, centered, transition);
        self.last.replace(Some(key)) == Some(key)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Focus {
    pub(crate) index: Option<usize>,
    pub(crate) blend: f32,
}

impl Focus {
    pub(crate) fn at(lyrics: &TrackLyrics, pos: f64) -> Self {
        if !lyrics.synced {
            return Self::default();
        }
        let index = lyrics
            .lines
            .iter()
            .rposition(|line| line.time_secs <= pos + 0.16);
        let blend = index.map_or(0.0, |i| {
            let start = lyrics.lines[i].time_secs;
            let duration = lyrics
                .lines
                .get(i + 1)
                .map_or(0.38, |next| (next.time_secs - start).clamp(0.001, 0.38));
            theme::smoothstep(((pos + 0.16 - start) / duration) as f32)
        });
        Self { index, blend }
    }

    pub(crate) fn strength(self, i: usize) -> f32 {
        match self.index {
            Some(active) if active == i => self.blend,
            Some(active) if active == i + 1 => 1.0 - self.blend,
            _ => 0.0,
        }
    }

    pub(crate) fn opacity(self, i: usize) -> f32 {
        let Some(active) = self.index else {
            return 0.72;
        };
        let at = |line: usize| match i as isize - line as isize {
            ..=-2 => 0.24,
            -1 => 0.35,
            0 => 0.56,
            1 => 0.63,
            2 => 0.46,
            3 => 0.32,
            _ => 0.24,
        };
        let from = active.checked_sub(1).map_or(0.72, at);
        from + (at(active) - from) * self.blend
    }
}

fn word_color(local: f32, idle: Hsla, strength: f32) -> Hsla {
    let sung = theme::smoothstep(local);
    let glow = 4.0 * sung * (1.0 - sung);
    let white = theme::with_alpha(theme::white(), 0.56 + 0.44 * sung);
    let color = theme::lerp_hsla(white, theme::accent_gold(), glow);
    theme::lerp_hsla(idle, color, strength)
}

/// Highlight UTF-8 byte ranges in one text layout, preserving all spaces and wrap points.
pub(crate) fn line_text(text: &str, progress: f32, idle: Hsla, strength: f32) -> StyledText {
    let line = StyledText::new(text.to_owned());
    if strength <= 0.0 {
        return line;
    }
    let weight = |word: &str| word.chars().count() as f32 + 1.4;
    let total = text.split_whitespace().map(weight).sum::<f32>();
    let mut cursor = 0.0;
    let mut byte_offset = 0;
    line.with_highlights(text.split_whitespace().map(|word| {
        let start = byte_offset
            + text[byte_offset..]
                .find(word)
                .expect("word belongs to line");
        byte_offset = start + word.len();
        let len = weight(word);
        let local = (progress * total - cursor) / len;
        cursor += len;
        (
            start..byte_offset,
            HighlightStyle {
                color: Some(word_color(local, idle, strength)),
                ..Default::default()
            },
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::LyricLine;

    #[test]
    fn block_clock_advances_each_frame_and_stops_when_stalled() {
        let mut clock = PlaybackClock::default();
        let mut last = clock.sample(0.0, 0.0, true, 1.0);
        for frame in 1..=120 {
            let audio = (frame * 50 / 120) as f64 / 50.0;
            let now = clock.sample(audio, 1.0 / 120.0, true, 1.0);
            assert!((0.005..0.012).contains(&(now - last)));
            last = now;
        }
        for _ in 0..120 {
            assert!(clock.sample(1.0, 1.0 / 120.0, true, 1.0) <= 1.035);
        }
        assert_eq!(clock.sample(1.0, 0.016, false, 1.0), 1.0);
        assert_eq!(clock.sample(32.0, 0.016, true, 1.0), 32.0);
        assert_eq!(clock.sample(0.0, 0.016, true, 1.0), 0.0);
    }

    #[test]
    fn layout_is_remeasured_when_wrap_changes() {
        let layout = Layout::default();
        assert!(!layout.unchanged(320., 1., false, 1.));
        assert!(layout.unchanged(320., 1., false, 1.));
        assert!(!layout.unchanged(290., 1., false, 1.));
        assert!(!layout.unchanged(290., 1.2, false, 1.));
        assert!(!layout.unchanged(290., 1.2, true, 1.));
    }

    #[test]
    fn focus_transfers_smoothly_and_seeking_is_reversible() {
        let lyrics = TrackLyrics {
            synced: true,
            lines: [1., 3., 5.]
                .map(|time_secs| LyricLine {
                    time_secs,
                    text: "Снег идёт".into(),
                })
                .to_vec(),
            ..Default::default()
        };
        for (t, expected) in [(2.8, 0.), (3.03, 0.5), (3.3, 1.), (2.8, 0.)] {
            let f = Focus::at(&lyrics, t);
            assert!((f.strength(1) - expected).abs() < 0.001);
            assert!((f.strength(0) + f.strength(1) - 1.0).abs() < 0.001);
        }
    }

    #[test]
    fn highlight_does_not_flash_at_word_boundaries() {
        for boundary in [0., 1.] {
            let a = word_color(boundary - 0.001, theme::white(), 1.);
            let b = word_color(boundary + 0.001, theme::white(), 1.);
            assert!(theme::color_dist(a, b) < 0.001 && (a.a - b.a).abs() < 0.001);
        }
    }
}
