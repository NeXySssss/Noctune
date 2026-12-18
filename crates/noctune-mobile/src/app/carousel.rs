use super::*;
use noctune_core::{PlayerCore, PlayerUiState};
use std::time::Instant;

pub(super) struct Swipe {
    full: bool,
    dir: f64,
    width: f64,
    caption_width: f64,
    offset: f64,
    source: (u64, usize, String),
    target: Option<(usize, Track)>,
    artwork: Option<PathBuf>,
    settle: Option<Settle>,
    waiting: Option<Instant>,
}

struct Settle {
    start: Instant,
    frame: NextFrame,
    to: f64,
}

fn neighbor(
    len: usize,
    current: usize,
    next: bool,
    wrap: bool,
    allowed: impl Fn(usize) -> bool,
) -> Option<usize> {
    if current >= len {
        return None;
    }
    let before = 0..current;
    let after = current + 1..len;
    if next {
        after
            .chain(before.take(if wrap { current } else { 0 }))
            .find(|&i| allowed(i))
    } else {
        before
            .rev()
            .chain(after.rev().take(if wrap { len } else { 0 }))
            .find(|&i| allowed(i))
    }
}

fn adjacent(st: &PlayerUiState, next: bool) -> Option<usize> {
    neighbor(
        st.queue.len(),
        st.queue_index,
        next,
        st.repeat == RepeatMode::Playlist,
        |i| !PlayerCore::is_track_blocked_in_state(st, &st.queue[i]),
    )
}

// The same displacement drives the square cover and the narrower caption.
fn progress(dx: f64, width: f64, available: bool) -> f64 {
    let fraction = (dx / width).clamp(-1.0, 1.0);
    if available {
        fraction
    } else {
        0.14 * (2.4 * fraction).tanh()
    }
}

fn ease(from: f64, to: f64, elapsed: f64) -> f64 {
    let duration = 0.15 + 0.15 * (to - from).abs();
    let t = (elapsed / duration).clamp(0.0, 1.0);
    to + (from - to) * (1.0 - t).powi(3)
}

fn translate(cx: &mut Cx, view: WidgetRef, x: f64) {
    let mut walk = view.walk(cx);
    walk.margin.left = x;
    walk.margin.right = -x;
    view.as_view().set_walk(cx, walk);
}

fn skip(next: bool, source: (u64, usize, String), target: Option<usize>) {
    let Some(core) = runtime::get_core() else {
        return;
    };
    runtime::spawn(async move {
        {
            let st = core.state.read();
            if st.jam.role == JamRole::Guest
                || st.queue_revision != source.0
                || st.queue_index != source.1
                || st.current_track.as_ref().map(|t| &t.id) != Some(&source.2)
                || adjacent(&st, next) != target
            {
                return;
            }
        }
        // Keep the normal radio refill path; a right swipe always goes to the
        // previous card, even when the previous button would restart playback.
        if next {
            core.next_track().await;
        } else if let Some(i) = target {
            core.jump_to_queue_index(i).await;
        }
    });
}

impl App {
    fn place_cards(&self, cx: &mut Cx, x: f64) {
        let Some(s) = &self.carousel else { return };
        let mut pair = |front, back, width: f64| {
            let card = self.ui.widget(cx, front);
            translate(cx, card, x * width);
            let peek = self.ui.widget(cx, back);
            peek.set_visible(cx, s.target.is_some() && x != 0.0);
            if s.target.is_some() {
                translate(cx, peek, (x - s.dir) * width);
            }
        };
        if s.full {
            pair(ids!(art_current), ids!(art_neighbor), s.width);
            pair(
                ids!(caption_current),
                ids!(caption_neighbor),
                s.caption_width,
            );
        } else {
            pair(ids!(mini_current), ids!(mini_neighbor), s.width);
        }
    }

    pub(super) fn clear_carousel(&mut self, cx: &mut Cx) {
        self.place_cards(cx, 0.0);
        self.carousel = None;
    }

    pub(super) fn preview_cover(&mut self, cx: &mut Cx) {
        let Some(s) = &mut self.carousel else { return };
        let Some((_, track)) = &s.target else { return };
        if s.artwork.is_some() {
            return;
        }
        let id = if s.full {
            ids!(art_neighbor.np_cover)
        } else {
            ids!(mini_neighbor.mini_cover)
        };
        let path = track
            .cover_url(400)
            .and_then(|u| visible_cover(&u))
            .or_else(|| {
                track
                    .cover_url(200)
                    .and_then(|u| LISTS.read().cover_paths.get(&u).cloned())
            });
        let image = self.ui.image(cx, id);
        if let Some(p) = path {
            if image.load_image_file_by_path_async(cx, &p).is_ok() {
                s.artwork = Some(p);
            }
        }
        self.ui.widget(cx, id).set_visible(cx, s.artwork.is_some());
        if s.full {
            self.ui
                .view(cx, ids!(art_neighbor.np_placeholder))
                .set_visible(cx, s.artwork.is_none());
        }
    }

