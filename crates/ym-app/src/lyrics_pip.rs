use crate::icons::{icon, Icon};
use crate::theme;
use gpui::{
    div, prelude::*, px, relative, size, App, Bounds, Context, FontWeight, Hsla, Task,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use ym_core::PlayerCore;

const FALLBACK_LYRIC_TEXT: &str = "Нет синхронизированного текста";

#[derive(Debug, Clone, Default)]
pub struct PipLyricsSnapshot {
    pub track_title: String,
    pub track_artist: String,
    pub is_playing: bool,
    pub current_line: String,
    pub translated_line: Option<String>,
    pub next_line: String,
    pub progress: f32,
}

impl PipLyricsSnapshot {
    fn differs_from(&self, other: &Self) -> bool {
        self.track_title != other.track_title
            || self.track_artist != other.track_artist
            || self.is_playing != other.is_playing
            || self.current_line != other.current_line
            || self.translated_line != other.translated_line
            || self.next_line != other.next_line
            || (self.progress - other.progress).abs() > 0.001
    }
}

pub struct PipLyricsView {
    core: Arc<PlayerCore>,
    rt: Arc<tokio::runtime::Runtime>,
    snapshot: Arc<RwLock<PipLyricsSnapshot>>,
    last_rendered: PipLyricsSnapshot,
    last_theme: (Hsla, Hsla),
}

impl PipLyricsView {
    pub fn new(
        core: Arc<PlayerCore>,
        rt: Arc<tokio::runtime::Runtime>,
        snapshot: Arc<RwLock<PipLyricsSnapshot>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let initial_theme = (theme::bg_island(), theme::accent_gold());

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;

                let ok = this.update(cx, |this, cx| {
                    let current = this
                        .snapshot
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let cur_theme = (theme::bg_island(), theme::accent_gold());

                    if current.differs_from(&this.last_rendered) || cur_theme != this.last_theme {
                        this.last_rendered = current;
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
            last_rendered: initial,
            last_theme: initial_theme,
        }
    }
}

impl Render for PipLyricsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self
            .snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        let title = snap.track_title.trim();
        let artist = snap.track_artist.trim();
        let track_meta = match (title.is_empty(), artist.is_empty()) {
            (false, false) => format!("{title} · {artist}"),
            (false, true) => title.to_string(),
            (true, false) => artist.to_string(),
            (true, true) => "Noctune".to_string(),
        };

        let current_trimmed = snap.current_line.trim();
        let has_current = !current_trimmed.is_empty();
        let active_line = if has_current {
            current_trimmed.to_string()
        } else {
            FALLBACK_LYRIC_TEXT.to_string()
        };

        let translated = snap
            .translated_line
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let next_trimmed = snap.next_line.trim();
        let next_line = (!next_trimmed.is_empty()).then(|| next_trimmed.to_string());

        let progress = snap.progress.clamp(0.0, 1.0);
        let is_playing = snap.is_playing;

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
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.core.toggle_play_pause();
                                let playing = this.core.state.read().is_playing;
                                if let Ok(mut guard) = this.snapshot.write() {
                                    guard.is_playing = playing;
                                }
                                this.last_rendered.is_playing = playing;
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
                            .on_click(cx.listener(|_, _, window, _| {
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
