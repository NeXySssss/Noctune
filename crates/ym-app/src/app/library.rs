use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    div, prelude::*, px, rgb, rgba,
    Context, FontWeight, MouseButton, Pixels,
    Point, SharedString,
};
use ym_api::Track;

impl YmApp {
    // ─────────────────────────── Search View ───────────────────────────

    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = div().flex().items_center().gap_2();
        for t in [
            SearchTab::All,
            SearchTab::Tracks,
            SearchTab::Artists,
            SearchTab::Albums,
            SearchTab::Playlists,
        ] {
            let active = self.search_tab == t;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("stab_{}", t.api_type())))
                    .px_4()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .bg(if active {
                        theme::white()
                    } else {
                        theme::bg_chip()
                    })
                    .text_color(if active {
                        theme::text_dark()
                    } else {
                        theme::white()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.search_tab != t {
                            this.page_anim = 0.0;
                            this.center_scroll.reset();
                            this.search_tab = t;
                        }
                        this.submit_search(cx);
                    }))
                    .child(t.label()),
            );
        }

        let mut col = div().flex().flex_col().gap_5().px_6().pb_8().child(tabs);

        if self.search_loading {
            col = col.child(div().text_sm().text_color(theme::text_secondary()).child("Ищу..."));
        } else if let Some(ref sr) = self.search_result {
            if let Some(ref ab) = sr.artists {
                if !ab.results.is_empty() {
                    let mut grid = div().flex().flex_wrap().gap_4();
                    for (i, a) in ab.results.iter().take(6).enumerate() {
                        let aid = a.id.clone();
                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("sart_{i}")))
                                .w(self.spx(148.))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(Page::Artist(aid.clone()), cx);
                                }))
                                .child(self.cover_img(a.cover_url(200), 124.0, 62.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_center()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(a.name.clone()),
                                ),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Исполнители"))
                            .child(grid),
                    );
                }
            }
            if let Some(ref tb) = sr.tracks {
                if !tb.results.is_empty() {
                    let mut list = div().flex().flex_col().child(self.render_table_header());
                    for (i, tr) in tb.results.iter().take(25).enumerate() {
                        list = list.child(self.render_track_row(tr, i, TrackSource::Search, None, cx));
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Треки"))
                            .child(list),
                    );
                }
            }
            if let Some(ref albs) = sr.albums {
                if !albs.results.is_empty() {
                    let mut grid = div().flex().flex_wrap().gap_4();
                    for (i, alb) in albs.results.iter().take(8).enumerate() {
                        let aid = alb.id.clone();
                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("salb_{i}")))
                                .w(self.spx(164.))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(Page::Album(aid.clone()), cx);
                                }))
                                .child(self.cover_img(alb.cover_url(200), 144.0, 6.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(alb.title.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(alb.artist_names()),
                                ),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Альбомы"))
                            .child(grid),
                    );
                }
            }
            if let Some(ref pls) = sr.playlists {
                if !pls.results.is_empty() {
                    let mut grid = div().flex().flex_wrap().gap_4();
                    for (i, pl) in pls.results.iter().take(8).enumerate() {
                        let owner = pl.owner_uid();
                        let kind = pl.kind;
                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("spl_{i}")))
                                .w(self.spx(164.))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(
                                        Page::Playlist {
                                            owner_uid: owner,
                                            kind,
                                        },
                                        cx,
                                    );
                                }))
                                .child(self.cover_img(pl.cover_url(200), 144.0, 6.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(pl.title.clone()),
                                ),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Плейлисты"))
                            .child(grid),
                    );
                }
            }
        } else {
            col = col.child(
                div()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("Введи запрос в поле поиска сверху и нажми Enter."),
            );
        }

        col
    }

    // ─────────────────────────── Collection Views (Spotify + YT Music Grid) ───────────────────────────

    pub(super) fn render_collection(&self, tab: CollectionTab, cx: &mut Context<Self>) -> impl IntoElement {
        match tab {
            CollectionTab::Likes => {
                // ZERO Vec<Track> clones on render! Filter by reference only.
                let q = self.likes_filter.to_lowercase();
                let filtered_refs: Vec<&Track> = if q.is_empty() {
                    self.ui.liked_tracks.iter().collect()
                } else {
                    self.ui
                        .liked_tracks
                        .iter()
                        .filter(|t| {
                            t.title.to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .collect()
                };

                let show_toolbar =
                    self.ui.settings.modules.playlist_tools || self.ui.settings.modules.tagify;
                let display_items = self.apply_track_sort_and_tag_filter_refs(&filtered_refs);
                let use_transformed = self.has_active_track_view_transform();
                let count_label = if display_items.len() != self.ui.liked_tracks.len() {
                    format!(
                        "{} из {} треков",
                        display_items.len(),
                        self.ui.liked_tracks.len()
                    )
                } else {
                    format!("{} треков", self.ui.liked_tracks.len())
                };

                // Spotify-style Big Gradient Hero Header for Liked Songs!
                let header = div()
                    .flex()
                    .items_end()
                    .gap_6()
                    .px_6()
                    .pt_4()
                    .pb_6()
                    .child(
                        div()
                            .shadow(soft_card_shadow())
                            .child(self.liked_gradient_cover(192.0, 8.0)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child("Плейлист"),
                            )
                            .child(
                                div()
                                    .text_size(self.spx(44.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::white())
                                    .child("Мне нравится"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_secondary())
                                    .child(count_label),
                            ),
                    );

                let action_bar = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .py_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .id("likes_big_play")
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
                                        this.play_transformed_source(
                                            TrackSource::LikedFiltered,
                                            0,
                                            false,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::Play, self.s(22.0), theme::text_dark())),
                            )
                            .child(
                                div()
                                    .id("likes_shuf_btn")
                                    .p_2()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.play_transformed_source(
                                            TrackSource::LikedFiltered,
                                            0,
                                            true,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::Shuffle, self.s(20.0), theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("likes_smart_shuf")
                                    .px_3p5()
                                    .h(self.spx(34.))
                                    .rounded_full()
                                    .bg(rgba(0xb794f41e))
                                    .border_1()
                                    .border_color(rgba(0xb794f455))
                                    .hover(|s| s.bg(rgba(0xb794f433)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xd6bcfa))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_source_smart_shuffle(
                                            TrackSource::LikedFiltered,
                                            Some("user:onyourwave".into()),
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::StarFilled, self.s(12.0), rgb(0xd6bcfa).into()))
                                    .child("Умный шафл"),
                            )
                            .child(
                                div()
                                    .id("likes_dj_mix")
                                    .px_3p5()
                                    .h(self.spx(34.))
                                    .rounded_full()
                                    .bg(rgba(0xffcc001c))
                                    .border_1()
                                    .border_color(rgba(0xffcc0050))
                                    .hover(|s| s.bg(rgba(0xffcc0030)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::accent_gold())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_source_dj_mix(TrackSource::LikedFiltered, cx);
                                    }))
                                    .child(icon(Icon::Eq, self.s(13.0), theme::accent_gold()))
                                    .child("DJ-микс"),
                            ),
                    )
                    .child(div().w(self.spx(260.)).child(self.render_input_box(
                        "likes_filter_in",
                        ActiveField::LikesFilter,
                        &self.likes_filter,
                        "Фильтр в «Мне нравится»...",
                        cx,
                    )));

                let list = self.render_virtual_tracks_transformed(
                    &display_items,
                    TrackSource::LikedFiltered,
                    use_transformed,
                    None,
                    if show_toolbar { 366.0 } else { 310.0 },
                    cx,
                );

                div()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(action_bar)
                    .when(show_toolbar, |d| {
                        d.child(self.render_sort_tag_toolbar("likes", &filtered_refs, cx))
                    })
                    .child(list)
            }
            CollectionTab::Artists => {
                // YT Music / Spotify Circular Artist Grid!
                let mut grid = div().flex().flex_wrap().gap_5();
                for (i, a) in self.ui.liked_artists.iter().enumerate() {
                    let aid = a.id.clone();
                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_art_{i}")))
                            .w(self.spx(164.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_3()
                            .rounded(px(10.))
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2p5()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Page::Artist(aid.clone()), cx);
                            }))
                            .child(
                                div()
                                    .shadow(soft_card_shadow())
                                    .child(self.cover_img(a.cover_url(200), 140.0, 70.0)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_center()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(a.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("Исполнитель"),
                            ),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .px_6()
                    .pb_8()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Исполнители"),
                    )
                    .child(grid)
            }
            CollectionTab::Albums => {
                // Folders row (clickable -> floating popover, droppable -> move album into folder!)
                let mut folders_row = div().flex().flex_wrap().items_center().gap_2p5();
                for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                    let fid = folder.id.clone();
                    let fid_click = fid.clone();
                    let fid_rmb = fid.clone();
                    let fid_drop = fid.clone();
                    let fname = folder.name.clone();
                    let fname_drop = fname.clone();
                    let cnt = folder.items.len();
                    folders_row = folders_row.child(
                        div()
                            .id(SharedString::from(format!("coll_alb_fld_{fi}")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3p5()
                            .py_2()
                            .rounded(px(10.))
                            .bg(rgba(0xffcc0016))
                            .border_1()
                            .border_color(rgba(0xffcc0038))
                            .hover(|s| s.bg(rgba(0xffcc0028)))
                            .cursor_pointer()
                            .drag_over::<DragLibraryItem>(|s, _, _, _| {
                                s.bg(rgba(0xffcc003a)).border_color(theme::accent_gold())
                            })
                            .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                                let k = dragged.key.clone();
                                let f = fid_drop.clone();
                                this.core.mutate_settings(|s| s.move_item_to_folder(&k, &f));
                                this.show_toast(format!(
                                    "«{}» → папка «{}»",
                                    dragged.title, fname_drop
                                ));
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.close_all_popovers();
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y) + 12.0,
                                    });
                                    cx.notify();
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.folder_context_menu = Some(FolderContextMenu {
                                        folder_id: fid_rmb.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(fname),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("{cnt}")),
                            ),
                    );
                }
                folders_row = folders_row.child(
                    div()
                        .id("coll_alb_add_fld")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::CreateFolder { initial_item: None },
                                String::new(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::FolderPlus, self.s(15.0), theme::text_secondary()))
                        .child("Новая папка"),
                );

                let mut indices: Vec<usize> = (0..self.ui.liked_albums.len()).collect();
                indices.sort_by_key(|&i| {
                    let k = album_key(&self.ui.liked_albums[i].id);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                let mut grid = div().flex().flex_wrap().gap_5();
                for i in indices {
                    let alb = &self.ui.liked_albums[i];
                    let aid = alb.id.clone();
                    let key = album_key(&aid);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &alb.title);
                    let subtitle = alb.artist_names();
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = alb.title.clone();
                    let rmb_cover = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_alb_{i}")))
                            .relative()
                            .w(self.spx(176.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_2p5()
                            .rounded(px(8.))
                            .bg(theme::bg_card())
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(self.cover_img(alb.cover_url(200), 156.0, 6.0))
                                    .when(pinned, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_1p5()
                                                .right_1p5()
                                                .size(self.spx(24.))
                                                .rounded_full()
                                                .bg(rgba(0x000000aa))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon(
                                                    Icon::Pin,
                                                    self.s(12.0),
                                                    theme::accent_gold(),
                                                )),
                                        )
                                    }),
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
                                    .child(subtitle),
                            ),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Альбомы"))
                    .child(folders_row)
                    .child(grid)
            }
            CollectionTab::Playlists => {
                let mut folders_row = div().flex().flex_wrap().items_center().gap_2p5();
                for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                    let fid = folder.id.clone();
                    let fid_click = fid.clone();
                    let fid_rmb = fid.clone();
                    let fid_drop = fid.clone();
                    let fname = folder.name.clone();
                    let fname_drop = fname.clone();
                    let cnt = folder.items.len();
                    folders_row = folders_row.child(
                        div()
                            .id(SharedString::from(format!("coll_pl_fld_{fi}")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3p5()
                            .py_2()
                            .rounded(px(10.))
                            .bg(rgba(0xffcc0016))
                            .border_1()
                            .border_color(rgba(0xffcc0038))
                            .hover(|s| s.bg(rgba(0xffcc0028)))
                            .cursor_pointer()
                            .drag_over::<DragLibraryItem>(|s, _, _, _| {
                                s.bg(rgba(0xffcc003a)).border_color(theme::accent_gold())
                            })
                            .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                                let k = dragged.key.clone();
                                let f = fid_drop.clone();
                                this.core.mutate_settings(|s| s.move_item_to_folder(&k, &f));
                                this.show_toast(format!(
                                    "«{}» → папка «{}»",
                                    dragged.title, fname_drop
                                ));
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.close_all_popovers();
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y) + 12.0,
                                    });
                                    cx.notify();
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.folder_context_menu = Some(FolderContextMenu {
                                        folder_id: fid_rmb.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(fname),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("{cnt}")),
                            ),
                    );
                }
                folders_row = folders_row.child(
                    div()
                        .id("coll_pl_add_fld")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::CreateFolder { initial_item: None },
                                String::new(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::FolderPlus, self.s(15.0), theme::text_secondary()))
                        .child("Новая папка"),
                );

                let mut indices: Vec<usize> = (0..self.ui.playlists.len()).collect();
                indices.sort_by_key(|&i| {
                    let pl = &self.ui.playlists[i];
                    let k = playlist_key(pl.owner_uid(), pl.kind);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                let mut grid = div().flex().flex_wrap().gap_5();
                for i in indices {
                    let pl = &self.ui.playlists[i];
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let key = playlist_key(owner, kind);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &pl.title);
                    let subtitle = format!("{} треков", pl.track_count);
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = pl.title.clone();
                    let rmb_cover = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");

                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_pl_{i}")))
                            .relative()
                            .w(self.spx(176.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_2p5()
                            .rounded(px(8.))
                            .bg(theme::bg_card())
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(
                                    Page::Playlist {
                                        owner_uid: owner,
                                        kind,
                                    },
                                    cx,
                                );
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: false,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(self.cover_img(pl.cover_url(200), 156.0, 6.0))
                                    .when(pinned, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_1p5()
                                                .right_1p5()
                                                .size(self.spx(24.))
                                                .rounded_full()
                                                .bg(rgba(0x000000aa))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon(
                                                    Icon::Pin,
                                                    self.s(12.0),
                                                    theme::accent_gold(),
                                                )),
                                        )
                                    }),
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
                                    .child(subtitle),
                            ),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Плейлисты"))
                    .child(folders_row)
                    .child(grid)
            }
            CollectionTab::History => {
                let mut list = div().flex().flex_col().child(self.render_table_header());
                for (i, tr) in self.ui.history_tracks.iter().enumerate() {
                    list = list.child(self.render_track_row(tr, i, TrackSource::History, None, cx));
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Недавно прослушано"),
                    )
                    .child(list)
            }
            CollectionTab::Offline => {
                let mut list = div().flex().flex_col().gap_1();
                if self.ui.offline_tracks.is_empty() {
                    list = list.child(
                        div()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Пока нет скачанных треков. Открой меню ⋯ у любого трека или нажми ↓ в альбоме."),
                    );
                } else {
                    for (i, (tr, sz)) in self.ui.offline_tracks.iter().enumerate() {
                        let mb = *sz as f64 / (1024.0 * 1024.0);
                        let tid = tr.id.clone();
                        list = list.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .child(self.render_track_row(tr, i, TrackSource::Offline, None, cx)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(format!("{mb:.1} МБ")),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("off_del_{i}")))
                                        .p_2()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.core.remove_offline_track(&tid);
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Close, 14.0, theme::danger_red())),
                                ),
                        );
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Офлайн-треки"),
                    )
                    .child(list)
            }
        }
    }

}
