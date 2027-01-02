use super::liquid_glass_views::{lg_tabular_nums, LgViewTokens};
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::eq_bars;
use gpui::{
    div, prelude::*, px, rgba,
    Context, FontWeight, MouseButton, SharedString, Window,
};
use std::collections::BTreeSet;
use noctune_api::Track;

struct TrackRowArgs<'a> {
    track: &'a Track,
    display_idx: usize,
    orig_idx: usize,
    source: TrackSource,
    use_transformed_play: bool,
    removable_playlist_kind: Option<u64>,
}

impl NoctuneApp {
    pub(super) fn matches_track_filter(&self, t: &Track, raw_q: &str, match_tags: bool) -> bool {
        let q = raw_q.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if t.display_title().to_lowercase().contains(&q)
            || t.artist_names().to_lowercase().contains(&q)
            || t.album_title().to_lowercase().contains(&q)
        {
            return true;
        }
        if match_tags {
            let tag_q = q.strip_prefix('#').unwrap_or(&q);
            if !tag_q.is_empty()
                && self
                    .ui
                    .track_tags
                    .get(&t.id)
                    .is_some_and(|tags| tags.iter().any(|tg| tg.to_lowercase().contains(tag_q)))
            {
                return true;
            }
        }
        false
    }

    fn filtered_tracks_for_source(&self, source: TrackSource) -> Vec<Track> {
        match source {
            TrackSource::LikedFiltered => self
                .ui
                .liked_tracks
                .iter()
                .filter(|t| self.matches_track_filter(t, &self.likes_filter, true))
                .cloned()
                .collect(),
            TrackSource::Playlist => self
                .playlist_detail
                .as_ref()
                .map(|p| {
                    p.tracks
                        .iter()
                        .filter_map(|e| e.track.as_ref())
                        .filter(|t| self.matches_track_filter(t, &self.playlist_filter, true))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
            TrackSource::Offline => self
                .ui
                .offline_tracks
                .iter()
                .map(|(t, _)| t)
                // Offline view has no Tagify toolbar or #tag filter placeholder (see library.rs).
                .filter(|t| self.matches_track_filter(t, &self.offline_filter, false))
                .cloned()
                .collect(),
            _ => self.tracks_for_source(source),
        }
    }

    fn track_at_or_by_id<'a>(
        iter: impl Iterator<Item = &'a Track>,
        idx: usize,
        track_id: &str,
    ) -> Option<Track> {
        let mut fallback = None;
        for (i, t) in iter.enumerate() {
            if t.id == track_id {
                if i == idx {
                    return Some(t.clone());
                }
                if fallback.is_none() {
                    fallback = Some(t);
                }
            }
            if i >= idx && fallback.is_some() {
                return fallback.cloned();
            }
        }
        fallback.cloned()
    }

    fn track_from_source_or_id(
        &self,
        source: TrackSource,
        idx: usize,
        track_id: &str,
    ) -> Option<Track> {
        match source {
            TrackSource::LikedFiltered => Self::track_at_or_by_id(
                self.ui
                    .liked_tracks
                    .iter()
                    .filter(|t| self.matches_track_filter(t, &self.likes_filter, true)),
                idx,
                track_id,
            ),
            TrackSource::Playlist => {
                let p = self.playlist_detail.as_ref()?;
                Self::track_at_or_by_id(
                    p.tracks
                        .iter()
                        .filter_map(|e| e.track.as_ref())
                        .filter(|t| self.matches_track_filter(t, &self.playlist_filter, true)),
                    idx,
                    track_id,
                )
            }
            TrackSource::Offline => Self::track_at_or_by_id(
                self.ui
                    .offline_tracks
                    .iter()
                    .map(|(t, _)| t)
                    .filter(|t| self.matches_track_filter(t, &self.offline_filter, false)),
                idx,
                track_id,
            ),
            _ => {
                if let Some(t) = self.track_at_source(source, idx)
                    && t.id == track_id
                {
                    return Some(t);
                }
                self.filtered_tracks_for_source(source)
                    .into_iter()
                    .find(|t| t.id == track_id)
            }
        }
    }

    pub(super) fn has_active_track_view_transform(&self) -> bool {
        let sort_active = self.track_sort != TrackSortMode::Default
            && (self.track_sort != TrackSortMode::Rating || self.ui.settings.modules.tagify);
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

        let effective_sort = if self.track_sort == TrackSortMode::Rating
            && !self.ui.settings.modules.tagify
        {
            TrackSortMode::Default
        } else {
            self.track_sort
        };

        match effective_sort {
            TrackSortMode::Default => {}
            TrackSortMode::Title => {
                items.sort_by_cached_key(|(index, track)| {
                    (track.display_title().to_lowercase(), *index)
                });
                if !self.track_sort_asc {
                    items.reverse();
                }
            }
            TrackSortMode::Artist => {
                items.sort_by_cached_key(|(index, track)| {
                    (
                        track.artist_names().to_lowercase(),
                        track.display_title().to_lowercase(),
                        *index,
                    )
                });
                if !self.track_sort_asc {
                    items.reverse();
                }
            }
            TrackSortMode::Duration => {
                items.sort_by(|(ia, a), (ib, b)| {
                    a.duration_ms.cmp(&b.duration_ms).then_with(|| ia.cmp(ib))
                });
                if !self.track_sort_asc {
                    items.reverse();
                }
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
                        (Some(x), Some(y)) => {
                            let ord = x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal);
                            let ord = if self.track_sort_asc {
                                ord
                            } else {
                                ord.reverse()
                            };
                            ord.then_with(|| ia.cmp(ib))
                        }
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
                    match (ra > 0, rb > 0) {
                        (true, true) => {
                            let ord = if self.track_sort_asc {
                                ra.cmp(&rb)
                            } else {
                                rb.cmp(&ra)
                            };
                            ord.then_with(|| ia.cmp(ib))
                        }
                        (true, false) => std::cmp::Ordering::Less,
                        (false, true) => std::cmp::Ordering::Greater,
                        (false, false) => ia.cmp(ib),
                    }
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
        let base = self.filtered_tracks_for_source(source);
        let tracks: Vec<Track> = if self.has_active_track_view_transform()
            && matches!(source, TrackSource::LikedFiltered | TrackSource::Playlist)
        {
            self.apply_track_sort_and_tag_filter(&base)
                .into_iter()
                .map(|(_, t)| t)
                .collect()
        } else {
            base
        };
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
        let modes: &[TrackSortMode] = if self.ui.settings.modules.tagify {
            &[
                TrackSortMode::Default,
                TrackSortMode::Title,
                TrackSortMode::Artist,
                TrackSortMode::Duration,
                TrackSortMode::Bpm,
                TrackSortMode::Rating,
            ]
        } else {
            &[
                TrackSortMode::Default,
                TrackSortMode::Title,
                TrackSortMode::Artist,
                TrackSortMode::Duration,
                TrackSortMode::Bpm,
            ]
        };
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
                for (si, &mode) in modes.iter().enumerate() {
                    let active = self.track_sort == mode;
                    let label: SharedString = if active && mode != TrackSortMode::Default {
                        let arrow = if self.track_sort_asc { "↑" } else { "↓" };
                        format!("{} {arrow}", mode.label()).into()
                    } else {
                        mode.label().into()
                    };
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
                                if this.track_sort == mode {
                                    if mode != TrackSortMode::Default {
                                        this.track_sort_asc = !this.track_sort_asc;
                                        this.center_scroll.reset();
                                        cx.notify();
                                    }
                                } else {
                                    this.track_sort = mode;
                                    this.track_sort_asc = mode != TrackSortMode::Rating;
                                    this.center_scroll.reset();
                                    cx.notify();
                                }
                            }))
                            .child(label),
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

            let total_unique_tags = unique_tags.len();
            let mut visible_tags: Vec<String> = unique_tags.into_iter().take(12).collect();
            if let Some(ref active_tag) = self.track_tag_filter
                && !visible_tags.iter().any(|t| t == active_tag)
            {
                if visible_tags.len() >= 12 {
                    visible_tags.pop();
                }
                visible_tags.push(active_tag.clone());
            }
            let hidden_tag_count = total_unique_tags.saturating_sub(visible_tags.len());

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
            if hidden_tag_count > 0 {
                tag_strip = tag_strip.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .bg(rgba(0xffffff08))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .whitespace_nowrap()
                        .child(format!("+{hidden_tag_count}")),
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

    fn hidden_trashbin_badge(&self) -> gpui::Div {
        div()
            .flex_shrink_0()
            .px_1p5()
            .py(px(1.))
            .rounded(px(4.))
            .bg(rgba(0xffffff10))
            .border_1()
            .border_color(theme::hairline())
            .text_size(self.spx(10.0))
            .line_height(self.spx(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_muted())
            .whitespace_nowrap()
            .child("Скрыт")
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
        let active_id = self.ui.current_track.as_ref().map(|t| t.id.as_str());
        let is_cur = active_id == Some(track.id.as_str());
        let source_pill = self.track_origin_badge(track, active_id);
        let is_blocked_ym = self.is_track_blocked_by_ym(track);
        let is_hidden_trashbin = self.ui.settings.modules.trashbin
            && noctune_core::PlayerCore::is_track_blocked_in_state(&self.ui, track);
        let is_disliked = !is_blocked_ym && self.ui.disliked_ids.contains(&track.id);
        let red = theme::danger_red();
        let liked = self.ui.liked_ids.contains(&track.id);
        let menu_open = self
            .context_menu
            .as_ref()
            .map(|m| m.track.id == track.id && m.index == orig_idx)
            .unwrap_or(false);
        let track_id_rmb = track.id.clone();
        let track_id_like = track.id.clone();
        let track_id_menu = track.id.clone();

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

        let (row_tags, extra_tag_count): (Vec<String>, usize) = if self.ui.settings.modules.tagify {
            self.ui
                .track_tags
                .get(&track.id)
                .map(|tags| {
                    let shown: Vec<String> = tags.iter().take(2).cloned().collect();
                    let extra = tags.len().saturating_sub(2);
                    (shown, extra)
                })
                .unwrap_or_default()
        } else {
            (Vec::new(), 0)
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
            } else if is_hidden_trashbin {
                theme::text_muted()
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
        if extra_tag_count > 0 {
            sub_row = sub_row.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(rgba(0xffffff08))
                    .text_size(self.spx(10.0))
                    .line_height(self.spx(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .child(format!("+{extra_tag_count}")),
            );
        }

        let is_lg = self.is_liquid_glass();
        let row_r = if is_lg {
            LgViewTokens::TRACK_ROW_RADIUS
        } else {
            6.0
        };
        let row_cover_r = if is_lg {
            LgViewTokens::TRACK_ROW_COVER_RADIUS
        } else {
            5.0
        };

        div()
            .id(SharedString::from(format!("tr_{}_{}", track.id, display_idx)))
            .w_full()
            .min_w_0()
            .h(self.spx(56.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .rounded(px(row_r))
            .when(
                is_hidden_trashbin && !is_blocked_ym && !is_cur && !menu_open,
                |d| d.bg(theme::with_alpha(theme::bg_recessed(), 0.65)),
            )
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
                    if let Some(tr) = this.track_from_source_or_id(source, orig_idx, &track_id_rmb) {
                        this.open_track_context_menu(
                            tr,
                            orig_idx,
                            removable_playlist_kind,
                            ev.position,
                            cx,
                        );
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if use_transformed_play {
                    this.play_transformed_source(source, display_idx, false, cx);
                } else if matches!(
                    source,
                    TrackSource::LikedFiltered | TrackSource::Playlist | TrackSource::Offline
                ) {
                    // Use the filtered (pre-transform) list so `orig_idx` stays in the same index space.
                    let tracks = this.filtered_tracks_for_source(source);
                    if !tracks.is_empty() {
                        let clamped = orig_idx.min(tracks.len().saturating_sub(1));
                        this.play_list(tracks, clamped, cx);
                    }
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
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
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
                    .when(is_blocked_ym || is_hidden_trashbin, |d| {
                        d.opacity(if is_blocked_ym { 0.65 } else { 0.50 })
                    })
                    .child(self.cover_img(track.cover_url(100), 40.0, row_cover_r)),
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
                                    } else if is_hidden_trashbin {
                                        theme::text_muted()
                                    } else if is_cur {
                                        theme::accent_gold()
                                    } else {
                                        theme::white()
                                    })
                                    .child(track.display_title()),
                            )
                            .when(is_blocked_ym, |d| d.child(self.blocked_track_badge()))
                            .when_some(source_pill, |d, (label, is_yt)| {
                                d.child(self.render_source_pill(label, is_yt, label == "FLAC"))
                            })
                            .when(is_hidden_trashbin, |d| d.child(self.hidden_trashbin_badge()))
                            .when(is_disliked && !is_hidden_trashbin, |d| {
                                d.child(icon(Icon::Dislike, self.s(13.0), theme::text_muted()))
                            }),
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
                        .text_color(if is_hidden_trashbin {
                            theme::text_muted()
                        } else {
                            theme::text_secondary()
                        })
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
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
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
                                if let Some(tr) =
                                    this.track_from_source_or_id(source, orig_idx, &track_id_like)
                                {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.toggle_like_track(tr).await });
                                }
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
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .text_color(if is_hidden_trashbin {
                                theme::text_muted()
                            } else {
                                theme::text_secondary()
                            })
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
                                    if let Some(tr) = this.track_from_source_or_id(
                                        source,
                                        orig_idx,
                                        &track_id_menu,
                                    ) {
                                        this.open_track_context_menu(
                                            tr,
                                            orig_idx,
                                            removable_playlist_kind,
                                            ev.position,
                                            cx,
                                        );
                                    }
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
        let measured = f32::from(self.center_scroll.bounds().size.height);
        let vp_h = if measured > 0.0 { measured } else { self.viewport_h.max(900.0) };
        let list_scroll = (scroll_y - self.s(header_offset_px)).max(0.0);
        let overscan = 4usize;

        let start = ((list_scroll / row_h).floor() as usize)
            .saturating_sub(overscan)
            .min(total);
        let visible_count = ((vp_h / row_h).ceil() as usize) + overscan * 2 + 1;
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
            let empty_msg = if (source == TrackSource::LikedFiltered
                && !self.likes_filter.trim().is_empty())
                || (source == TrackSource::Playlist && !self.playlist_filter.trim().is_empty())
                || (source == TrackSource::Offline && !self.offline_filter.trim().is_empty())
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
        label: impl Into<SharedString>,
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
            .child(label.into())
    }

}
