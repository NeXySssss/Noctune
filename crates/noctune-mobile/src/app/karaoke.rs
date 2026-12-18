use super::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Karaoke {
    request: Option<std::sync::mpsc::Receiver<Option<TrackLyrics>>>,
    frame: Option<NextFrame>,
    last_time: f64,
    last_travel: f64,
    manual_until: Option<Instant>,
    follow: bool,
    offset: f64,
    scroll: bool,
    // Stop trying to center when clamped by the start or end of the list.
    remaining: f64,
}

fn index_at(lines: &[noctune_api::LyricLine], position: f64) -> Option<usize> {
    lines
        .partition_point(|line| line.time_secs <= position)
        .checked_sub(1)
}

impl App {
    pub(super) fn request_lyrics(
        &mut self,
        cx: &mut Cx,
        core: &Arc<noctune_core::PlayerCore>,
        id: String,
    ) {
        let (send, receive) = std::sync::mpsc::channel();
        // Replacing the receiver discards both late errors and late successes.
        self.karaoke = Karaoke {
            request: Some(receive),
            ..Default::default()
        };
        self.ui
            .portal_list(cx, ids!(lyrics_list.list))
            .set_first_id_and_scroll(0, 0.0);
        self.ui.view(cx, ids!(lyrics_return)).set_visible(cx, false);
        self.ui.view(cx, ids!(lyrics_retry)).set_visible(cx, false);
        let client = core.client();
        runtime::spawn(async move {
            let lyrics = match client {
                Some(client) => client.get_lyrics(&id).await.ok(),
                None => None,
            };
            let _ = send.send(lyrics);
        });
    }

    pub(super) fn poll_lyrics(&mut self, cx: &mut Cx) {
        let Some(result) = self
            .karaoke
            .request
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        else {
            return;
        };
        self.karaoke.request = None;
        let mut data = LISTS.write();
        data.lyrics_loading = false;
        data.lyrics_failed = result.is_none();
        data.lyrics = result.filter(|l| Some(&l.track_id) == data.lyrics_track_id.as_ref());
        if let Some(lyrics) = data.lyrics.as_mut().filter(|l| l.synced) {
            lyrics
                .lines
                .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
        }
        let failed = data.lyrics_failed;
        drop(data);
        self.ui.view(cx, ids!(lyrics_retry)).set_visible(cx, failed);
        self.ui.widget(cx, ids!(np_lyrics_stage)).redraw(cx);
        if let Some(core) = runtime::get_core() {
            self.sync_lyrics(cx, core.live_position_secs());
        }
    }

    pub(super) fn sync_lyrics(&mut self, cx: &mut Cx, live_pos: f64) {
        if !self.now_playing_open || !self.lyrics_open || self.suspended {
            return;
        }
        if let Some(core) = runtime::get_core() {
            let st = core.state.read();
            self.karaoke.follow = st.settings.mobile_follow_lyrics;
            self.karaoke.offset = st.settings.mobile_lyrics_offset_ms as f64 / 1000.0;
        }
        self.update_line(cx, live_pos);
        if self.karaoke.frame.is_none() {
            self.karaoke.frame = Some(cx.new_next_frame());
        }
    }

    fn update_line(&mut self, cx: &mut Cx, pos: f64) {
        let mut data = LISTS.write();
        let Some(lyrics) = data.lyrics.as_ref().filter(|l| l.synced) else {
            return;
        };
        let active = index_at(&lyrics.lines, pos + self.karaoke.offset);
        if active == data.active_line {
            return;
        }
        data.previous_line = data.active_line;
        data.active_line = active;
        data.blend = if REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
            1.0
        } else {
            0.0
        };
        drop(data);
        self.karaoke.scroll = self.karaoke.follow;
        self.karaoke.remaining = 0.5;
        self.ui.widget(cx, ids!(np_lyrics_stage)).redraw(cx);
    }

    pub(super) fn follow_now(&mut self, cx: &mut Cx) {
        self.karaoke.manual_until = None;
        self.karaoke.scroll = true;
        self.karaoke.remaining = 0.5;
        self.ui.view(cx, ids!(lyrics_return)).set_visible(cx, false);
        self.karaoke.frame = Some(cx.new_next_frame());
    }

    pub(super) fn lyrics_frame(&mut self, cx: &mut Cx, ne: &NextFrameEvent) {
        if !self.karaoke.frame.is_some_and(|id| ne.set.contains(&id)) {
            return;
        }
        self.karaoke.frame = None;
        if !self.lyrics_open || !self.now_playing_open || self.suspended {
            return;
        }
        let Some(core) = runtime::get_core() else {
            return;
        };
        if !LISTS.read().lyrics.as_ref().is_some_and(|l| l.synced) {
            return;
        }
        let dt = (ne.time - self.karaoke.last_time).clamp(0.0, 0.05);
        self.karaoke.last_time = ne.time;
        self.update_line(cx, core.live_position_secs());
        let list = self.ui.portal_list(cx, ids!(lyrics_list.list));
        let travel = list.user_scroll_travel();
        if (travel - self.karaoke.last_travel).abs() > 0.5 {
            self.karaoke.last_travel = travel;
            self.karaoke.manual_until = Some(Instant::now() + Duration::from_secs(5));
            self.karaoke.scroll = false;
            self.ui.view(cx, ids!(lyrics_return)).set_visible(cx, true);
        }
        if self.karaoke.follow
            && self
                .karaoke
                .manual_until
                .is_some_and(|d| d <= Instant::now())
        {
            self.follow_now(cx);
        }
        let (active, fade) = {
            let mut l = LISTS.write();
            let fade = l.blend < 1.0;
            l.blend = (l.blend + dt as f32 / 0.22).min(1.0);
            (l.active_line, fade)
        };
        if self.karaoke.scroll && self.karaoke.manual_until.is_none() {
            let id = active.unwrap_or_default();
            if let Some(mut rows) = list.borrow_mut() {
                let top = (rows.area().rect(cx).size.y * 0.34).min(120.0);
                if let Some(y) = rows.position_of_item(cx, id) {
                    let delta = top - y;
                    let ease = if REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
                        1.0
                    } else {
                        1.0 - (-16.0 * dt).exp()
                    };
                    let first = rows.first_id();
                    let scroll = rows.first_scroll();
                    rows.set_first_id_and_scroll(first, scroll + delta * ease);
                    self.karaoke.remaining -= dt;
                    self.karaoke.scroll = delta.abs() > 0.6 && self.karaoke.remaining > 0.0;
                } else {
                    rows.set_first_id_and_scroll(id.saturating_sub(1), 0.0);
                    self.karaoke.remaining -= dt;
                    self.karaoke.scroll = self.karaoke.remaining > 0.0;
                }
            }
            list.redraw(cx);
        } else if fade {
            list.redraw(cx);
        }
        if core.state.read().is_playing
            || fade
            || self.karaoke.scroll
            || self.karaoke.manual_until.is_some() && self.karaoke.follow
        {
            self.karaoke.frame = Some(cx.new_next_frame());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intro_duplicates_and_rewind() {
        let lines = [1.0, 2.0, 2.0, 4.0].map(|time_secs| noctune_api::LyricLine {
            time_secs,
            text: String::new(),
        });
        assert_eq!(index_at(&lines, 0.2), None);
        assert_eq!(index_at(&lines, 2.0), Some(2));
        assert_eq!(index_at(&lines, 8.0), Some(3));
        assert_eq!(index_at(&lines, 1.3), Some(0));
    }
}
