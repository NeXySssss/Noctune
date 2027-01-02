use super::liquid_glass_views::{lg_secondary_ink, lg_tabular_nums, LgViewTokens};
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    canvas, div, prelude::*, px,
    Context, FontWeight, MouseButton, SharedString,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use noctune_api::{Album, Artist, Track};

thread_local! {
    /// Last measured rendered height (scaled px) of the playlist detail header stack
    /// (`header` + wrapped `actions` + `filter_row` + sort/tag toolbar), keyed by `(owner_uid, kind)`.
    static PLAYLIST_HEADER_HEIGHT: RefCell<Option<((u64, u64), f32)>> =
        const { RefCell::new(None) };
}

fn bulk_offline_inflight() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

struct BulkOfflineInflightGuard(HashSet<String>);

impl BulkOfflineInflightGuard {
    fn new(ids: HashSet<String>) -> Self {
        Self(ids)
    }

    fn release(&mut self, id: &str) {
        if self.0.remove(id) {
            let mut set = bulk_offline_inflight()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            set.remove(id);
        }
    }
}

impl Drop for BulkOfflineInflightGuard {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            let mut set = bulk_offline_inflight()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for id in self.0.drain() {
                set.remove(&id);
            }
        }
    }
}

fn partition_bulk_offline_tracks(
    tracks: Vec<Track>,
    offline_ids: &HashSet<String>,
    inflight: &mut HashSet<String>,
) -> (Vec<Track>, usize) {
    let mut queued = Vec::new();
    let mut seen_local = HashSet::new();
    let mut already_inflight = 0usize;
    for track in tracks {
        if offline_ids.contains(&track.id) || !seen_local.insert(track.id.clone()) {
            continue;
        }
        if inflight.insert(track.id.clone()) {
            queued.push(track);
        } else {
            already_inflight += 1;
        }
    }
    (queued, already_inflight)
}

fn playlist_source_pill(
    owner_uid: u64,
    has_ym_tracks: bool,
    has_yt_tracks: bool,
    has_yt_desc: bool,
    is_yt_only: bool,
) -> Option<(&'static str, bool)> {
    if has_ym_tracks && has_yt_tracks {
        Some(("Гибрид · YM + YT", false))
    } else if (has_yt_tracks || has_yt_desc) && !has_ym_tracks {
        if is_yt_only {
            None
        } else {
            Some(("YouTube Music", true))
        }
    } else if owner_uid == 0 {
        Some(("Локальный", false))
    } else {
        None
    }
}

fn resolve_playlist_header_offset(
    measured_scaled_px: Option<f32>,
    ui_scale: f32,
    fallback_unscaled: f32,
) -> f32 {
    match measured_scaled_px {
        Some(h) if h.is_finite() && h > 0.0 && ui_scale.is_finite() && ui_scale > 0.01 => {
            (h / ui_scale).max(0.0)
        }
        _ => fallback_unscaled,
    }
}

impl NoctuneApp {
    // ─────────────────────────── Detail Views (Artist / Album / Playlist) ───────────────────────────

