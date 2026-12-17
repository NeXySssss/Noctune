use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::eq_bars;
use gpui::{
    div, prelude::*, px, rgba,
    Context, FontWeight, MouseButton, SharedString, Window,
};
use std::collections::BTreeSet;
use ym_api::Track;

struct TrackRowArgs<'a> {
    track: &'a Track,
    display_idx: usize,
    orig_idx: usize,
    source: TrackSource,
    use_transformed_play: bool,
    removable_playlist_kind: Option<u64>,
}

impl YmApp {
    pub(super) fn has_active_track_view_transform(&self) -> bool {
        let sort_enabled =
            self.ui.settings.modules.playlist_tools || self.ui.settings.modules.tagify;
        let sort_active = sort_enabled && self.track_sort != TrackSortMode::Default;
        let tag_active = self.ui.settings.modules.tagify && self.track_tag_filter.is_some();
        sort_active || tag_active
    }

    pub(super) fn apply_track_sort_and_tag_filter(&self, tracks: &[Track]) -> Vec<(usize, Track)> {
        let refs: Vec<&Track> = tracks.iter().collect();
        self.apply_track_sort_and_tag_filter_refs(&refs)
            .into_iter()
            .map(|(idx, tr)| (idx, tr.clone()))
            .collect()
    }

    pub(super) fn apply_track_sort_and_tag_filter_refs<'a>(
        &self,
        tracks: &[&'a Track],
    ) -> Vec<(usize, &'a Track)> {
        let active_tag = if self.ui.settings.modules.tagify {
            self.track_tag_filter.as_deref()
        } else {
            None
        };
        let mut items: Vec<(usize, &'a Track)> = tracks
            .iter()
            .enumerate()
            .filter_map(|(i, &tr)| {
                if let Some(tag) = active_tag {
                    let has_tag = self
                        .ui
                        .track_tags
                        .get(&tr.id)
                        .map(|tags| tags.iter().any(|t| t == tag))
                        .unwrap_or(false);
                    if !has_tag {
                        return None;
                    }
                }
                Some((i, tr))
            })
            .collect();

        let sort_enabled =
            self.ui.settings.modules.playlist_tools || self.ui.settings.modules.tagify;
        if !sort_enabled {
            return items;
        }

        match self.track_sort {
            TrackSortMode::Default => {}
            TrackSortMode::Title => {
                items.sort_by(|(ia, a), (ib, b)| {
                    a.display_title()
                        .to_lowercase()
                        .cmp(&b.display_title().to_lowercase())
                        .then_with(|| ia.cmp(ib))
                });
            }
            TrackSortMode::Artist => {
                items.sort_by(|(ia, a), (ib, b)| {
                    a.artist_names()
                        .to_lowercase()
                        .cmp(&b.artist_names().to_lowercase())
                        .then_with(|| {
                            a.display_title()
                                .to_lowercase()
                                .cmp(&b.display_title().to_lowercase())
                        })
                        .then_with(|| ia.cmp(ib))
                });
            }
            TrackSortMode::Duration => {
                items.sort_by(|(ia, a), (ib, b)| {
                    a.duration_ms.cmp(&b.duration_ms).then_with(|| ia.cmp(ib))
                });
            }
            TrackSortMode::Bpm => {
                items.sort_by(|(ia, a), (ib, b)| {
                    let ba = self
                        .ui
                        .dj_analyses
                        .get(&a.id)
                        .map(|d| d.bpm)
                        .filter(|v| *v > 0.0);
                    let bb = self
                        .ui
                        .dj_analyses
                        .get(&b.id)
                        .map(|d| d.bpm)
                        .filter(|v| *v > 0.0);
                    match (ba, bb) {
                        (Some(x), Some(y)) => x
                            .partial_cmp(&y)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| ia.cmp(ib)),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => ia.cmp(ib),
                    }
                });
            }
            TrackSortMode::Rating => {
                items.sort_by(|(ia, a), (ib, b)| {
                    let ra = self.ui.track_ratings.get(&a.id).copied().unwrap_or(0);
                    let rb = self.ui.track_ratings.get(&b.id).copied().unwrap_or(0);
                    rb.cmp(&ra).then_with(|| ia.cmp(ib))
                });
            }
        }
        items
    }

    pub(super) fn play_transformed_source(
        &mut self,
        source: TrackSource,
        start_index: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.has_active_track_view_transform() {
            self.play_source(source, start_index, shuffle, cx);
            return;
        }
        let base = self.tracks_for_source(source);
        let tracks: Vec<Track> = self
            .apply_track_sort_and_tag_filter(&base)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        if tracks.is_empty() {
            return;
        }
        if shuffle {
            self.play_shuffled(tracks, cx);
        } else {
            let clamped = start_index.min(tracks.len().saturating_sub(1));
            self.play_list(tracks, clamped, cx);
        }
    }

