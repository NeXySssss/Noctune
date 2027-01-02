use super::NoctuneApp;
use crate::theme::{self};
use crate::widgets::karaoke_dots;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgba,
    Context, FontWeight, ScrollHandle, SharedString,
};

#[derive(PartialEq, Eq)]
struct LyricsLayoutExtraKey {
    show_translations: bool,
    translations_len: usize,
    translations_hash: u64,
    translations_track_id: Option<String>,
    track_id: String,
    large: bool,
}

fn lyrics_layout_extra_unchanged(
    is_fs_lyrics: bool,
    show_translations: bool,
    translations: &[String],
    translations_track_id: Option<&str>,
    track_id: &str,
    large: bool,
) -> bool {
    use std::hash::{Hash, Hasher};
    let translations_hash = if show_translations {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        translations.hash(&mut h);
        h.finish()
    } else {
        0
    };
    thread_local! {
        static PREV: std::cell::RefCell<[Option<LyricsLayoutExtraKey>; 2]> =
            const { std::cell::RefCell::new([None, None]) };
    }
    PREV.with(|cell| {
        let mut slots = cell.borrow_mut();
        let slot = &mut slots[is_fs_lyrics as usize];
        let unchanged = slot.as_ref().is_some_and(|prev| {
            prev.show_translations == show_translations
                && prev.translations_len == translations.len()
                && prev.translations_hash == translations_hash
                && prev.translations_track_id.as_deref() == translations_track_id
                && prev.track_id == track_id
                && prev.large == large
        });
        if !unchanged {
            *slot = Some(LyricsLayoutExtraKey {
                show_translations,
                translations_len: translations.len(),
                translations_hash,
                translations_track_id: translations_track_id.map(str::to_owned),
                track_id: track_id.to_owned(),
                large,
            });
        }
        unchanged
    })
}

impl NoctuneApp {
    /// Full Karaoke synchronized lyrics scroller:
    /// - Direct children indexed by `ScrollHandle::bounds_for_item(i + 1)` for smooth spring auto-scroll
    /// - Real-time monitor-VSync word-by-word Karaoke sweep on the active line + hairline progress underline
    /// - Animated pulsing 3-dot instrumental indicator (`• • •`) during intros and long pauses
    /// - Apple Music depth-of-field opacity falloff + click any line to seek immediately
    pub(super) fn render_lyrics_scroll(
        &self,
        id: &'static str,
        scroll_handle: &ScrollHandle,
        large: bool,
        centered: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_fs_lyrics = id != "right_lyrics_scroll";
        // Paint the SmoothScroll wheel interceptor as a sibling overlay after `scroller` so its
        // bubble-phase handler stops propagation before GPUI's built-in `overflow_y_scroll`
        // listener, while keeping lyric lines as direct children for `bounds_for_item(i + 1)`.
        let wrap_scroll = |scroller: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>| {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when(is_fs_lyrics, |d| d.h_full())
                .flex()
                .flex_col()
                .child(scroller)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .on_scroll(cx.listener(move |this, ev: &gpui::ScrollEvent, _, cx| {
                            let handled = if is_fs_lyrics {
                                this.fs_lyrics_scroll.on_wheel(ev)
                            } else {
                                this.lyrics_scroll.on_wheel(ev)
                            };
                            if handled {
                                // Pause auto-scroll briefly and glide smoothly with mouse wheel!
                                this.lyrics_user_cooldown = 3.5;
                                cx.stop_propagation();
                                cx.notify();
                            }
                        })),
                )
        };

        let mut scroller = div()
            .id(id)
            .track_scroll(scroll_handle)
            .when(!is_fs_lyrics, |d| d.opacity(0.45 + 0.55 * theme::smoothstep(self.right_tab_anim)))
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(self.spx(if large { 14.0 } else { 8.0 }))
            .px(self.spx(if centered { 36.0 } else if large { 24.0 } else { 14.0 }));

