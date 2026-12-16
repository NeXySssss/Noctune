use crate::icons::{icon, Icon};
use crate::theme;
use gpui::{
    div, prelude::*, px, relative, size, App, Bounds, Context, FontWeight, Hsla, Task,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use ym_api::TrackLyrics;
use ym_core::PlayerCore;

const FALLBACK_LYRIC_TEXT: &str = "Нет синхронизированного текста";

#[derive(Debug, Clone, Default)]
pub struct PipLyricsSnapshot {
    pub revision: u64,
    pub track_title: String,
    pub track_artist: String,
    pub duration_secs: f64,
    pub is_playing: bool,
    pub playback_speed: f32,
    pub lyrics: Option<TrackLyrics>,
    pub translations: Option<Vec<String>>,
    pub closed: bool,
}

pub struct PipLyricsView {
    core: Arc<PlayerCore>,
    rt: Arc<tokio::runtime::Runtime>,
    snapshot: Arc<RwLock<PipLyricsSnapshot>>,
    last_revision: u64,
    last_playing: bool,
    last_theme: (Hsla, Hsla),
    clock: crate::karaoke::PlaybackClock,
    last_frame_at: Option<Instant>,
}

impl PipLyricsView {
    pub fn new(
        core: Arc<PlayerCore>,
        rt: Arc<tokio::runtime::Runtime>,
        snapshot: Arc<RwLock<PipLyricsSnapshot>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = {
            let mut s = snapshot.write().unwrap_or_else(|e| e.into_inner());
            s.closed = false;
            s.clone()
        };
        let initial_theme = (theme::bg_island(), theme::accent_gold());

        // Low-overhead state watcher only for track/lyrics/pause transitions when idle;
        // smooth lyric sweeps and progress use true monitor VSync via `request_animation_frame`.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;

                let ok = this.update(cx, |this, cx| {
                    let (rev, playing) = {
                        let s = this.snapshot.read().unwrap_or_else(|e| e.into_inner());
                        (s.revision, s.is_playing)
                    };
                    let cur_theme = (theme::bg_island(), theme::accent_gold());
                    let core_playing = this.core.state.read().is_playing;

                    if rev != this.last_revision
                        || playing != this.last_playing
                        || core_playing != this.last_playing
                        || cur_theme != this.last_theme
                    {
                        this.last_revision = rev;
                        this.last_playing = playing || core_playing;
                        this.last_theme = cur_theme;
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            core,
            rt,
            snapshot,
            last_revision: initial.revision,
            last_playing: initial.is_playing,
            last_theme: initial_theme,
            clock: Default::default(),
            last_frame_at: None,
        }
    }
}

impl Drop for PipLyricsView {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.snapshot.write() {
            guard.closed = true;
        }
    }
}

impl Render for PipLyricsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = self
            .last_frame_at
            .replace(now)
            .map(|prev| (now - prev).as_secs_f32().clamp(0.0, 0.05))
            .unwrap_or(0.0);

        let snap = self
            .snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.last_revision = snap.revision;

        let core_snap = {
            let st = self.core.state.read();
            (
                st.is_playing,
                st.playback_speed,
                st.duration_secs,
                st.current_track
                    .as_ref()
                    .map(|t| (t.display_title(), t.artist_names())),
            )
        };
        let is_playing = core_snap.0;
        let speed = if snap.playback_speed > 0.1 {
            snap.playback_speed
        } else {
            core_snap.1
        };
        let duration_secs = if core_snap.2 > 0.5 {
            core_snap.2
        } else {
            snap.duration_secs
        };
        self.last_playing = is_playing;

        let raw_pos = self.core.live_position_secs();
        let live_pos = self.clock.sample(raw_pos, dt, is_playing, speed);

        if is_playing && window.is_visible() {
            window.request_animation_frame();
        } else {
            self.last_frame_at = None;
        }

        let (title, artist) = if let Some((t, a)) = core_snap.3 {
            (t, a)
        } else {
            (snap.track_title.clone(), snap.track_artist.clone())
        };
        let track_meta = match (title.trim().is_empty(), artist.trim().is_empty()) {
            (false, false) => format!("{} · {}", title.trim(), artist.trim()),
            (false, true) => title.trim().to_string(),
            (true, false) => artist.trim().to_string(),
            (true, true) => "Noctune".to_string(),
        };

        let (current_line, translated, next_line) = if let Some(ref lyr) = snap.lyrics {
            let focus = crate::karaoke::Focus::at(lyr, live_pos);
            if let Some(idx) = focus.index {
                let cur = lyr
                    .lines
                    .get(idx)
                    .map(|l| l.text.trim().to_string())
                    .unwrap_or_default();
                let tr = snap
                    .translations
                    .as_ref()
                    .and_then(|vec| vec.get(idx))
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty() && *t != cur);
                let nxt = lyr
                    .lines
                    .get(idx + 1..)
                    .and_then(|rest| rest.iter().find(|l| !l.text.trim().is_empty()))
                    .map(|l| l.text.trim().to_string())
                    .unwrap_or_default();
                (cur, tr, nxt)
            } else {
                let first = lyr
                    .lines
                    .iter()
                    .find(|l| !l.text.trim().is_empty())
                    .map(|l| l.text.trim().to_string())
                    .unwrap_or_default();
                (first, None, String::new())
            }
        } else {
            (String::new(), None, String::new())
        };

        let has_current = !current_line.is_empty();
        let active_line = if has_current {
            current_line
        } else {
            FALLBACK_LYRIC_TEXT.to_string()
        };
        let next_line = (!next_line.is_empty()).then_some(next_line);

        let progress = if duration_secs > 0.5 {
            (live_pos / duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let top_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(icon(
                        Icon::Lyrics,
                        12.0,
                        if is_playing {
                            theme::accent_gold()
                        } else {
                            theme::text_muted()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child(track_meta),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("pip_prev")
                            .size(px(26.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, _| {
                                let core = this.core.clone();
                                this.rt.spawn(async move { core.prev_track().await });
                            }))
                            .child(icon(Icon::Prev, 13.0, theme::text_secondary())),
                    )
                    .child(
                        div()
                            .id("pip_play_pause")
                            .size(px(26.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.core.toggle_play_pause();
                                let playing = this.core.state.read().is_playing;
                                if let Ok(mut guard) = this.snapshot.write() {
                                    guard.is_playing = playing;
                                }
                                this.last_playing = playing;
                                if playing {
                                    window.request_animation_frame();
                                }
                                cx.notify();
                            }))
                            .child(icon(
                                if is_playing { Icon::Pause } else { Icon::Play },
                                13.0,
                                theme::text_primary(),
                            )),
                    )
                    .child(
                        div()
                            .id("pip_next")
                            .size(px(26.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, _| {
                                let core = this.core.clone();
                                this.rt.spawn(async move { core.next_track().await });
                            }))
                            .child(icon(Icon::Next, 13.0, theme::text_secondary())),
                    )
                    .child(div().w(px(1.)).h(px(12.)).mx(px(2.)).bg(theme::hairline()))
                    .child(
                        div()
                            .id("pip_close")
                            .size(px(26.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, _| {
                                if let Ok(mut guard) = this.snapshot.write() {
                                    guard.closed = true;
                                }
                                window.remove_window();
                            }))
                            .child(icon(Icon::Close, 13.0, theme::text_muted())),
                    ),
            );

        let middle_lyrics = div()
            .flex_1()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_center()
            .gap_0p5()
            .child(
                div()
                    .w_full()
                    .truncate()
                    .whitespace_nowrap()
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text_primary())
                    .when(!has_current, |d| d.opacity(0.55))
                    .child(active_line),
            )
            .when_some(translated, |d, line| {
                d.child(
                    div()
                        .w_full()
                        .truncate()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_gold())
                        .child(line),
                )
            })
            .when_some(next_line, |d, line| {
                d.child(
                    div()
                        .w_full()
                        .truncate()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(line),
                )
            });

        let progress_bar = div()
            .w_full()
            .h(px(2.))
            .flex_shrink_0()
            .rounded_full()
            .bg(theme::hairline())
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(relative(progress))
                    .rounded_full()
                    .bg(theme::accent_gold()),
            );

        div()
            .size_full()
            .bg(theme::bg_island())
            .border_1()
            .border_color(theme::hairline())
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .justify_between()
            .gap_2()
            .overflow_hidden()
            .child(top_row)
            .child(middle_lyrics)
            .child(progress_bar)
    }
}

pub fn open_pip_lyrics_window(
    core: Arc<PlayerCore>,
    rt: Arc<tokio::runtime::Runtime>,
    snapshot: Arc<RwLock<PipLyricsSnapshot>>,
    cx: &mut App,
) -> Task<anyhow::Result<WindowHandle<PipLyricsView>>> {
    let bounds = Bounds::centered(None, size(px(520.), px(148.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(360.), px(112.))),
            kind: WindowKind::Floating,
            app_id: Some("noctune-lyrics".to_string()),
            titlebar: Some(TitlebarOptions {
                title: Some("Noctune — Текст".into()),
                appears_transparent: cfg!(windows),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |_window, cx| cx.new(|cx| PipLyricsView::new(core, rt, snapshot, cx)),
    )
}