    fn render_detail_error(
        &self,
        id: &'static str,
        title: &'static str,
        err: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let is_lg = self.is_liquid_glass();
        div()
            .px_6()
            .py_4()
            .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
            .child(
                div()
                    .p_4()
                    .rounded(px(self.lg_card_radius(12.)))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::with_alpha(theme::danger_red(), 0.35))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(err.to_string()),
                        ),
                )
                .child(
                    div()
                        .id(id)
                        .px_4()
                        .h(self.spx(34.))
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.78))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_on_accent())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reload_current_page(cx);
                        }))
                        .child("Повторить"),
                ),
        )
    }

    pub(super) fn uses_artist_popular_album_list(&self) -> bool {
        self.artist_album_sort == ArtistAlbumSort::Popular
            && self.artist_popular_loaded
            && !self.artist_popular_albums.is_empty()
    }

    fn load_more_artist_albums_synced(&mut self, cx: &mut Context<Self>) {
        // Keep pagination aligned with `render_artist_detail` when the popular list loaded empty
        // and the UI fell back to `info.albums` / `info.albums_pager`.
        let popular_fallback_to_year = self.artist_album_sort == ArtistAlbumSort::Popular
            && self.artist_popular_loaded
            && self.artist_popular_albums.is_empty();
        if !popular_fallback_to_year {
            self.load_more_artist_albums(cx);
            return;
        }
        let Some(ref info) = self.artist_detail else {
            return;
        };
        if self.artist_albums_loading || self.artist_popular_loading {
            return;
        }
        let Some(pager) = info.albums_pager.as_ref() else {
            return;
        };
        if !pager.has_more() {
            return;
        }
        let artist_id = info.artist.id.clone();
        let next_page = pager.page.saturating_add(1);
        self.artist_albums_loading = true;
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.load_artist_albums_page(artist_id, next_page, "year".to_string())
                .await;
        });
        cx.notify();
    }

    fn queue_bulk_offline_download(&mut self, tracks: Vec<Track>) {
        if tracks.is_empty() {
            self.show_toast("Нет треков для скачивания");
            return;
        }
        let offline = self.core.state.read().offline_ids.clone();
        let (to_download, already_inflight) = {
            let mut inflight = bulk_offline_inflight()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            partition_bulk_offline_tracks(tracks, &offline, &mut inflight)
        };
        if to_download.is_empty() {
            if already_inflight > 0 {
                self.show_toast("Выбранные треки уже скачиваются офлайн");
            } else {
                self.show_toast("Все треки уже скачаны офлайн");
            }
            return;
        }
        let total = to_download.len();
        self.show_toast(format!(
            "Скачиваю {} {} офлайн...",
            total,
            theme::plural_ru(total as i64, "трек", "трека", "треков")
        ));
        let guard =
            BulkOfflineInflightGuard::new(to_download.iter().map(|t| t.id.clone()).collect());
        let c = self.core.clone();
        self.rt.spawn(async move {
            let mut guard = guard;
            let mut downloaded = 0usize;
            let mut failed = 0usize;
            for t in to_download {
                let tid = t.id.clone();
                if !c.state.read().offline_ids.contains(&tid) {
                    c.download_offline_track(t).await;
                    if c.state.read().offline_ids.contains(&tid) {
                        downloaded += 1;
                    } else {
                        failed += 1;
                    }
                }
                guard.release(&tid);
            }
            if total > 1 && (failed > 0 || downloaded > 0) {
                let msg = if failed > 0 {
                    format!("Офлайн: скачано {downloaded} из {total} (ошибок: {failed})")
                } else {
                    format!(
                        "Офлайн: скачано {downloaded} {}",
                        theme::plural_ru(downloaded as i64, "трек", "трека", "треков")
                    )
                };
                c.emit(noctune_core::CoreNotification::Toast(msg));
            }
        });
    }

    pub(super) fn render_artist_card(
        &self,
        id: SharedString,
        artist: &Artist,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let aid = artist.id.clone();
        let rmb_id = artist.id.clone();
        let rmb_name = artist.name.clone();
        let rmb_cov = artist.cover_url(300);
        let is_yt = aid.starts_with(noctune_api::YT_ID_PREFIX);
        let card_r = self.lg_card_radius(8.0);
        let (art_pad, art_cov) = self.card_pad_and_cover(148.0);
        div()
            .id(id)
            .w(self.spx(148.))
            .flex_shrink_0()
            .overflow_hidden()
            .p(self.spx(art_pad))
            .rounded(px(card_r))
            .bg(theme::bg_card())
            .hover(|s| s.bg(theme::bg_card_hover()))
            .cursor_pointer()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_artist_context_menu(
                        rmb_id.clone(),
                        rmb_name.clone(),
                        rmb_cov.clone(),
                        ev.position,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.navigate(Page::Artist(aid.clone()), cx);
            }))
            .child(self.cover_img(artist.cover_url(200), art_cov, art_cov * 0.5))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(artist.name.clone()),
                    )
                    .when(is_yt && !self.is_youtube_only(), |d| {
                        d.child(self.render_source_pill("YT", true, false))
                    }),
            )
    }

    pub(super) fn render_artist_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_lg = self.is_liquid_glass();
        if self.detail_loading {
            return div()
                .px_6()
                .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                .text_sm()
                .text_color(if is_lg {
                    lg_secondary_ink()
                } else {
                    theme::text_secondary()
                })
                .child("Загружаю артиста...");
        }
        if let Some(ref err) = self.detail_error {
            return self.render_detail_error("art_retry", "Не удалось загрузить артиста", err, cx);
        }
        let Some(ref info) = self.artist_detail else {
            return div()
                .px_6()
                .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                .text_sm()
                .text_color(theme::text_muted())
                .child("Артист не найден");
        };

        let art_id = info.artist.id.clone();
        let is_yt_artist = art_id.starts_with("yt:");
        let has_yt_content = info.albums.iter().any(|a| a.id.starts_with("yt:"))
            || info.popular_tracks.iter().any(|t| t.is_youtube());
        let art_name = info.artist.name.clone();
        let art_liked = self.ui.liked_artists.iter().any(|a| a.id == info.artist.id);
        let artist_for_like = info.artist.clone();

        let header_inner = div()
            .flex()
            .items_end()
            .gap_6()
            .px_6()
            .when(!is_lg, |d| d.pt_4())
            .pb_6()
            .child(
                div()
                    .flex_shrink_0()
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(info.artist.cover_url(300), 176.0, 88.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(theme::white()).child("Исполнитель"))
                            .when(is_yt_artist && !self.is_youtube_only(), |d| {
                                d.child(self.render_source_pill("YouTube Music", true, false))
                            })
                            .when(!is_yt_artist && has_yt_content, |d| {
                                d.child(self.render_source_pill("YM + YT Music", false, false))
                            }),
                    )
                    .child(
                        div()
                            .text_size(self.spx(46.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(info.artist.name.clone()),
                    ),
            );
        let header = self.lg_hero_band(self.cur_header_tint, header_inner);

        let today = chrono::Local::now().date_naive();

        // Spotlight card for the latest release: pick the strictly newest release across
        // `last_releases` and `albums` by `release_sort_key()` (breaking ties in favor of `albums[0]`).
        let latest_release = pick_latest_release(&info.last_releases, &info.albums);
        let has_tracks = !info.popular_tracks.is_empty();
        let fallback_album_id = (!has_tracks)
            .then(|| latest_release.map(|a| a.id.clone()))
            .flatten();
        let can_play_artist = has_tracks || fallback_album_id.is_some();

        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("art_play")
                    .size(self.spx(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .when(can_play_artist, |d| {
                        let fallback_album_id = fallback_album_id.clone();
                        d.hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if has_tracks {
                                    this.play_source(TrackSource::ArtistPopular, 0, false, cx);
                                } else if let Some(album_id) = fallback_album_id.clone() {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move {
                                        c.play_album_by_id(album_id).await;
                                    });
                                    cx.notify();
                                }
                            }))
                    })
                    .when(!can_play_artist, |d| d.opacity(0.4))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Play, self.s(22.0), theme::text_on_accent())),
            )
            .child(
                div()
                    .id("art_like_btn")
                    .px_4()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(if art_liked {
                        theme::with_alpha(theme::heart_red(), 0.16)
                    } else {
                        theme::bg_chip()
                    })
                    .border_1()
                    .border_color(if art_liked {
                        theme::with_alpha(theme::heart_red(), 0.40)
                    } else {
                        theme::hairline()
                    })
                    .hover(move |s| {
                        s.bg(if art_liked {
                            theme::with_alpha(theme::heart_red(), 0.24)
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::white())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let c = this.core.clone();
                        let art = artist_for_like.clone();
                        this.rt.spawn(async move {
                            c.toggle_like_artist(art).await;
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        if art_liked {
                            Icon::HeartFilled
                        } else {
                            Icon::HeartOutline
                        },
                        self.s(15.0),
                        if art_liked {
                            theme::heart_red()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(if art_liked {
                        "В избранном"
                    } else {
                        "В избранное"
                    }),
            )
            .child(
                div()
                    .id("art_wave")
                    .px_4()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let cov = this
                            .artist_detail
                            .as_ref()
                            .and_then(|d| d.artist.cover_url(300));
                        this.start_wave_full(
                            vec![format!("artist:{art_id}")],
                            format!("Похоже на {art_name}"),
                            Some(format!("По артисту • {art_name}")),
                            cov,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(15.0), theme::white()))
                    .child("Волна по артисту"),
            )
            .child(
                div()
                    .id("art_refresh_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload_current_page(cx);
                    }))
                    .child(icon(Icon::Refresh, self.s(13.0), theme::text_secondary()))
                    .child(if self.artist_refreshing {
                        "Обновляю..."
                    } else {
                        "Обновить"
                    }),
            );

        let latest_card = latest_release.map(|alb| {
            let aid = alb.id.clone();
            let is_yt_latest = aid.starts_with("yt:");
            let aid_play = alb.id.clone();
            let rmb_key = album_key(&alb.id);
            let display_title = self.item_display_name(&rmb_key, &alb.display_title());
            let rmb_orig = alb.title.clone();
            let rmb_cov = alb.cover_url(300);
            let wave_seed = format!("album:{}", alb.id);
            let is_fresh = alb.is_fresh_release(today, 30);
            let mut meta_parts = vec![alb.kind_label().to_string()];
            if let Some(date) = alb.release_date_short() {
                meta_parts.push(date);
            }
            if let Some(cnt) = alb.track_count
                && cnt > 0
            {
                meta_parts.push(format!(
                    "{cnt} {}",
                    theme::plural_ru(i64::from(cnt), "трек", "трека", "треков")
                ));
            }
            let meta_line = meta_parts.join(" • ");

            let spot_r = self.lg_hero_card_radius(12.0);
            let spot_cov_r = self.lg_hero_card_cover_radius(8.0);
            div()
                .px_6()
                .child(
                    div()
                        .id("art_latest_release")
                        .when(is_lg, |d| d.p(px(LgViewTokens::HERO_CARD_COVER_PAD)))
                        .when(!is_lg, |d| d.p_3())
                        .rounded(px(spot_r))
                        .bg(theme::bg_card())
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .border_1()
                        .border_color(if is_fresh {
                            theme::with_alpha(theme::accent_gold(), 0.42)
                        } else {
                            theme::hairline()
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_4()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_lib_context_menu(
                                    LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cov.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    },
                                    cx,
                                );
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate(Page::Album(aid.clone()), cx);
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .shadow(soft_card_shadow())
                                .child(self.cover_img(alb.cover_url(300), 84.0, spot_cov_r)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text_secondary())
                                                .child("Последний релиз"),
                                        )
                                        .when(is_fresh, |d| {
                                            d.child(
                                                div()
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded_full()
                                                    .bg(theme::with_alpha(theme::accent_gold(), 0.22))
                                                    .text_size(self.spx(10.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::accent_gold())
                                                    .child("НОВИНКА"),
                                            )
                                        })
                                        .when(is_yt_latest && !self.is_youtube_only(), |d| {
                                            d.child(self.render_source_pill("YT", true, false))
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(display_title),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(meta_line),
                                ),
                        )
                        .child(
                            div()
                                .id("art_latest_play")
                                .flex_shrink_0()
                                .size(self.spx(42.))
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .active(|s| s.opacity(0.8))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let c = this.core.clone();
                                    let album_id = aid_play.clone();
                                    this.rt.spawn(async move {
                                        c.play_album_by_id(album_id).await;
                                    });
                                    cx.notify();
                                }))
                                .child(icon(Icon::Play, self.s(18.0), theme::text_on_accent())),
                        ),
                )
        });

        let mut pop_list = div()
            .flex()
            .flex_col()
            .px_4()
            .child(self.render_table_header());
        for (i, tr) in info.popular_tracks.iter().take(15).enumerate() {
            pop_list = pop_list.child(self.render_track_row(tr, i, TrackSource::ArtistPopular, None, cx));
        }

        let use_rating_list = self.uses_artist_popular_album_list();
        let active_albums_slice: &[Album] = if use_rating_list {
            &self.artist_popular_albums
        } else {
            &info.albums
        };
        let active_pager = if use_rating_list {
            self.artist_popular_pager.as_ref()
        } else {
            info.albums_pager.as_ref()
        };
        let active_loading = if self.artist_album_sort == ArtistAlbumSort::Popular
            && (use_rating_list || self.artist_popular_loading)
        {
            self.artist_popular_loading
        } else {
            self.artist_albums_loading
        };

        let all_count = active_albums_slice.len();
        let albums_count = active_albums_slice
            .iter()
            .filter(|a| a.is_full_album())
            .count();
        let singles_count = active_albums_slice
            .iter()
            .filter(|a| a.is_single())
            .count();

        let mut visible_albums: Vec<&Album> = active_albums_slice
            .iter()
            .filter(|a| self.artist_album_filter.matches(a))
            .collect();
        if self.artist_album_sort == ArtistAlbumSort::Popular && !use_rating_list {
            sort_albums_popular_local(&mut visible_albums, &info.popular_album_ids);
        }

        let mut albs = div().flex().flex_wrap().gap_4().px_6();
        for (i, alb) in visible_albums.iter().enumerate() {
            albs = albs.child(self.render_artist_album_card("art_alb", i, alb, today, cx));
        }

        let mut also_grid = div().flex().flex_wrap().gap_4().px_6();
        for (i, alb) in info.also_albums.iter().enumerate() {
            also_grid = also_grid.child(self.render_artist_album_card("art_also", i, alb, today, cx));
        }

        let has_albums = !info.albums.is_empty() || !self.artist_popular_albums.is_empty();
        let has_also = !info.also_albums.is_empty();

        let total_albums = active_pager
            .map(|p| p.total as usize)
            .filter(|&t| t > all_count)
            .unwrap_or(all_count);
        let has_more_albums = active_pager.is_some_and(|p| p.has_more());

        let mut page = div()
            .flex()
            .flex_col()
            .gap_4()
            .pb_8()
            .child(header)
            .child(actions);

        if let Some(card) = latest_card {
            page = page.child(card);
        }

        if has_tracks {
            page = page
                .child(
                    div()
                        .px_6()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Популярные треки"),
                )
                .child(pop_list);
        }
        if has_albums {
            let mut filter_bar = div().flex().flex_wrap().items_center().gap_2();
            for (filter, cnt) in [
                (ReleaseFilter::All, all_count),
                (ReleaseFilter::Albums, albums_count),
                (ReleaseFilter::Singles, singles_count),
            ] {
                let active = self.artist_album_filter == filter;
                filter_bar = filter_bar.child(
                    div()
                        .id(SharedString::from(format!("art_flt_{}", filter.label())))
                        .px_3()
                        .h(self.spx(28.))
                        .rounded_full()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .bg(if active {
                            theme::white()
                        } else {
                            theme::bg_chip()
                        })
                        .text_color(if active {
                            theme::text_dark()
                        } else {
                            theme::text_secondary()
                        })
                        .hover(move |s| {
                            if active {
                                s.bg(theme::white())
                            } else {
                                s.bg(theme::bg_chip_hover()).text_color(theme::white())
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.artist_album_filter = filter;
                            cx.notify();
                        }))
                        .child(format!("{} ({cnt})", filter.label())),
                );
            }

            let mut sort_bar = div().flex().items_center().gap_1p5();
            for sort in [ArtistAlbumSort::Newest, ArtistAlbumSort::Popular] {
                let active = self.artist_album_sort == sort;
                sort_bar = sort_bar.child(
                    div()
                        .id(SharedString::from(format!("art_sort_{}", sort.label())))
                        .px_3()
                        .h(self.spx(28.))
                        .rounded_full()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .bg(if active {
                            theme::with_alpha(theme::accent_gold(), 0.22)
                        } else {
                            theme::bg_chip()
                        })
                        .border_1()
                        .border_color(if active {
                            theme::with_alpha(theme::accent_gold(), 0.55)
                        } else {
                            theme::hairline()
                        })
                        .text_color(if active {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        })
                        .hover(move |s| {
                            if active {
                                s.bg(theme::with_alpha(theme::accent_gold(), 0.28))
                            } else {
                                s.bg(theme::bg_chip_hover()).text_color(theme::white())
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_artist_album_sort(sort, cx);
                        }))
                        .child(if sort == ArtistAlbumSort::Popular
                            && self.artist_popular_loading
                            && !self.artist_popular_loaded
                        {
                            "Популярные..."
                        } else {
                            sort.label()
                        }),
                );
            }

            page = page.child(
                div()
                    .px_6()
                    .pt_4()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Релизы"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(format!("{total_albums}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .child(filter_bar)
                            .child(sort_bar),
                    ),
            );
            if visible_albums.is_empty() {
                page = page.child(
                    div()
                        .px_6()
                        .py_2()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("В этой категории нет релизов."),
                );
            } else {
                page = page.child(albs);
            }
            if has_more_albums {
                page = page.child(
                    div().px_6().pt_1().flex().child(
                        div()
                            .id("art_albums_more")
                            .px_4()
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .when(!active_loading, |d| {
                                d.hover(|s| s.bg(theme::bg_chip_hover()))
                                    .active(|s| s.opacity(0.78))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_more_artist_albums_synced(cx);
                                    }))
                            })
                            .when(active_loading, |d| d.opacity(0.65))
                            .flex()
                            .items_center()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active_loading {
                                theme::text_muted()
                            } else {
                                theme::white()
                            })
                            .child(if active_loading {
                                "Загружаю ещё...".to_string()
                            } else {
                                format!("Показать ещё ({all_count} из {total_albums})")
                            }),
                    ),
                );
            }
        }
        if has_also {
            page = page
                .child(
                    div()
                        .px_6()
                        .pt_4()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Участвует в альбомах"),
                )
                .child(also_grid);
        }
        let has_similar = !info.similar_artists.is_empty();
        if has_similar {
            let mut sim_grid = div().px_6().flex().flex_wrap().gap_4();
            for (si, sim) in info.similar_artists.iter().take(12).enumerate() {
                sim_grid = sim_grid.child(self.render_artist_card(
                    SharedString::from(format!("art_sim_{si}")),
                    sim,
                    cx,
                ));
            }
            page = page
                .child(
                    div()
                        .px_6()
                        .pt_4()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Похожие исполнители"),
                )
                .child(sim_grid);
        }
        if !has_tracks && !has_albums && !has_also && !has_similar {
            page = page.child(
                div()
                    .px_6()
                    .py_4()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("У этого исполнителя пока нет доступных треков и альбомов."),
            );
        }
        page
    }

    fn render_artist_album_card(
        &self,
        prefix: &'static str,
        i: usize,
        alb: &Album,
        today: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let aid = alb.id.clone();
        let is_yt = aid.starts_with("yt:");
        let aid_play = alb.id.clone();
        let grp = SharedString::from(format!("{prefix}_grp_{i}"));
        let rmb_key = album_key(&alb.id);
        let display_title = self.item_display_name(&rmb_key, &alb.display_title());
        let rmb_orig = alb.title.clone();
        let rmb_cov = alb.cover_url(300);
        let wave_seed = format!("album:{}", alb.id);
        let is_fresh = alb.is_fresh_release(today, 30);
        let meta = match alb.release_date_short() {
            Some(d) => format!("{d} • {}", alb.kind_label()),
            None => alb.kind_label().to_string(),
        };

        let card_r = self.lg_card_radius(8.0);
        let card_cov_r = self.lg_card_cover_radius(6.0);
        let (card_pad, card_cov) = self.card_pad_and_cover(164.0);

        div()
            .id(SharedString::from(format!("{prefix}_{i}")))
            .group(grp.clone())
            .w(self.spx(164.))
            .flex_shrink_0()
            .overflow_hidden()
            .p(self.spx(card_pad))
            .rounded(px(card_r))
            .bg(theme::bg_card())
            .hover(|s| s.bg(theme::bg_card_hover()))
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap_2()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_lib_context_menu(
                        LibraryContextMenu {
                            key: rmb_key.clone(),
                            original_title: rmb_orig.clone(),
                            cover_url: rmb_cov.clone(),
                            is_album: true,
                            wave_seed: wave_seed.clone(),
                            x: f32::from(ev.position.x),
                            y: f32::from(ev.position.y),
                        },
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.navigate(Page::Album(aid.clone()), cx);
            }))
            .child(
                div()
                    .relative()
                    .size(self.spx(card_cov))
                    .child(self.cover_img(alb.cover_url(200), card_cov, card_cov_r))
                    .when(is_fresh, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_1p5()
                                .top_1p5()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .text_size(self.spx(9.5))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(theme::text_on_accent())
                                .child("NEW"),
                        )
                    })
                    .when(is_yt && !self.is_youtube_only(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .right_1p5()
                                .top_1p5()
                                .child(self.render_source_pill("YT", true, false)),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("{prefix}_play_{i}")))
                            .absolute()
                            .right_1p5()
                            .bottom_1p5()
                            .size(self.spx(36.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .active(|s| s.opacity(0.8))
                            .shadow(soft_card_shadow())
                            .opacity(0.0)
                            .group_hover(grp, |s| s.opacity(1.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let c = this.core.clone();
                                let album_id = aid_play.clone();
                                this.rt.spawn(async move {
                                    c.play_album_by_id(album_id).await;
                                });
                                cx.notify();
                            }))
                            .child(icon(Icon::Play, self.s(15.0), theme::text_on_accent())),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(display_title),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(meta),
            )
    }

    pub(super) fn render_album_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_lg = self.is_liquid_glass();
        if self.detail_loading {
            return div()
                .px_6()
                .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                .text_sm()
                .text_color(if is_lg {
                    lg_secondary_ink()
                } else {
                    theme::text_secondary()
                })
                .child("Загружаю альбом...");
        }
        if let Some(ref err) = self.detail_error {
            return self.render_detail_error("alb_retry", "Не удалось загрузить альбом", err, cx);
        }
        let Some(ref alb) = self.album_detail else {
            return div()
                .px_6()
                .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                .text_sm()
                .text_color(theme::text_muted())
                .child("Альбом не найден");
        };
        let tracks = alb.all_tracks();
        let alb_liked = self.ui.liked_albums.iter().any(|a| a.id == alb.id);
        let album_for_like = alb.to_album();
        let alb_key = album_key(&alb.id);
        let alb_display = self.item_display_name(&alb_key, &alb.display_title());
        let alb_pinned = self.ui.settings.is_pinned(&alb_key);
        let alb_id_wave = alb.id.clone();
        let alb_title_wave = alb_display.clone();
        let alb_cover_wave = alb.cover_url(300);
        let alb_key_pin = alb_key.clone();
        let alb_key_ren = alb_key.clone();
        let alb_orig_ren = alb.title.clone();
        let alb_cur_ren = alb_display.clone();

        let mut meta_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .text_sm()
            .text_color(if is_lg {
                lg_secondary_ink()
            } else {
                theme::text_secondary()
            });
        let mut has_meta_prefix = false;
        for (ai, art) in alb.artists.iter().enumerate() {
            if art.name.trim().is_empty() {
                continue;
            }
            if has_meta_prefix {
                meta_row = meta_row.child(div().mr_1().child(","));
            }
            let aid = art.id.clone();
            meta_row = meta_row.child(
                div()
                    .id(SharedString::from(format!("alb_hdr_art_{ai}")))
                    .when(!aid.is_empty(), |d| {
                        d.cursor_pointer()
                            .text_color(theme::white())
                            .font_weight(FontWeight::MEDIUM)
                            .hover(|s| s.underline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Page::Artist(aid.clone()), cx);
                            }))
                    })
                    .child(art.name.clone()),
            );
            has_meta_prefix = true;
        }
        if let Some(date_str) = alb.release_date_short() {
            meta_row = meta_row.child(if has_meta_prefix {
                format!(" • {date_str}")
            } else {
                date_str
            });
            has_meta_prefix = true;
        }
        let tracks_word = theme::plural_ru(tracks.len() as i64, "трек", "трека", "треков");
        meta_row = meta_row.child(if has_meta_prefix {
            format!(" • {} {tracks_word}", tracks.len())
        } else {
            format!("{} {tracks_word}", tracks.len())
        });

        let is_yt_album = alb.id.starts_with("yt:");
        let hero_cov_r = if is_lg {
            LgViewTokens::HERO_ARTWORK_RADIUS
        } else {
            8.0
        };
        let header_inner = div()
            .flex()
            .items_end()
            .gap_6()
            .px_6()
            .when(!is_lg, |d| d.pt_4())
            .pb_6()
            .child(
                div()
                    .flex_shrink_0()
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(alb.cover_url(300), 192.0, hero_cov_r)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(theme::white()).child(alb.kind_label()))
                            .when(is_yt_album && !self.is_youtube_only(), |d| {
                                d.child(self.render_source_pill("YouTube Music", true, false))
                            }),
                    )
                    .child(
                        div()
                            .text_size(self.spx(40.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(alb_display),
                    )
                    .child(meta_row),
            );
        let header = self.lg_hero_band(self.cur_header_tint, header_inner);

        let sec = theme::accent_secondary();
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("alb_play")
                    .size(self.spx(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::Album, 0, false, cx);
                    }))
                    .child(icon(Icon::Play, self.s(22.0), theme::text_on_accent())),
            )
            .child(
                div()
                    .id("alb_shuf")
                    .p_2p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.75))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::Album, 0, true, cx);
                    }))
                    .child(icon(Icon::Shuffle, self.s(20.0), theme::text_secondary())),
            )
            .child(
                div()
                    .id("alb_like_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(if alb_liked {
                        theme::with_alpha(theme::heart_red(), 0.16)
                    } else {
                        theme::bg_chip()
                    })
                    .border_1()
                    .border_color(if alb_liked {
                        theme::with_alpha(theme::heart_red(), 0.40)
                    } else {
                        theme::hairline()
                    })
                    .hover(move |s| {
                        s.bg(if alb_liked {
                            theme::with_alpha(theme::heart_red(), 0.24)
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::white())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let c = this.core.clone();
                        let a = album_for_like.clone();
                        this.rt.spawn(async move {
                            c.toggle_like_album(a).await;
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        if alb_liked {
                            Icon::HeartFilled
                        } else {
                            Icon::HeartOutline
                        },
                        self.s(14.0),
                        if alb_liked {
                            theme::heart_red()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(if alb_liked {
                        "В медиатеке"
                    } else {
                        "Сохранить"
                    }),
            )
            .child(
                div()
                    .id("alb_smart_shuf")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::with_alpha(sec, 0.12))
                    .border_1()
                    .border_color(theme::with_alpha(sec, 0.34))
                    .hover(move |s| s.bg(theme::with_alpha(sec, 0.20)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(sec)
                    .on_click(cx.listener({
                        let aid_s = alb.id.clone();
                        move |this, _, _, cx| {
                            this.play_source_smart_shuffle(
                                TrackSource::Album,
                                Some(format!("album:{aid_s}")),
                                cx,
                            );
                        }
                    }))
                    .child(icon(Icon::StarFilled, self.s(12.0), sec))
                    .child("Умный шафл"),
            )
            .child(
                div()
                    .id("alb_dj_mix")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                    .border_1()
                    .border_color(theme::with_alpha(theme::accent_gold(), 0.32))
                    .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.20)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent_gold())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.play_source_dj_mix(TrackSource::Album, cx);
                    }))
                    .child(icon(Icon::Sparkles, self.s(13.0), theme::accent_gold()))
                    .child("DJ-микс"),
            )
            .child(
                div()
                    .id("alb_wave")
                    .px_4()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![format!("album:{alb_id_wave}")],
                            format!("Волна: {alb_title_wave}"),
                            Some(format!("По альбому • {alb_title_wave}")),
                            alb_cover_wave.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(14.0), theme::white()))
                    .child("Волна"),
            )
            .child(
                div()
                    .id("alb_pin_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(if alb_pinned {
                        theme::with_alpha(theme::accent_gold(), 0.14)
                    } else {
                        theme::bg_chip()
                    })
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if alb_pinned {
                        theme::accent_gold()
                    } else {
                        theme::white()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let k = alb_key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        this.show_toast(if now_pinned {
                            "Альбом закреплён"
                        } else {
                            "Альбом откреплён"
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(13.0),
                        if alb_pinned {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(if alb_pinned { "Закреплён" } else { "Закрепить" }),
            )
            .child(
                div()
                    .id("alb_ren_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::RenameLibraryItem {
                                key: alb_key_ren.clone(),
                                original_title: alb_orig_ren.clone(),
                            },
                            alb_cur_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary()))
                    .child("Переименовать"),
            )
            .child(
                div()
                    .id("alb_dl")
                    .p_2p5()
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let list = this
                            .album_detail
                            .as_ref()
                            .map(|a| a.all_tracks())
                            .unwrap_or_default();
                        this.queue_bulk_offline_download(list);
                        cx.notify();
                    }))
                    .child(icon(Icon::Offline, self.s(18.0), theme::white())),
            );

        let mut list = div().flex().flex_col().px_4().pb_8().child(self.render_table_header());
        if tracks.is_empty() {
            list = list.child(
                div()
                    .py_8()
                    .px_4()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("В этом альбоме пока нет доступных треков."),
            );
        } else {
            for (i, tr) in tracks.iter().enumerate() {
                list = list.child(self.render_track_row(tr, i, TrackSource::Album, None, cx));
            }
        }

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(actions)
            .child(list)
    }

    pub(super) fn render_playlist_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_lg = self.is_liquid_glass();
        if self.detail_loading {
            return div()
                .px_6()
                .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                .text_sm()
                .text_color(if is_lg {
                    lg_secondary_ink()
                } else {
                    theme::text_secondary()
                })
                .child("Загружаю плейлист...");
        }
        if let Some(ref err) = self.detail_error {
            return self.render_detail_error("pl_retry", "Не удалось загрузить плейлист", err, cx);
        }
        let Some(ref pl) = self.playlist_detail else {
            return div()
                .px_6()
                .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                .text_sm()
                .text_color(theme::text_muted())
                .child("Плейлист не найден");
        };
        let mut filtered_refs = Vec::with_capacity(pl.tracks.len());
        let mut has_ym_tracks = false;
        let mut has_yt_tracks = false;
        for track in pl.tracks.iter().filter_map(|entry| entry.track.as_ref()) {
            if track.is_youtube() {
                has_yt_tracks = true;
            } else {
                has_ym_tracks = true;
            }
            filtered_refs.push(track);
        }
        let total_n = filtered_refs.len();
        if !self.playlist_filter.trim().is_empty() {
            filtered_refs.retain(|t| self.matches_track_filter(t, &self.playlist_filter, true));
        }
        let display_items = self.apply_track_sort_and_tag_filter_refs(&filtered_refs);
        let use_transformed = self.has_active_track_view_transform();
        let count_label = if display_items.len() != total_n {
            format!(
                "{} из {} {}",
                display_items.len(),
                total_n,
                theme::plural_ru(total_n as i64, "трека", "треков", "треков")
            )
        } else {
            format!(
                "{} {}",
                total_n,
                theme::plural_ru(total_n as i64, "трек", "трека", "треков")
            )
        };
        let is_mine = self
            .ui
            .account
            .as_ref()
            .map(|a| a.account.uid == pl.owner_uid())
            .unwrap_or(false);
        let owner_uid = pl.owner_uid();
        let kind = pl.kind;
        let is_local_editable = self.is_editable_local_playlist(owner_uid, kind);
        let can_edit = (is_mine && kind != 3) || is_local_editable;
        let is_hybrid_or_yt = owner_uid == 0 || pl.is_hybrid_or_youtube();
        let effective_has_yt = has_yt_tracks
            || pl
                .tracks
                .iter()
                .any(|entry| entry.id.starts_with(noctune_api::YT_ID_PREFIX));
        let has_yt_desc = pl
            .description
            .as_deref()
            .is_some_and(|d| d.contains("music.youtube.com") || d.contains("yt:"));
        let source_pill = playlist_source_pill(
            owner_uid,
            has_ym_tracks,
            effective_has_yt,
            has_yt_desc,
            self.is_youtube_only(),
        );
        let pl_liked = self
            .ui
            .playlists
            .iter()
            .any(|p| p.owner_uid() == owner_uid && p.kind == kind);
        let pl_key = playlist_key(owner_uid, kind);
        let pl_display = self.item_display_name(&pl_key, &pl.title);
        let pl_pinned = self.ui.settings.is_pinned(&pl_key);
        let pl_title = pl_display.clone();
        let pl_cover = pl.cover_url(300);
        let pl_key_pin = pl_key.clone();
        let pl_key_ren = pl_key.clone();
        let pl_orig_ren = pl.title.clone();
        let pl_cur_ren = pl_display.clone();

        let hero_cov_r = if is_lg {
            LgViewTokens::HERO_ARTWORK_RADIUS
        } else {
            8.0
        };
        let header_inner = div()
            .flex()
            .items_end()
            .gap_6()
            .px_6()
            .when(!is_lg, |d| d.pt_4())
            .pb_6()
            .child(
                div()
                    .flex_shrink_0()
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(pl.cover_url(300), 192.0, hero_cov_r)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(theme::white()).child("Плейлист"))
                            .when_some(source_pill, |d, (label, is_yt)| {
                                d.child(self.render_source_pill(label, is_yt, false))
                            }),
                    )
                    .child(
                        div()
                            .text_size(self.spx(40.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(pl_display),
                    )
                    .child(
                        div()
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .text_sm()
                            .text_color(if is_lg {
                                lg_secondary_ink()
                            } else {
                                theme::text_secondary()
                            })
                            .child(count_label),
                    ),
            );
        let header = self.lg_hero_band(self.cur_header_tint, header_inner);

        let sec = theme::accent_secondary();
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("pl_play")
                    .size(self.spx(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .active(|s| s.opacity(0.75))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_transformed_source(TrackSource::Playlist, 0, false, cx);
                    }))
                    .child(icon(Icon::Play, self.s(22.0), theme::text_on_accent())),
            )
            .child(
                div()
                    .id("pl_shuf")
                    .p_2p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_transformed_source(TrackSource::Playlist, 0, true, cx);
                    }))
                    .child(icon(Icon::Shuffle, self.s(20.0), theme::text_secondary())),
            )
            .child(
                div()
                    .id("pl_smart_shuf")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::with_alpha(sec, 0.12))
                    .border_1()
                    .border_color(theme::with_alpha(sec, 0.34))
                    .hover(move |s| s.bg(theme::with_alpha(sec, 0.20)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(sec)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source_smart_shuffle(
                            TrackSource::Playlist,
                            Some(format!("playlist:{owner_uid}_{kind}")),
                            cx,
                        );
                    }))
                    .child(icon(Icon::StarFilled, self.s(12.0), sec))
                    .child("Умный шафл"),
            )
            .child(
                div()
                    .id("pl_dj_mix")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                    .border_1()
                    .border_color(theme::with_alpha(theme::accent_gold(), 0.32))
                    .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.20)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent_gold())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.play_source_dj_mix(TrackSource::Playlist, cx);
                    }))
                    .child(icon(Icon::Sparkles, self.s(13.0), theme::accent_gold()))
                    .child("DJ-микс"),
            )
            .when(!is_hybrid_or_yt, |d| {
                d.child(
                    div()
                        .id("pl_wave")
                        .px_4()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                vec![format!("playlist:{owner_uid}_{kind}")],
                                format!("Волна: {pl_title}"),
                                Some(format!("По плейлисту • {pl_title}")),
                                pl_cover.clone(),
                                cx,
                            );
                        }))
                        .child(icon(Icon::Wave, self.s(14.0), theme::white()))
                        .child("Волна"),
                )
            })
            .when(!is_mine && !is_local_editable, |d| {
                d.child(
                    div()
                        .id("pl_like_btn")
                        .px_3p5()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(if pl_liked {
                            theme::with_alpha(theme::heart_red(), 0.16)
                        } else {
                            theme::bg_chip()
                        })
                        .border_1()
                        .border_color(if pl_liked {
                            theme::with_alpha(theme::heart_red(), 0.40)
                        } else {
                            theme::hairline()
                        })
                        .hover(move |s| {
                            s.bg(if pl_liked {
                                theme::with_alpha(theme::heart_red(), 0.24)
                            } else {
                                theme::bg_chip_hover()
                            })
                        })
                        .active(|s| s.opacity(0.78))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let c = this.core.clone();
                            let Some(p) = this.playlist_detail.as_ref()
                                .filter(|p| p.owner_uid() == owner_uid && p.kind == kind)
                                .cloned() else { return };
                            this.rt.spawn(async move {
                                c.toggle_like_playlist(p).await;
                            });
                            cx.notify();
                        }))
                        .child(icon(
                            if pl_liked {
                                Icon::HeartFilled
                            } else {
                                Icon::HeartOutline
                            },
                            self.s(14.0),
                            if pl_liked {
                                theme::heart_red()
                            } else {
                                theme::text_secondary()
                            },
                        ))
                        .child(if pl_liked {
                            "В медиатеке"
                        } else {
                            "Сохранить в медиатеку"
                        }),
                )
            })
            .when(self.ui.settings.modules.playlist_tools, |d| {
                d.child(
                    div()
                        .id("pl_combine_btn")
                        .px_3p5()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .whitespace_nowrap()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.combine_pl_a = Some((owner_uid, kind));
                            this.modules_tab = ModulesTab::Library;
                            this.expanded_module = Some("playlist_tools");
                            this.navigate(Page::Modules, cx);
                        }))
                        .child(icon(Icon::Plus, self.s(13.0), theme::accent_gold()))
                        .child("Комбинировать…"),
                )
            })
            .child(
                div()
                    .id("pl_pin_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(if pl_pinned {
                        theme::with_alpha(theme::accent_gold(), 0.14)
                    } else {
                        theme::bg_chip()
                    })
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if pl_pinned {
                        theme::accent_gold()
                    } else {
                        theme::white()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let k = pl_key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        this.show_toast(if now_pinned {
                            "Плейлист закреплён"
                        } else {
                            "Плейлист откреплён"
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(13.0),
                        if pl_pinned {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(if pl_pinned { "Закреплён" } else { "Закрепить" }),
            )
            .when(!is_mine && !is_local_editable, |d| {
                d.child(
                    div()
                        .id("pl_local_ren_btn")
                        .px_3p5()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::RenameLibraryItem {
                                    key: pl_key_ren.clone(),
                                    original_title: pl_orig_ren.clone(),
                                },
                                pl_cur_ren.clone(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary()))
                        .child("Переименовать"),
                )
            })
            .child(
                div()
                    .id("pl_dl")
                    .p_2p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let list: Vec<Track> = this
                            .playlist_detail
                            .as_ref()
                            .map(|p| p.tracks.iter().filter_map(|e| e.track.clone()).collect())
                            .unwrap_or_default();
                        this.queue_bulk_offline_download(list);
                        cx.notify();
                    }))
                    .child(icon(Icon::Offline, self.s(18.0), theme::text_secondary())),
            );

        if can_edit {
            if self.ui.settings.modules.playlist_tools {
                actions = actions.child(
                    div()
                        .id("pl_dedup_btn")
                        .px_3p5()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .whitespace_nowrap()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let c = this.core.clone();
                            this.rt.spawn(async move {
                                c.deduplicate_playlist(kind).await;
                            });
                            cx.notify();
                        }))
                        .child(icon(Icon::Copy, self.s(13.0), theme::accent_gold()))
                        .child("Убрать дубликаты"),
                );
            }
            actions = actions
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().w(self.spx(200.)).child(self.render_input_box(
                            "pl_ren_in",
                            ActiveField::RenamePlaylist,
                            &self.playlist_rename_input,
                            "Новое название...",
                            cx,
                        )))
                        .child(
                            div()
                                .id("pl_ren_save")
                                .px_3p5()
                                .h(self.spx(36.))
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .active(|s| s.opacity(0.78))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_on_accent())
                                .whitespace_nowrap()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let new_title =
                                        this.playlist_rename_input.trim().to_string();
                                    if new_title.is_empty() {
                                        this.show_toast("Введи название плейлиста");
                                    } else {
                                        this.active_field = ActiveField::None;
                                        let c = this.core.clone();
                                        this.rt.spawn(async move {
                                            c.rename_playlist(kind, new_title).await;
                                        });
                                    }
                                    cx.notify();
                                }))
                                .child(icon(Icon::Check, self.s(13.0), theme::text_on_accent()))
                                .child("Сохранить"),
                        ),
                )
                .child({
                    let confirming = self.confirm_delete_playlist == Some((owner_uid, kind));
                    div()
                        .id("pl_del")
                        .px_3()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(if confirming {
                            theme::danger_red()
                        } else {
                            theme::bg_chip()
                        })
                        .hover(|s| {
                            if confirming {
                                s.bg(theme::danger_red())
                            } else {
                                s.bg(theme::bg_chip_hover())
                            }
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(if confirming {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if confirming {
                            theme::white()
                        } else {
                            theme::danger_red()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.confirm_delete_playlist == Some((owner_uid, kind)) {
                                this.confirm_delete_playlist = None;
                                let c = this.core.clone();
                                this.navigate(Page::Collection(CollectionTab::Playlists), cx);
                                this.rt.spawn(async move { c.delete_playlist(kind).await });
                            } else {
                                this.confirm_delete_playlist = Some((owner_uid, kind));
                                this.show_toast("Нажми ещё раз, чтобы удалить плейлист");
                                cx.notify();
                            }
                        }))
                        .child(if confirming { "Точно удалить?" } else { "Удалить" })
                });
        }

        let filter_row = div()
            .px_6()
            .pb_3()
            .flex()
            .items_center()
            .justify_end()
            .child(div().w(self.spx(280.)).child(self.render_input_box(
                "pl_filter_in",
                ActiveField::PlaylistFilter,
                &self.playlist_filter,
                "Фильтр по названию, артисту, альбому или #тегу...",
                cx,
            )));

        let rem_kind = if can_edit { Some(kind) } else { None };
        let pl_key_id = (owner_uid, kind);
        let fallback_header_offset = if is_lg {
            414.0 + self.lg_hero_extra_top_unscaled()
        } else {
            414.0
        };
        let measured_header_h = PLAYLIST_HEADER_HEIGHT.with(|cell| {
            cell.borrow()
                .and_then(|(k, h)| (k == pl_key_id).then_some(h))
        });
        let header_offset =
            resolve_playlist_header_offset(measured_header_h, self.ui_scale, fallback_header_offset);
        let list = self.render_virtual_tracks_transformed(
            &display_items,
            TrackSource::Playlist,
            use_transformed,
            rem_kind,
            header_offset,
            cx,
        );

        let header_stack = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .child(
                canvas(
                    move |bounds, _, _| {
                        let h = f32::from(bounds.size.height);
                        if h.is_finite() && h > 0.0 {
                            PLAYLIST_HEADER_HEIGHT.with(|cell| {
                                *cell.borrow_mut() = Some((pl_key_id, h));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(header)
            .child(actions)
            .child(filter_row)
            .child(self.render_sort_tag_toolbar("pl", &filtered_refs, cx));

        div()
            .flex()
            .flex_col()
            .child(header_stack)
            .child(list)
    }

}

fn pick_latest_release<'a>(last_releases: &'a [Album], albums: &'a [Album]) -> Option<&'a Album> {
    match (last_releases.first(), albums.first()) {
        (Some(lr), Some(alb)) => {
            if alb.release_sort_key() >= lr.release_sort_key() {
                Some(alb)
            } else {
                Some(lr)
            }
        }
        (Some(lr), None) => Some(lr),
        (None, Some(alb)) => Some(alb),
        (None, None) => None,
    }
}

fn sort_albums_popular_local(visible_albums: &mut [&Album], popular_album_ids: &[String]) {
    let pop_rank: HashMap<&str, usize> = popular_album_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    visible_albums.sort_by(|a, b| {
        let ra = pop_rank.get(a.id.as_str()).copied().unwrap_or(usize::MAX);
        let rb = pop_rank.get(b.id.as_str()).copied().unwrap_or(usize::MAX);
        ra.cmp(&rb)
            .then_with(|| b.likes_count.unwrap_or(0).cmp(&a.likes_count.unwrap_or(0)))
            .then_with(|| b.release_sort_key().cmp(&a.release_sort_key()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_alb(id: &str, date: &str, likes: Option<u64>) -> Album {
        Album {
            id: id.into(),
            title: id.into(),
            year: date.get(..4).and_then(|s| s.parse().ok()),
            release_date: Some(date.into()),
            likes_count: likes,
            ..Default::default()
        }
    }

    #[test]
    fn pick_latest_release_prefers_strictly_newer_date_over_stale_last_releases() {
        let stale_last = vec![mk_alb("old_lr", "2026-06-26T00:00:00+03:00", None)];
        let direct = vec![mk_alb("45451495", "2026-12-18T00:00:00+03:00", None)];
        assert_eq!(
            pick_latest_release(&stale_last, &direct).map(|a| a.id.as_str()),
            Some("45451495")
        );

        let newer_last = vec![mk_alb("brand_new", "2026-12-19T00:00:00+03:00", None)];
        assert_eq!(
            pick_latest_release(&newer_last, &direct).map(|a| a.id.as_str()),
            Some("brand_new")
        );
    }

    #[test]
    fn sort_albums_popular_local_respects_yandex_popular_rank_before_likes() {
        let a = mk_alb("38108249", "2025-10-03", Some(5328));
        let b = mk_alb("27532032", "2023-10-13", Some(20132));
        let c = mk_alb("34322224", "2025-01-24", Some(29619));
        let d = mk_alb("unranked_hi", "2026-01-01", Some(99999));
        let e = mk_alb("unranked_lo", "2026-02-01", Some(100));
        let mut list = vec![&e, &d, &c, &b, &a];
        let pop_ids = vec!["38108249".into(), "27532032".into(), "34322224".into()];
        sort_albums_popular_local(&mut list, &pop_ids);
        let ids: Vec<&str> = list.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["38108249", "27532032", "34322224", "unranked_hi", "unranked_lo"]
        );
    }

    #[test]
    fn partition_bulk_offline_tracks_deduplicates_offline_and_inflight() {
        let mk_track = |id: &str| Track {
            id: id.into(),
            title: id.into(),
            ..Default::default()
        };
        let mut offline = HashSet::new();
        offline.insert("t1".to_string());
        let mut inflight = HashSet::new();
        inflight.insert("t2".to_string());

        let (queued, skipped_inflight) = partition_bulk_offline_tracks(
            vec![
                mk_track("t1"),
                mk_track("t2"),
                mk_track("t3"),
                mk_track("t3"),
                mk_track("t4"),
            ],
            &offline,
            &mut inflight,
        );
        let q_ids: Vec<&str> = queued.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(q_ids, vec!["t3", "t4"]);
        assert_eq!(skipped_inflight, 1);
        assert!(inflight.contains("t3"));
        assert!(inflight.contains("t4"));
    }

    #[test]
    fn playlist_source_pill_distinguishes_local_ym_yt_and_hybrid() {
        assert_eq!(playlist_source_pill(0, false, false, false, false), Some(("Локальный", false)));
        assert_eq!(playlist_source_pill(0, true, false, false, false), Some(("Локальный", false)));
        assert_eq!(playlist_source_pill(0, true, true, false, false), Some(("Гибрид · YM + YT", false)));
        assert_eq!(playlist_source_pill(0, true, true, false, true), Some(("Гибрид · YM + YT", false)));
        assert_eq!(playlist_source_pill(0, false, true, false, false), Some(("YouTube Music", true)));
        assert_eq!(playlist_source_pill(0, false, true, false, true), None);
        assert_eq!(playlist_source_pill(42, false, false, true, false), Some(("YouTube Music", true)));
        assert_eq!(playlist_source_pill(42, true, false, false, false), None);
    }

    #[test]
    fn resolve_playlist_header_offset_handles_scale_and_invalid_values() {
        assert_eq!(resolve_playlist_header_offset(Some(600.0), 1.25, 414.0), 480.0);
        assert_eq!(resolve_playlist_header_offset(None, 1.0, 414.0), 414.0);
        assert_eq!(resolve_playlist_header_offset(Some(f32::NAN), 1.0, 414.0), 414.0);
        assert_eq!(resolve_playlist_header_offset(Some(0.0), 1.0, 414.0), 414.0);
        assert_eq!(resolve_playlist_header_offset(Some(500.0), 0.0, 414.0), 414.0);
    }
}