        if self.ui.current_track.is_none() {
            return wrap_scroll(
                scroller.child(
                    div()
                        .py_10()
                        .flex()
                        .flex_col()
                        .when(centered, |d| d.items_center())
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("Включи трек, чтобы увидеть текст"),
                        ),
                ),
                cx,
            );
        }

        if let Some(ref err) = self.lyrics_error {
            return wrap_scroll(
                scroller.child(
                    div()
                        .py_10()
                        .flex()
                        .flex_col()
                        .when(centered, |d| d.items_center())
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child(err.clone()),
                        ),
                ),
                cx,
            );
        }

        let Some(ref lyr) = self.lyrics else {
            return wrap_scroll(
                scroller.child(
                    div()
                        .py_10()
                        .flex()
                        .items_center()
                        .when(centered, |d| d.justify_center())
                        .gap_3()
                        .child(karaoke_dots(self.anim_clock, 0.5, large))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_muted())
                                .child("Загружаю текст песни..."),
                        ),
                ),
                cx,
            );
        };

        if lyr.lines.is_empty() {
            return wrap_scroll(
                scroller.child(
                    div()
                        .py_10()
                        .flex()
                        .flex_col()
                        .when(centered, |d| d.items_center())
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("Текст песни недоступен"),
                        ),
                ),
                cx,
            );
        }

        let pos = self.live_pos_secs;
        let focus = crate::karaoke::Focus::at(lyr, pos);
        let show_translations = self.ui.settings.modules.lyrics_plus
            && self.lyrics_translate_enabled
            && self.lyrics_translations_track_id.is_some()
            && self.lyrics_translations_track_id.as_deref() == self.lyrics_track_id.as_deref();

        // Child 0: top breathing room + live instrumental intro dots before first line
        let first_ts = lyr.lines.iter().find(|l| !l.text.is_empty()).map(|l| l.time_secs);
        let in_intro = lyr.synced && first_ts.map(|t| t > 1.2 && pos + 0.12 < t).unwrap_or(false);
        let intro_prog = first_ts
            .map(|t| (pos / t.max(0.5)).clamp(0.0, 1.0) as f32)
            .unwrap_or(0.0);
        scroller = scroller.child(
            div()
                .h(self.spx(if large { 84.0 } else { 48.0 }))
                .flex_shrink_0()
                .items_center()
                .flex()
                .when(centered, |d| d.justify_center())
                .when(in_intro, |d| {
                    d.child(karaoke_dots(self.anim_clock, intro_prog, large))
                }),
        );

        // Keep measured heights for distant lines, so scrolling and seeking retain
        // accurate offsets without shaping every word of the song on every frame.
        let (width, transition) = if is_fs_lyrics {
            (self.viewport_w, self.fs_anim)
        } else {
            (self.effective_pane_widths().2, self.right_width_anim)
        };
        let layout_unchanged = self.lyrics_layouts[is_fs_lyrics as usize]
            .unchanged(width, self.ui_scale, centered, transition);
        let extra_unchanged = lyrics_layout_extra_unchanged(
            is_fs_lyrics,
            show_translations,
            &self.lyrics_translations,
            self.lyrics_translations_track_id.as_deref(),
            &lyr.track_id,
            large,
        );
        let measured = layout_unchanged
            && extra_unchanged
            && scroll_handle.children_count() == lyr.lines.len() + 2;
        let near = scroll_handle.top_item().saturating_sub(6)..=scroll_handle.bottom_item() + 6;

        // Children 1..=N: lyric lines (index `i` is child `i + 1`)
        for (i, line) in lyr.lines.iter().enumerate() {
            if measured && !near.contains(&(i + 1))
                && let Some(bounds) = scroll_handle.bounds_for_item(i + 1)
            {
                scroller = scroller.child(div().h(bounds.size.height).flex_shrink_0());
                continue;
            }
            let strength = focus.strength(i);
            let ts = line.time_secs;
            let synced = lyr.synced;

            // Compute next timestamp for real-time vocal pacing & instrumental gap detection
            let next_ts = lyr.lines.get(i + 1).map(|l| l.time_secs);

            if line.text.is_empty() {
                // Empty line in LRC marks an instrumental interlude
                let show_dots = strength > 0.0 && synced;
                let gap_prog = if let Some(nt) = next_ts {
                    ((pos - ts) / (nt - ts).max(0.5)).clamp(0.0, 1.0) as f32
                } else {
                    0.5
                };
                scroller = scroller.child(
                    div()
                        .h(self.spx(if large { 34.0 } else { 28.0 }))
                        .flex_shrink_0()
                        .opacity(strength)
                        .flex()
                        .items_center()
                        .when(centered, |d| d.justify_center())
                        .when(show_dots, |d| {
                            d.child(karaoke_dots(self.anim_clock, gap_prog, large))
                        }),
                );
                continue;
            }

            let size = self.s(if centered { 30.0 } else if large { 23.0 } else { 15.0 });
            let duration = next_ts.map_or(4.5, |end| (end - ts).max(0.1));
            let vocal = if strength > 0.0 {
                let estimate = (line.text.chars().count() as f64 * 0.082).clamp(1.4, 7.2);
                duration.min(estimate.max(duration * 0.70))
            } else {
                duration
            };
            let progress = ((pos - ts) / vocal).clamp(0.0, 1.0) as f32;
            let pause = duration - vocal;
            let gap = pause > 2.4 && pos > ts + vocal;
            let idle = theme::with_alpha(theme::white(), focus.opacity(i));
            let text = crate::karaoke::line_text(&line.text, progress, idle, strength);
            let inset = self.s(if centered { 20.0 } else { 14.0 });
            let translation = if show_translations {
                self.lyrics_translations
                    .get(i)
                    .map(|s| s.trim())
                    .filter(|t| !t.is_empty() && *t != line.text.trim())
                    .map(|s| s.to_string())
            } else {
                None
            };

            // All rows retain the same metrics through the handoff, even for wrapped lines.
            let row = div()
                .id(SharedString::from(format!("{id}_lyr_{i}")))
                .relative()
                .flex_shrink_0()
                .px(px(inset))
                .py(self.spx(if large { 12.0 } else { 9.0 }))
                .rounded(px(12.))
                .bg(theme::with_alpha(theme::white(), 0.065 * strength))
                .border_l(px(if centered { 0.0 } else { 3.0 }))
                .border_color(theme::with_alpha(theme::accent_gold(), strength))
                .text_size(px(size))
                .font_weight(FontWeight::BOLD)
                .text_color(idle)
                .when(centered, |d| d.text_center())
                .when(synced, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)).text_color(theme::white()))
                        .active(|s| s.opacity(0.8))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.live_pos_secs = ts;
                            this.ui.position_secs = ts;
                            this.lyrics_user_cooldown = 0.0;
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.seek_secs(ts).await });
                            cx.notify();
                        }))
                })
                .child(text)
                .when_some(translation, |d, tr_line| {
                    let sub_col = theme::with_alpha(
                        theme::accent_gold(),
                        (0.55 + 0.35 * strength).clamp(0.0, 1.0),
                    );
                    let mut sub = div()
                        .mt_1()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(sub_col)
                        .when(centered, |s| s.text_center());
                    sub = if large { sub.text_sm() } else { sub.text_xs() };
                    d.child(sub.child(tr_line))
                })
                .when(strength > 0.0, |d| {
                    let bar = div()
                        .absolute()
                        .bottom(px(3.0))
                        .left(px(inset))
                        .right(px(inset))
                        .h(px(2.5))
                        .rounded_full()
                        .opacity(strength)
                        .bg(rgba(0xffffff1a))
                        .child(div().h_full().w(relative(progress)).rounded_full()
                            .bg(linear_gradient(
                                90.0,
                                linear_color_stop(theme::accent_gold(), 0.0),
                                linear_color_stop(theme::white(), 1.0),
                            )));
                    d.child(bar)
                })
                .when(duration > 8.0, |d| {
                    // Reserve space for instrumental dots before they become visible.
                    d.child(div().h(self.spx(32.)).flex().items_center()
                        .when(centered, |d| d.justify_center())
                        .when(gap && strength > 0., |d| {
                            let elapsed = (pos - ts - vocal) as f32;
                            d.opacity(strength * theme::smoothstep(elapsed / 0.24))
                                .child(karaoke_dots(self.anim_clock, elapsed / pause as f32, large))
                        }))
                });
            scroller = scroller.child(row);
        }

        // Songwriters credit + generous bottom breathing space so final lines center cleanly
        let writers_text = if lyr.writers.is_empty() {
            None
        } else {
            Some(format!("Авторы: {}", lyr.writers.join(", ")))
        };
        scroller = scroller.child(
            div()
                .pt_6()
                .pb(self.spx(if large { 240.0 } else { 140.0 }))
                .px_3()
                .flex()
                .when(centered, |d| d.justify_center())
                .when_some(writers_text, |d, w| {
                    d.child(div().text_xs().text_color(theme::text_muted()).child(w))
                }),
        );

        wrap_scroll(scroller, cx)
    }

}
