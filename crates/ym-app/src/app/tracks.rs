use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::eq_bars;
use gpui::{
    div, prelude::*, px,
    Context, FontWeight, MouseButton, SharedString, Window,
};
use ym_api::Track;

impl YmApp {
    // ─────────────────────────── Spotify Track Table Row ───────────────────────────

    pub(super) fn render_table_header(&self) -> impl IntoElement {
        let cw = self.center_w();
        let show_album = cw >= 620.0;
        let album_w = if cw >= 820.0 {
            self.s(200.0)
        } else {
            self.s(130.0)
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .pb_2()
            .mb_2()
            .border_b_1()
            .border_color(theme::hairline())
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_muted())
            .child(div().w(self.spx(28.)).flex_shrink_0().child("#"))
            .child(div().flex_1().min_w_0().truncate().child("Название"))
            .when(show_album, |d| {
                d.child(div().w(px(album_w)).flex_shrink_0().truncate().child("Альбом"))
            })
            .child(
                div()
                    .w(self.spx(96.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child("Время"),
            )
    }

    pub(super) fn render_track_row(
        &self,
        track: &Track,
        idx: usize,
        source: TrackSource,
        removable_playlist_kind: Option<u64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cw = self.center_w();
        let show_album = cw >= 620.0;
        let album_w = if cw >= 820.0 {
            self.s(200.0)
        } else {
            self.s(130.0)
        };
        let is_cur = self
            .ui
            .current_track
            .as_ref()
            .map(|t| t.id == track.id)
            .unwrap_or(false);
        let liked = self.ui.liked_ids.contains(&track.id);
        let menu_open = self
            .context_menu
            .as_ref()
            .map(|m| m.track.id == track.id && m.index == idx)
            .unwrap_or(false);

        let row_alb_id = track
            .albums
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());
        let row_alb_id2 = row_alb_id.clone();

        let mut row_artists = div()
            .max_w_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_xs()
            .text_color(theme::text_secondary());
        if track.artists.is_empty() {
            row_artists = row_artists.child(track.artist_names());
        } else {
            for (ai, art) in track.artists.iter().enumerate() {
                if ai > 0 {
                    row_artists = row_artists.child(div().flex_shrink_0().mr_1().child(","));
                }
                let aid = art.id.clone();
                row_artists = row_artists.child(
                    div()
                        .id(SharedString::from(format!("tr_art_{}_{}_{}", track.id, idx, ai)))
                        .truncate()
                        .when(!aid.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme::white()).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate(Page::Artist(aid.clone()), cx);
                                }))
                        })
                        .child(art.name.clone()),
                );
            }
        }

        div()
            .id(SharedString::from(format!("tr_{}_{}", track.id, idx)))
            .w_full()
            .min_w_0()
            .h(self.spx(56.0))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .rounded(px(6.))
            .when(is_cur || menu_open, |d| d.bg(theme::bg_row_active()))
            .hover(|s| s.bg(theme::bg_row_hover()))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_track_menu_from_source(
                        source,
                        idx,
                        removable_playlist_kind,
                        ev.position,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play_source(source, idx, false, cx);
            }))
            .child(
                div()
                    .w(self.spx(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(if is_cur && self.ui.is_playing {
                        eq_bars(self.anim_clock, true, theme::accent_gold(), self.s(15.0))
                    } else {
                        div()
                            .text_sm()
                            .whitespace_nowrap()
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("{}", idx + 1))
                    }),
            )
            .child(self.cover_img(track.cover_url(100), 40.0, 5.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .id(SharedString::from(format!("tr_tit_{}_{}", track.id, idx)))
                            .max_w_full()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .when_some(row_alb_id, |d, aid| {
                                d.cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.navigate(Page::Album(aid.clone()), cx);
                                    }))
                            })
                            .child(track.display_title()),
                    )
                    .child(row_artists),
            )
            .when(show_album, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("tr_alb_{}_{}", track.id, idx)))
                        .w(px(album_w))
                        .flex_shrink_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .when_some(row_alb_id2, |d, aid| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme::white()).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate(Page::Album(aid.clone()), cx);
                                }))
                        })
                        .child(track.album_title()),
                )
            })
            .child(
                div()
                    .w(self.spx(96.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("tr_lk_{}_{}", track.id, idx)))
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_like_from_source(source, idx);
                            }))
                            .child(icon(
                                if liked {
                                    Icon::HeartFilled
                                } else {
                                    Icon::HeartOutline
                                },
                                self.s(15.0),
                                if liked {
                                    theme::heart_red()
                                } else {
                                    theme::text_muted()
                                },
                            )),
                    )
                    .child(
                        div()
                            .w(self.spx(36.))
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format_mmss(track.duration_secs())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tr_mn_{}_{}", track.id, idx)))
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_track_menu_from_source(
                                        source,
                                        idx,
                                        removable_playlist_kind,
                                        ev.position,
                                        cx,
                                    );
                                }),
                            )
                            .child(icon(
                                Icon::More,
                                self.s(15.0),
                                if menu_open {
                                    theme::white()
                                } else {
                                    theme::text_muted()
                                },
                            )),
                    ),
            )
    }

    /// True O(1) virtualized track list driven by `self.center_scroll`:
    /// renders ONLY the ~25-35 visible rows + overscan, even for 1,700+ track playlists,
    /// with zero "Show more" buttons and instant lazy cover loading on scroll!
    pub(super) fn render_virtual_tracks(
        &self,
        tracks: &[&Track],
        source: TrackSource,
        removable_playlist_kind: Option<u64>,
        header_offset_px: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let total = tracks.len();
        let row_h = self.s(56.0).max(24.0);
        let scroll_y = (-f32::from(self.center_scroll.offset().y)).max(0.0);
        let vp_h = f32::from(self.center_scroll.bounds().size.height).max(900.0);
        let list_scroll = (scroll_y - self.s(header_offset_px)).max(0.0);
        let overscan = 8usize;

        let start = ((list_scroll / row_h).floor() as usize)
            .saturating_sub(overscan)
            .min(total);
        let visible_count = ((vp_h / row_h).ceil() as usize) + overscan * 2 + 4;
        let end = (start + visible_count).min(total);

        let top_pad = start as f32 * row_h;
        let bot_pad = (total - end) as f32 * row_h;

        let mut list = div()
            .flex()
            .flex_col()
            .px_4()
            .pb_8()
            .child(self.render_table_header());

        if top_pad > 0.5 {
            list = list.child(div().h(px(top_pad)).flex_shrink_0());
        }
        for i in start..end {
            list = list.child(self.render_track_row(
                tracks[i],
                i,
                source,
                removable_playlist_kind,
                cx,
            ));
        }
        if bot_pad > 0.5 {
            list = list.child(div().h(px(bot_pad)).flex_shrink_0());
        }
        list
    }

    pub(super) fn action_chip(
        &self,
        id: &'static str,
        label: &'static str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_full()
            .bg(theme::bg_chip())
            .hover(|s| s.bg(theme::bg_chip_hover()))
            .active(|s| s.opacity(0.72))
            .cursor_pointer()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::white())
            .on_click(on_click)
            .child(label)
    }

}