    pub(super) fn render_sort_tag_toolbar(
        &self,
        id_prefix: &'static str,
        tracks: &[&Track],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        let mut sort_row = div()
            .w_full()
            .border_b_1()
            .border_color(theme::hairline())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_4()
            .child({
                let mut tabs = div().min_w_0().flex().flex_wrap().items_center().gap_4();
                for (si, mode) in [
                    TrackSortMode::Default,
                    TrackSortMode::Title,
                    TrackSortMode::Artist,
                    TrackSortMode::Duration,
                    TrackSortMode::Bpm,
                    TrackSortMode::Rating,
                ]
                .into_iter()
                .enumerate()
                {
                    let active = self.track_sort == mode;
                    tabs = tabs.child(
                        div()
                            .id(SharedString::from(format!("{id_prefix}_sort_{si}")))
                            .pt_1()
                            .pb_2()
                            .cursor_pointer()
                            .border_b_2()
                            .border_color(if active {
                                accent
                            } else {
                                rgba(0x00000000).into()
                            })
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                theme::white()
                            } else {
                                theme::text_muted()
                            })
                            .hover(|s| s.text_color(theme::white()))
                            .whitespace_nowrap()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.track_sort != mode {
                                    this.track_sort = mode;
                                    this.center_scroll.reset();
                                    cx.notify();
                                }
                            }))
                            .child(mode.label()),
                    );
                }
                tabs
            });

        let mut unique_tags = BTreeSet::new();
        if self.ui.settings.modules.tagify {
            if !self.ui.track_tags.is_empty() {
                for tr in tracks {
                    if let Some(tags) = self.ui.track_tags.get(&tr.id) {
                        for tag in tags {
                            let clean = tag.trim();
                            if !clean.is_empty() {
                                unique_tags.insert(clean.to_string());
                            }
                        }
                    }
                }
            }
            if let Some(ref active_tag) = self.track_tag_filter {
                unique_tags.insert(active_tag.clone());
            }
        }

        let show_tags = self.ui.settings.modules.tagify && !unique_tags.is_empty();
        if show_tags {
            let mut tag_strip = div()
                .min_w_0()
                .pb_1()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5();
            let all_active = self.track_tag_filter.is_none();
            tag_strip = tag_strip.child(
                div()
                    .id(SharedString::from(format!("{id_prefix}_tag_all")))
                    .px_2()
                    .py_0p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(if all_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .whitespace_nowrap()
                    .bg(if all_active {
                        theme::with_alpha(accent, 0.16)
                    } else {
                        rgba(0xffffff0a).into()
                    })
                    .text_color(if all_active {
                        accent
                    } else {
                        theme::text_muted()
                    })
                    .hover(|s| s.text_color(theme::white()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.track_tag_filter.is_some() {
                            this.track_tag_filter = None;
                            this.center_scroll.reset();
                            cx.notify();
                        }
                    }))
                    .child("Все теги"),
            );

            let mut visible_tags: Vec<String> = unique_tags.into_iter().take(12).collect();
            if let Some(ref active_tag) = self.track_tag_filter
                && !visible_tags.iter().any(|t| t == active_tag)
            {
                if visible_tags.len() >= 12 {
                    visible_tags.pop();
                }
                visible_tags.push(active_tag.clone());
            }

            for (ti, tag) in visible_tags.into_iter().enumerate() {
                let active = self.track_tag_filter.as_deref() == Some(tag.as_str());
                let tag_click = tag.clone();
                tag_strip = tag_strip.child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}_tag_{ti}")))
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .whitespace_nowrap()
                        .bg(if active {
                            theme::with_alpha(accent, 0.16)
                        } else {
                            rgba(0xffffff0a).into()
                        })
                        .text_color(if active {
                            accent
                        } else {
                            theme::text_secondary()
                        })
                        .hover(|s| s.text_color(theme::white()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.track_tag_filter.as_deref() == Some(tag_click.as_str()) {
                                this.track_tag_filter = None;
                            } else {
                                this.track_tag_filter = Some(tag_click.clone());
                            }
                            this.center_scroll.reset();
                            cx.notify();
                        }))
                        .child(format!("#{tag}")),
                );
            }
            sort_row = sort_row.child(tag_strip);
        }

        div().px_8().pb_3().child(sort_row)
    }

    // ─────────────────────────── Spotify Track Table Row ───────────────────────────

    pub(super) fn render_table_header(&self) -> impl IntoElement {
        let cw = self.center_w();
        let show_album = cw >= self.s(620.0);
        let album_w = if cw >= self.s(820.0) {
            self.s(200.0)
        } else {
            self.s(130.0)
        };
        let right_w = if self.ui.settings.modules.tagify {
            self.spx(148.)
        } else {
            self.spx(116.)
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
                    .w(right_w)
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child("Время"),
            )
    }

    /// True when Yandex Music marks `track` as unavailable/blocked (RKN / no-rights)
    /// and neither offline cache, local override, nor active Uncensor manifest provides it.
    pub(super) fn is_track_blocked_by_ym(&self, track: &Track) -> bool {
        if track.id.is_empty() || track.id.starts_with("generative:") {
            return false;
        }
        if self.ui.offline_ids.contains(&track.id)
            || self
                .ui
                .settings
                .modules
                .local_audio_overrides
                .contains_key(&track.id)
            || (self.ui.settings.modules.prefer_original_tracks
                && self.ui.uncensor_manifest_ids.contains(&track.id))
        {
            return false;
        }
        track.is_unavailable() || self.ui.unavailable_track_ids.contains(&track.id)
    }

    pub(super) fn blocked_track_badge(&self) -> gpui::Div {
        let red = theme::danger_red();
        div()
            .flex_shrink_0()
            .px_1p5()
            .py(px(1.))
            .rounded(px(4.))
            .bg(theme::with_alpha(red, 0.18))
            .border_1()
            .border_color(theme::with_alpha(red, 0.45))
            .text_size(self.spx(10.0))
            .line_height(self.spx(12.0))
            .font_weight(FontWeight::BOLD)
            .text_color(red)
            .whitespace_nowrap()
            .child("Заблокирован")
    }

    pub(super) fn render_track_row(
        &self,
        track: &Track,
        idx: usize,
        source: TrackSource,
        removable_playlist_kind: Option<u64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_track_row_inner(
            TrackRowArgs {
                track,
                display_idx: idx,
                orig_idx: idx,
                source,
                use_transformed_play: false,
                removable_playlist_kind,
            },
            cx,
        )
    }

    fn render_track_row_inner(
        &self,
        args: TrackRowArgs<'_>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let TrackRowArgs {
            track,
            display_idx,
            orig_idx,
            source,
            use_transformed_play,
            removable_playlist_kind,
        } = args;
        let cw = self.center_w();
        let show_album = cw >= self.s(620.0);
        let album_w = if cw >= self.s(820.0) {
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
        let is_blocked_ym = self.is_track_blocked_by_ym(track);
        let red = theme::danger_red();
        let liked = self.ui.liked_ids.contains(&track.id);
        let menu_open = self
            .context_menu
            .as_ref()
            .map(|m| m.track.id == track.id && m.index == orig_idx)
            .unwrap_or(false);

        let dj_pill = if self.ui.settings.modules.dj_info_credits {
            self.ui.dj_analyses.get(&track.id).and_then(|a| {
                if a.bpm > 0.0 {
                    let key_str = if !a.camelot.is_empty() {
                        a.camelot.as_str()
                    } else {
                        a.key_name.as_str()
                    };
                    if key_str.is_empty() {
                        Some(format!("{:.0} BPM", a.bpm.round()))
                    } else {
                        Some(format!("{:.0} · {key_str}", a.bpm.round()))
                    }
                } else {
                    None
                }
            })
        } else {
            None
        };

        let show_tagify = self.ui.settings.modules.tagify;
        let right_w = if show_tagify {
            self.spx(148.)
        } else {
            self.spx(116.)
        };
        let rating_badge = if show_tagify {
            self.ui
                .track_ratings
                .get(&track.id)
                .copied()
                .filter(|&r| r > 0)
                .map(|r| format!("★{r}"))
        } else {
            None
        };

        let row_tags: Vec<String> = if self.ui.settings.modules.tagify {
            self.ui
                .track_tags
                .get(&track.id)
                .map(|tags| tags.iter().take(2).cloned().collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let row_alb_id = track
            .albums
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());

        let mut row_artists = div()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_xs()
            .text_color(if is_blocked_ym {
                theme::with_alpha(red, 0.78)
            } else {
                theme::text_secondary()
            });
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
                        .id(SharedString::from(format!(
                            "tr_art_{}_{}_{}",
                            track.id, display_idx, ai
                        )))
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

        let mut sub_row = div()
            .max_w_full()
            .flex()
            .items_center()
            .gap_1p5()
            .overflow_hidden()
            .child(row_artists);
        if let Some(dj_lbl) = dj_pill {
            sub_row = sub_row.child(
                div()
                    .flex_shrink_0()
                    .text_size(self.spx(11.0))
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .child(format!("· {dj_lbl}")),
            );
        }
        for tag in row_tags {
            sub_row = sub_row.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(rgba(0xffffff0c))
                    .text_size(self.spx(10.0))
                    .line_height(self.spx(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .whitespace_nowrap()
                    .child(format!("#{tag}")),
            );
        }

        div()
            .id(SharedString::from(format!("tr_{}_{}", track.id, display_idx)))
            .w_full()
            .min_w_0()
            .h(self.spx(56.0))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .rounded(px(6.))
            .when(is_blocked_ym, |d| {
                d.bg(theme::with_alpha(red, 0.11))
                    .border_1()
                    .border_color(theme::with_alpha(red, 0.36))
            })
            .when(!is_blocked_ym && (is_cur || menu_open), |d| {
                d.bg(theme::bg_row_active())
            })
            .hover(move |s| {
                if is_blocked_ym {
                    s.bg(theme::with_alpha(red, 0.19))
                } else {
                    s.bg(theme::bg_row_hover())
                }
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_track_menu_from_source(
                        source,
                        orig_idx,
                        removable_playlist_kind,
                        ev.position,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if use_transformed_play {
                    this.play_transformed_source(source, display_idx, false, cx);
                } else {
                    this.play_source(source, orig_idx, false, cx);
                }
            }))
            .child(
                div()
                    .w(self.spx(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(if is_blocked_ym {
                        icon(Icon::Dislike, self.s(15.0), red).into_any_element()
                    } else if is_cur && self.ui.is_playing {
                        eq_bars(true, theme::accent_gold(), self.s(15.0))
                            .into_any_element()
                    } else {
                        div()
                            .text_sm()
                            .whitespace_nowrap()
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("{}", display_idx + 1))
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .when(is_blocked_ym, |d| d.opacity(0.65))
                    .child(self.cover_img(track.cover_url(100), 40.0, 5.0)),
            )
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
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "tr_tit_{}_{}",
                                        track.id, display_idx
                                    )))
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_blocked_ym {
                                        red
                                    } else if is_cur {
                                        theme::accent_gold()
                                    } else {
                                        theme::white()
                                    })
                                    .child(track.display_title()),
                            )
                            .when(is_blocked_ym, |d| d.child(self.blocked_track_badge())),
                    )
                    .child(sub_row),
            )
            .when(show_album, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!(
                            "tr_alb_{}_{}",
                            track.id, display_idx
                        )))
                        .w(px(album_w))
                        .flex_shrink_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .when_some(row_alb_id, |d, aid| {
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
            .child({
                let mut right_slot = div()
                    .w(right_w)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2();
                if show_tagify {
                    right_slot = right_slot.child(
                        div()
                            .w(self.spx(24.))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent_gold())
                            .whitespace_nowrap()
                            .when_some(rating_badge, |d, r_lbl| d.child(r_lbl)),
                    );
                }
                right_slot
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "tr_lk_{}_{}",
                                track.id, display_idx
                            )))
                            .flex_shrink_0()
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_like_from_source(source, orig_idx);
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
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .text_xs()
                            .whitespace_nowrap()
                            .text_color(theme::text_secondary())
                            .child(format_mmss(track.duration_secs())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "tr_mn_{}_{}",
                                track.id, display_idx
                            )))
                            .flex_shrink_0()
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_track_menu_from_source(
                                        source,
                                        orig_idx,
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
                    )
            })
    }

    pub(super) fn render_virtual_tracks_transformed(
        &self,
        tracks: &[(usize, &Track)],
        source: TrackSource,
        use_transformed_play: bool,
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

        if total == 0 && self.ui.settings.modules.tagify && self.track_tag_filter.is_some() {
            return list.child(
                div()
                    .py_8()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Нет треков с выбранным тегом."),
                    )
                    .child(self.action_chip(
                        "clear_tag_filter_empty",
                        "Сбросить тег",
                        cx.listener(|this, _, _, cx| {
                            this.track_tag_filter = None;
                            this.center_scroll.reset();
                            cx.notify();
                        }),
                    )),
            );
        }

        if total == 0 {
            let empty_msg = if source == TrackSource::LikedFiltered
                && !self.likes_filter.trim().is_empty()
            {
                "Ничего не найдено по фильтру"
            } else {
                "Треков пока нет"
            };
            return list.child(
                div()
                    .py_8()
                    .px_4()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child(empty_msg),
            );
        }

        if top_pad > 0.5 {
            list = list.child(div().h(px(top_pad)).flex_shrink_0());
        }
        for (display_idx, &(orig_idx, track)) in tracks.iter().enumerate().take(end).skip(start) {
            list = list.child(self.render_track_row_inner(
                TrackRowArgs {
                    track,
                    display_idx,
                    orig_idx,
                    source,
                    use_transformed_play,
                    removable_playlist_kind,
                },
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
            .whitespace_nowrap()
            .on_click(on_click)
            .child(label)
    }

}