    fn begin_swipe(&mut self, cx: &mut Cx, next: bool) {
        self.clear_carousel(cx);
        let full = self.now_playing_open;
        let stage = if full {
            ids!(np_cover_stage)
        } else {
            ids!(mini_open_hit)
        };
        let width = self.ui.widget(cx, stage).area().rect(cx).size.x;
        if width < 1.0 {
            return;
        }
        let Some(core) = runtime::get_core() else {
            return;
        };
        let st = core.state.read();
        let Some(current) = &st.current_track else {
            return;
        };
        if st.jam.role == JamRole::Guest {
            return;
        }
        let target = adjacent(&st, next).map(|i| (i, st.queue[i].clone()));
        let source = (st.queue_revision, st.queue_index, current.id.clone());
        drop(st);
        if let Some((_, track)) = &target {
            let (title, artist) = if full {
                (
                    ids!(caption_neighbor.np_title),
                    ids!(caption_neighbor.np_artist),
                )
            } else {
                (
                    ids!(mini_neighbor.mini_title),
                    ids!(mini_neighbor.mini_artist),
                )
            };
            self.ui
                .label(cx, title)
                .set_text(cx, &track.display_title());
            self.ui
                .label(cx, artist)
                .set_text(cx, &track.artist_names());
            let image = if full {
                ids!(art_neighbor.np_cover)
            } else {
                ids!(mini_neighbor.mini_cover)
            };
            self.ui.image(cx, image).set_texture(cx, None);
        }
        self.carousel = Some(Swipe {
            full,
            dir: if next { -1.0 } else { 1.0 },
            width,
            caption_width: self
                .ui
                .widget(cx, ids!(caption_clip))
                .area()
                .rect(cx)
                .size
                .x,
            source,
            target,
            artwork: None,
            offset: 0.0,
            settle: None,
            waiting: None,
        });
        self.preview_cover(cx);
    }

    pub(super) fn track_gesture(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let pad = if self.now_playing_open {
            ids!(np_cover_stage.press_pad)
        } else {
            ids!(mini_open_hit.press_pad)
        };
        let action = contact(self.ui.widget(cx, pad), actions);
        let (dx, release) = match action {
            Contact::DragX(x) => (x, false),
            Contact::DropX(x) => (x, true),
            Contact::Left => (-64, true),
            Contact::Right => (64, true),
            _ => return false,
        };
        if self
            .carousel
            .as_ref()
            .is_some_and(|s| s.settle.is_some() || s.waiting.is_some())
        {
            return true;
        }
        let next = dx < 0;
        if dx != 0 && self.carousel.as_ref().is_none_or(|s| next != (s.dir < 0.0)) {
            self.begin_swipe(cx, next);
        }
        let Some(s) = &mut self.carousel else {
            return true;
        };
        let dx = f64::from(dx);
        if !release {
            s.offset = progress(dx, s.width, s.target.is_some());
            let x = s.offset;
            self.place_cards(cx, x);
            return true;
        }
        let commit = dx.abs() >= 48.0;
        let index = s.target.as_ref().map(|(i, _)| *i);
        if REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) || s.target.is_none() {
            if commit
                && (index.is_some()
                    || (next && runtime::get_core().is_some_and(|c| c.state.read().wave_active)))
            {
                skip(next, s.source.clone(), index);
            }
            if s.offset == 0.0 || index.is_some() {
                self.clear_carousel(cx);
                return true;
            }
        }
        s.settle = Some(Settle {
            start: Instant::now(),
            frame: cx.new_next_frame(),
            to: if commit && index.is_some() {
                s.dir
            } else {
                0.0
            },
        });
        true
    }

    pub(super) fn carousel_frame(&mut self, cx: &mut Cx, ne: &NextFrameEvent) {
        let Some(s) = &mut self.carousel else { return };
        let Some(end) = &mut s.settle else { return };
        if !ne.set.contains(&end.frame) {
            return;
        }
        let x = ease(s.offset, end.to, end.start.elapsed().as_secs_f64());
        if (x - end.to).abs() > 0.0005 {
            end.frame = cx.new_next_frame();
            self.place_cards(cx, x);
        } else if end.to == 0.0 {
            self.clear_carousel(cx);
        } else {
            let to = end.to;
            s.settle = None;
            s.waiting = Some(Instant::now());
            skip(
                to < 0.0,
                s.source.clone(),
                s.target.as_ref().map(|(i, _)| *i),
            );
            self.place_cards(cx, to);
        }
    }

    pub(super) fn check_carousel(&mut self, cx: &mut Cx) {
        let Some(s) = &self.carousel else { return };
        let changed = runtime::get_core().is_none_or(|core| {
            let st = core.state.read();
            st.current_track.as_ref().map(|t| &t.id) != Some(&s.source.2)
                || (st.queue_index != s.source.1 && s.waiting.is_none())
                || st.jam.role == JamRole::Guest
        });
        if changed
            || s.waiting
                .is_some_and(|start| start.elapsed().as_secs_f64() > 1.5)
        {
            self.clear_carousel(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_repeat_and_blocked_tracks() {
        assert_eq!(neighbor(0, 0, true, true, |_| true), None);
        assert_eq!(neighbor(1, 0, true, true, |_| true), None);
        assert_eq!(neighbor(5, 1, true, false, |i| i != 2), Some(3));
        assert_eq!(neighbor(5, 4, true, true, |i| i != 0), Some(1));
        assert_eq!(neighbor(5, 0, false, false, |_| true), None);
        assert_eq!(neighbor(5, 0, false, true, |i| i != 4), Some(3));
    }

    #[test]
    fn drag_and_settle_are_continuous_in_both_directions() {
        for dir in [-1.0, 1.0] {
            let from = progress(dir * 120.0, 320.0, true);
            assert_eq!(from, dir * 0.375);
            assert!(progress(dir * 120.0, 320.0, false).abs() < 0.14);
            for to in [0.0, dir] {
                assert!((ease(from, to, 0.0) - from).abs() < 1e-8);
                let mut last = from;
                for ms in 1..=310 {
                    let x = ease(from, to, ms as f64 / 1000.0);
                    assert!((x - to).abs() <= (last - to).abs() + 1e-8);
                    last = x;
                }
                assert_eq!(last, to);
            }
        }
    }
}
