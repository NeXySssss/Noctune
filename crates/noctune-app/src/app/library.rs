use super::liquid_glass_views::{lg_secondary_ink, lg_tabular_nums, LgViewTokens};
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    div, prelude::*, px, rgba,
    Context, FontWeight, MouseButton, Pixels,
    Point, SharedString,
};
use std::collections::HashSet;
use noctune_api::Track;

impl NoctuneApp {
    fn render_collection_tabs(
        &self,
        active: CollectionTab,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let tabs: &[(CollectionTab, &'static str, Icon, &'static str)] = &[
            (CollectionTab::Likes, "coll_tab_likes", Icon::HeartFilled, "Мне нравится"),
            (CollectionTab::Playlists, "coll_tab_pl", Icon::Playlist, "Плейлисты"),
            (CollectionTab::Albums, "coll_tab_alb", Icon::Disc, "Альбомы"),
            (CollectionTab::Artists, "coll_tab_art", Icon::Artist, "Артисты"),
            (CollectionTab::History, "coll_tab_hist", Icon::History, "История"),
            (CollectionTab::Offline, "coll_tab_off", Icon::Offline, "Офлайн"),
        ];
        let mut strip = div().flex().flex_wrap().items_center().gap_1p5();
        for &(tab, id, ic, label) in tabs {
            let is_active = active == tab;
            strip = strip.child(
                div()
                    .id(id)
                    .px_3()
                    .h(self.spx(30.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(if is_active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .bg(if is_active {
                        theme::white()
                    } else {
                        theme::bg_chip()
                    })
                    .text_color(if is_active {
                        theme::text_dark()
                    } else {
                        theme::text_secondary()
                    })
                    .hover(|s| {
                        if is_active {
                            s.bg(theme::white())
                        } else {
                            s.bg(theme::bg_chip_hover()).text_color(theme::white())
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(Page::Collection(tab), cx);
                    }))
                    .child(icon(
                        ic,
                        self.s(13.0),
                        if is_active {
                            theme::text_dark()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(label),
            );
        }
        strip
    }

    fn render_collection_folders_row(
        &self,
        prefix: &'static str,
        tab: CollectionTab,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let present_keys: HashSet<String> = match tab {
            CollectionTab::Albums => self
                .ui
                .liked_albums
                .iter()
                .map(|a| album_key(&a.id))
                .collect(),
            CollectionTab::Playlists => self
                .ui
                .playlists
                .iter()
                .map(|p| playlist_key(p.owner_uid(), p.kind))
                .collect(),
            _ => HashSet::new(),
        };
        let mut folders_row = div().flex().flex_wrap().items_center().gap_2p5();
        for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
            let fid = folder.id.clone();
            let fid_click = fid.clone();
            let fid_rmb = fid.clone();
            let fid_drop = fid.clone();
            let fname = folder.name.clone();
            let fname_drop = fname.clone();
            let cnt = folder
                .items
                .iter()
                .filter(|k| present_keys.contains(*k))
                .count();
            folders_row = folders_row.child(
                div()
                    .id(SharedString::from(format!("{prefix}_fld_{fi}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3p5()
                    .py_2()
                    .rounded(px(10.))
                    .bg(theme::with_alpha(theme::accent_gold(), 0.09))
                    .border_1()
                    .border_color(theme::with_alpha(theme::accent_gold(), 0.22))
                    .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.16)))
                    .cursor_pointer()
                    .drag_over::<DragLibraryItem>(|s, _, _, _| {
                        s.bg(theme::with_alpha(theme::accent_gold(), 0.24))
                            .border_color(theme::accent_gold())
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
                            cx.stop_propagation();
                            let already = this
                                .folder_popover
                                .as_ref()
                                .is_some_and(|p| p.folder_id == fid_click);
                            this.close_all_popovers();
                            if !already {
                                this.folder_scroll.reset();
                                this.folder_popover = Some(FolderPopover {
                                    folder_id: fid_click.clone(),
                                    x: f32::from(ev.position.x),
                                    y: f32::from(ev.position.y) + 12.0,
                                });
                            }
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
        folders_row.child(
            div()
                .id(SharedString::from(format!("{prefix}_add_fld")))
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
        )
    }

    // ─────────────────────────── Search View ───────────────────────────

    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = div().flex().flex_wrap().items_center().gap_2();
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
                    .h(self.spx(30.))
                    .flex()
                    .items_center()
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

        let err_card_r = self.lg_card_radius(12.0);
        let search_card_r = self.lg_card_radius(8.0);
        let search_cover_r = self.lg_card_cover_radius(6.0);
        let (search_art_pad, search_art_cov) = self.card_pad_and_cover(148.0);
        let (search_card_pad_u, search_card_cov) = self.card_pad_and_cover(164.0);
        let search_card_pad = self.spx(search_card_pad_u);

        let mut col = div().flex().flex_col().gap_5().px_6().pb_8().child(tabs);

        if self.search_loading {
            col = col.child(div().text_sm().text_color(theme::text_secondary()).child("Ищу..."));
        } else if let Some(ref err) = self.search_error {
            col = col.child(
                div()
                    .p_4()
                    .rounded(px(err_card_r))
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
                                    .child("Ошибка поиска"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(err.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id("search_retry_btn")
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
                                this.submit_search(cx);
                            }))
                            .child("Повторить"),
                    ),
            );
        } else if let Some(unified) = self.active_unified_search() {
            col = col.child(self.render_unified_search_body(unified, cx));
        } else if let Some(ref sr) = self.search_result {
            let artist_limit = if self.search_tab == SearchTab::Artists {
                usize::MAX
            } else {
                6
            };
            let track_limit = if self.search_tab == SearchTab::Tracks {
                usize::MAX
            } else {
                8
            };
            let album_limit = if self.search_tab == SearchTab::Albums {
                usize::MAX
            } else {
                8
            };
            let playlist_limit = if self.search_tab == SearchTab::Playlists {
                usize::MAX
            } else {
                8
            };
            let mut any_results = false;
            let mut has_more_in_tab: Option<(usize, u32)> = None;

            if let Some(ref ab) = sr.artists
                && !ab.results.is_empty()
            {
                any_results = true;
                let mut grid = div().flex().flex_wrap().gap_4();
                for (i, a) in ab.results.iter().take(artist_limit).enumerate() {
                    let aid = a.id.clone();
                    let rmb_id = a.id.clone();
                    let rmb_name = a.name.clone();
                    let rmb_cov = a.cover_url(300);
                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("sart_{i}")))
                            .w(self.spx(148.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(self.spx(search_art_pad))
                            .rounded(px(search_card_r))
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
                            .child(self.cover_img(
                                a.cover_url(200),
                                search_art_cov,
                                search_art_cov * 0.5,
                            ))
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
                if self.search_tab == SearchTab::Artists && ab.has_more(self.search_page) {
                    has_more_in_tab = Some((ab.results.len(), ab.total));
                }
                let mut hdr = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Исполнители"));
                if self.search_tab == SearchTab::All && ab.total as usize > artist_limit {
                    hdr = hdr.child(
                        div()
                            .id("s_more_artists")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_tab = SearchTab::Artists;
                                this.submit_search(cx);
                            }))
                            .child(format!("Все ({}) ›", ab.total)),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(hdr)
                        .child(grid),
                );
            }
            if let Some(ref tb) = sr.tracks
                && !tb.results.is_empty()
            {
                any_results = true;
                let mut list = div().flex().flex_col().child(self.render_table_header());
                for (i, tr) in tb.results.iter().take(track_limit).enumerate() {
                    list = list.child(self.render_track_row(tr, i, TrackSource::Search, None, cx));
                }
                if self.search_tab == SearchTab::Tracks && tb.has_more(self.search_page) {
                    has_more_in_tab = Some((tb.results.len(), tb.total));
                }
                let mut hdr = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Треки"));
                if self.search_tab == SearchTab::All && tb.total as usize > track_limit {
                    hdr = hdr.child(
                        div()
                            .id("s_more_tracks")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_tab = SearchTab::Tracks;
                                this.submit_search(cx);
                            }))
                            .child(format!("Все ({}) ›", tb.total)),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(hdr)
                        .child(list),
                );
            }
            if let Some(ref albs) = sr.albums
                && !albs.results.is_empty()
            {
                any_results = true;
                let mut grid = div().flex().flex_wrap().gap_4();
                for (i, alb) in albs.results.iter().take(album_limit).enumerate() {
                    let aid = alb.id.clone();
                    let rmb_key = album_key(&alb.id);
                    let display_title = self.item_display_name(&rmb_key, &alb.display_title());
                    let rmb_orig = alb.title.clone();
                    let rmb_cov = alb.cover_url(300);
                    let wave_seed = format!("album:{}", alb.id);
                    let meta_line = match alb.release_date_short() {
                        Some(d) => format!("{} • {d}", alb.kind_label()),
                        None => alb.kind_label().to_string(),
                    };
                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("salb_{i}")))
                            .w(self.spx(164.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(search_card_pad)
                            .rounded(px(search_card_r))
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
                            .child(self.cover_img(
                                alb.cover_url(200),
                                search_card_cov,
                                search_cover_r,
                            ))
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
                                    .child(alb.artist_names()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(self.spx(11.0))
                                    .text_color(theme::text_muted())
                                    .child(meta_line),
                            ),
                    );
                }
                if self.search_tab == SearchTab::Albums && albs.has_more(self.search_page) {
                    has_more_in_tab = Some((albs.results.len(), albs.total));
                }
                let mut hdr = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Альбомы"));
                if self.search_tab == SearchTab::All && albs.total as usize > album_limit {
                    hdr = hdr.child(
                        div()
                            .id("s_more_albums")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_tab = SearchTab::Albums;
                                this.submit_search(cx);
                            }))
                            .child(format!("Все ({}) ›", albs.total)),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(hdr)
                        .child(grid),
                );
            }
            if let Some(ref pls) = sr.playlists
                && !pls.results.is_empty()
            {
                any_results = true;
                let mut grid = div().flex().flex_wrap().gap_4();
                for (i, pl) in pls.results.iter().take(playlist_limit).enumerate() {
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let rmb_key = playlist_key(owner, kind);
                    let display_title = self.item_display_name(&rmb_key, &pl.title);
                    let rmb_orig = pl.title.clone();
                    let rmb_cov = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");
                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("spl_{i}")))
                            .w(self.spx(164.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(search_card_pad)
                            .rounded(px(search_card_r))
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
                                            is_album: false,
                                            wave_seed: wave_seed.clone(),
                                            x: f32::from(ev.position.x),
                                            y: f32::from(ev.position.y),
                                        },
                                        cx,
                                    );
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(
                                    Page::Playlist {
                                        owner_uid: owner,
                                        kind,
                                    },
                                    cx,
                                );
                            }))
                            .child(self.cover_img(
                                pl.cover_url(200),
                                search_card_cov,
                                search_cover_r,
                            ))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(display_title),
                            ),
                    );
                }
                if self.search_tab == SearchTab::Playlists && pls.has_more(self.search_page) {
                    has_more_in_tab = Some((pls.results.len(), pls.total));
                }
                let mut hdr = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Плейлисты"));
                if self.search_tab == SearchTab::All && pls.total as usize > playlist_limit {
                    hdr = hdr.child(
                        div()
                            .id("s_more_playlists")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_tab = SearchTab::Playlists;
                                this.submit_search(cx);
                            }))
                            .child(format!("Все ({}) ›", pls.total)),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(hdr)
                        .child(grid),
                );
            }
            if !self.search_exhausted
                && let Some((loaded, total)) = has_more_in_tab
            {
                col = col.child(
                    div().pt_1().flex().child(
                        div()
                            .id("search_load_more_btn")
                            .px_4()
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .active(|s| s.opacity(0.78))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_more_search(cx);
                            }))
                            .child(if self.search_loading_more {
                                "Загружаю ещё...".to_string()
                            } else {
                                format!("Загрузить ещё ({loaded} из {total})")
                            }),
                    ),
                );
            }
            if !any_results {
                let q_trim = self.search_query.trim();
                let empty_msg = if q_trim.is_empty() {
                    "Ничего не найдено".to_string()
                } else {
                    format!("Ничего не найдено по запросу «{q_trim}»")
                };
                col = col.child(
                    div()
                        .py_6()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child(empty_msg),
                );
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

    fn liked_filtered_display_tracks(&self) -> Vec<Track> {
        let filtered_refs: Vec<&Track> = self
            .ui
            .liked_tracks
            .iter()
            .filter(|t| self.matches_track_filter(t, &self.likes_filter, true))
            .collect();
        if self.has_active_track_view_transform() {
            self.apply_track_sort_and_tag_filter_refs(&filtered_refs)
                .into_iter()
                .map(|(_, t)| t.clone())
                .collect()
        } else {
            filtered_refs.into_iter().cloned().collect()
        }
    }

    fn estimate_likes_header_offset_unscaled(&self, filtered_refs: &[&Track], is_lg: bool) -> f32 {
        let scale = if self.ui_scale.is_finite() {
            self.ui_scale.max(0.5)
        } else {
            1.0
        };
        let raw_cw = self.center_w();
        let cw = if raw_cw.is_finite() {
            raw_cw.max(220.0)
        } else {
            800.0
        };
        let avail_w = (cw - 48.0).max(200.0);

        let top_pad = if is_lg {
            let pad = self.liquid_glass_geometry().content_top_pad;
            if pad.is_finite() { pad.max(0.0) } else { 0.0 }
        } else {
            0.0
        };

        let est_tabs_w = 500.0 + 112.0 * scale;
        let tabs_rows = (est_tabs_w / avail_w).ceil().clamp(1.0, 4.0);
        let tabs_h = 8.0 + tabs_rows * self.s(30.0) + (tabs_rows - 1.0) * 6.0;

        let header_pad = if is_lg {
            12.0 + LgViewTokens::HERO_CARD_COVER_PAD * 4.0 + 2.0
        } else {
            40.0
        };
        let header_h = self.s(192.0) + header_pad;

        let action_w = 240.0 + self.s(380.0) + 12.0;
        let action_h = 32.0 + self.s(52.0) + if action_w > avail_w {
            self.s(36.0) + 12.0
        } else {
            0.0
        };

        let mut toolbar_h = 44.0;
        if self.ui.settings.modules.tagify {
            let mut tags: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
            let mut overflow = false;
            if !self.ui.track_tags.is_empty() {
                for tr in filtered_refs {
                    if let Some(list) = self.ui.track_tags.get(&tr.id) {
                        for tag in list {
                            let clean = tag.trim();
                            if !clean.is_empty() {
                                if !tags.contains(clean) && tags.len() >= 12 {
                                    overflow = true;
                                } else {
                                    tags.insert(clean);
                                }
                            }
                        }
                    }
                    if overflow && tags.len() >= 12 {
                        break;
                    }
                }
            }
            if let Some(ref active_tag) = self.track_tag_filter {
                let clean = active_tag.trim();
                if !clean.is_empty() {
                    tags.insert(clean);
                }
            }
            if !tags.is_empty() {
                let mut tags_w = 68.0; // "Все теги"
                for tag in &tags {
                    tags_w += (tag.chars().count() as f32 * 7.0 + 24.0).clamp(36.0, 220.0) + 6.0;
                }
                if overflow {
                    tags_w += 38.0;
                }
                let tag_avail_w = (cw - 64.0).max(200.0);
                let sort_tabs_w = 380.0;
                if sort_tabs_w + 16.0 + tags_w <= tag_avail_w {
                    toolbar_h += 4.0;
                } else {
                    let tag_rows = (tags_w / tag_avail_w).ceil().clamp(1.0, 5.0);
                    toolbar_h += 16.0 + tag_rows * 24.0 + (tag_rows - 1.0) * 6.0 + 4.0;
                }
            }
        }

        let table_header_h = 36.0;
        (top_pad + tabs_h + header_h + action_h + toolbar_h + table_header_h) / scale
    }

    pub(super) fn render_collection(&self, tab: CollectionTab, cx: &mut Context<Self>) -> impl IntoElement {
        match tab {
            CollectionTab::Likes => {
                // ZERO Vec<Track> clones on render! Filter by reference only.
                let filtered_refs: Vec<&Track> = self
                    .ui
                    .liked_tracks
                    .iter()
                    .filter(|t| self.matches_track_filter(t, &self.likes_filter, true))
                    .collect();

                let display_items = self.apply_track_sort_and_tag_filter_refs(&filtered_refs);
                let use_transformed = self.has_active_track_view_transform();
                let total_liked = self.ui.liked_tracks.len();
                let count_label = if display_items.len() != total_liked {
                    format!(
                        "{} из {} {}",
                        display_items.len(),
                        total_liked,
                        theme::plural_ru(total_liked as i64, "трека", "треков", "треков")
                    )
                } else {
                    format!(
                        "{} {}",
                        total_liked,
                        theme::plural_ru(total_liked as i64, "трек", "трека", "треков")
                    )
                };

                let is_lg = self.is_liquid_glass();
                let hero_card_r = self.lg_hero_card_radius(8.0);
                let hero_cover_r = self.lg_hero_card_cover_radius(8.0);

                // Spotify-style Big Gradient Hero Header for Liked Songs!
                let header = div()
                    .flex()
                    .items_end()
                    .gap_6()
                    .when(!is_lg, |d| d.px_6().pt_4().pb_6())
                    .when(is_lg, |d| {
                        // Derive hero card palette from the Liked Songs cover gradient
                        // (`liked_purple` -> `liked_pink`) instead of unrelated brown accent.
                        let cover_top = theme::lerp_hsla(
                            theme::bg_card(),
                            theme::liked_purple(),
                            0.36,
                        );
                        let cover_end = theme::lerp_hsla(
                            theme::bg_card(),
                            theme::liked_pink(),
                            0.20,
                        );
                        d.mx_6()
                            .mt_3()
                            .p(px(LgViewTokens::HERO_CARD_COVER_PAD * 2.0))
                            .rounded(px(hero_card_r))
                            .bg(gpui::linear_gradient(
                                135.0,
                                gpui::linear_color_stop(cover_top, 0.0),
                                gpui::linear_color_stop(cover_end, 1.0),
                            ))
                            .border_1()
                            .border_color(theme::with_alpha(theme::liked_purple(), 0.32))
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .shadow(soft_card_shadow())
                            .child(self.liked_gradient_cover(192.0, hero_cover_r)),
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
                                    .text_color(if is_lg {
                                        lg_secondary_ink()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                    .child(count_label),
                            ),
                    );

                let sec = theme::accent_secondary();
                let action_bar = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_6()
                    .py_4()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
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
                                    .child(icon(Icon::Play, self.s(22.0), theme::text_on_accent())),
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let tracks = this.liked_filtered_display_tracks();
                                        if tracks.is_empty() {
                                            return;
                                        }
                                        this.right_open = true;
                                        this.right_tab = RightTab::Queue;
                                        let c = this.core.clone();
                                        this.rt.spawn(async move {
                                            c.play_queue_smart_shuffle(
                                                tracks,
                                                Some("user:onyourwave".into()),
                                            )
                                            .await
                                        });
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::StarFilled, self.s(12.0), sec))
                                    .child("Умный шафл"),
                            )
                            .child(
                                div()
                                    .id("likes_dj_mix")
                                    .px_3p5()
                                    .h(self.spx(34.))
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
                                        let tracks = this.liked_filtered_display_tracks();
                                        if tracks.is_empty() {
                                            return;
                                        }
                                        this.right_open = true;
                                        this.right_tab = RightTab::Queue;
                                        this.show_toast("AI DJ-микс запущен — подбираю переходы...");
                                        let c = this.core.clone();
                                        this.rt
                                            .spawn(async move { c.play_queue_dj_mix(tracks, 0).await });
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Sparkles, self.s(13.0), theme::accent_gold()))
                                    .child("DJ-микс"),
                            ),
                    )
                    .child(div().w(self.spx(280.)).child(self.render_input_box(
                        "likes_filter_in",
                        ActiveField::LikesFilter,
                        &self.likes_filter,
                        "Фильтр по названию, артисту, альбому или #тегу...",
                        cx,
                    )));

                let header_offset_px =
                    self.estimate_likes_header_offset_unscaled(&filtered_refs, is_lg);
                let list = self.render_virtual_tracks_transformed(
                    &display_items,
                    TrackSource::LikedFiltered,
                    use_transformed,
                    None,
                    header_offset_px,
                    cx,
                );

                div()
                    .flex()
                    .flex_col()
                    .child(div().px_6().pt_2().child(self.render_collection_tabs(tab, cx)))
                    .child(header)
                    .child(action_bar)
                    .child(self.render_sort_tag_toolbar("likes", &filtered_refs, cx))
                    .child(list)
            }
            CollectionTab::Artists => {
                // YT Music / Spotify Circular Artist Grid!
                let card_r = self.lg_card_radius(10.0);
                let mut grid = div().flex().flex_wrap().gap_5();
                for (i, a) in self.ui.liked_artists.iter().enumerate() {
                    let aid = a.id.clone();
                    let rmb_id = a.id.clone();
                    let rmb_name = a.name.clone();
                    let rmb_cov = a.cover_url(300);
                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_art_{i}")))
                            .w(self.spx(164.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_3()
                            .rounded(px(card_r))
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2p5()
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
                    .child(self.render_collection_tabs(tab, cx))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Исполнители"),
                    )
                    .child(if self.ui.liked_artists.is_empty() {
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Пока нет любимых исполнителей. Добавляй артистов в избранное, чтобы они появились здесь.")
                    } else {
                        grid
                    })
            }
            CollectionTab::Albums => {
                let folders_row =
                    self.render_collection_folders_row("coll_alb", CollectionTab::Albums, cx);

                let mut indices: Vec<usize> = self
                    .ui
                    .liked_albums
                    .iter()
                    .enumerate()
                    .filter(|(_, alb)| {
                        let k = album_key(&alb.id);
                        self.ui.settings.item_folder_id(&k).is_none()
                    })
                    .map(|(i, _)| i)
                    .collect();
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
                let has_visible_albums = !indices.is_empty();

                let card_r = self.lg_card_radius(8.0);
                let cover_r = self.lg_card_cover_radius(6.0);
                let (card_pad_u, card_cov) = self.card_pad_and_cover(176.0);
                let card_pad = self.spx(card_pad_u);

                let mut grid = div().flex().flex_wrap().gap_5();
                for i in indices {
                    let alb = &self.ui.liked_albums[i];
                    let aid = alb.id.clone();
                    let yt_tag: Option<&'static str> =
                        (!self.is_youtube_only() && aid.starts_with("yt:")).then_some("YT");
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
                            .p(card_pad)
                            .rounded(px(card_r))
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
                                    .child(self.cover_img(alb.cover_url(200), card_cov, cover_r))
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
                                    })
                                    .when_some(yt_tag, |d, tag| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_1p5()
                                                .left_1p5()
                                                .child(self.render_source_pill(
                                                    tag,
                                                    tag == "YT",
                                                    false,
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
                    .child(self.render_collection_tabs(tab, cx))
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Альбомы"))
                    .child(folders_row)
                    .child(if self.ui.liked_albums.is_empty() {
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Пока нет сохранённых альбомов. Отмечай любимые альбомы, чтобы быстро возвращаться к ним.")
                    } else if !has_visible_albums {
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Все альбомы разложены по папкам выше.")
                    } else {
                        grid
                    })
            }
            CollectionTab::Playlists => {
                let folders_row =
                    self.render_collection_folders_row("coll_pl", CollectionTab::Playlists, cx);

                let mut indices: Vec<usize> = self
                    .ui
                    .playlists
                    .iter()
                    .enumerate()
                    .filter(|(_, pl)| {
                        let k = playlist_key(pl.owner_uid(), pl.kind);
                        self.ui.settings.item_folder_id(&k).is_none()
                    })
                    .map(|(i, _)| i)
                    .collect();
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
                let has_visible_playlists = !indices.is_empty();

                let card_r = self.lg_card_radius(8.0);
                let cover_r = self.lg_card_cover_radius(6.0);
                let (card_pad_u, card_cov) = self.card_pad_and_cover(176.0);
                let card_pad = self.spx(card_pad_u);

                let mut grid = div().flex().flex_wrap().gap_5();
                for i in indices {
                    let pl = &self.ui.playlists[i];
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let is_hybrid_or_yt = owner == 0 || pl.is_hybrid_or_youtube();
                    let has_ym_tracks = pl.tracks.iter().any(|e| !e.id.starts_with("yt:"));
                    let has_yt_tracks = pl.tracks.iter().any(|e| e.id.starts_with("yt:"));
                    let yt_tag = if is_hybrid_or_yt {
                        if has_ym_tracks && has_yt_tracks {
                            Some("Гибрид")
                        } else if !self.is_youtube_only() {
                            Some("YT")
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let key = playlist_key(owner, kind);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &pl.title);
                    let subtitle = if owner == 0 && pl.track_count == 0 {
                        "YouTube Music".to_string()
                    } else {
                        match yt_tag {
                            Some("Гибрид") => format!(
                                "{} {} · YM + YT",
                                pl.track_count,
                                theme::plural_ru(pl.track_count as i64, "трек", "трека", "треков")
                            ),
                            Some(_) => format!(
                                "{} {} · YouTube Music",
                                pl.track_count,
                                theme::plural_ru(pl.track_count as i64, "трек", "трека", "треков")
                            ),
                            None => format!(
                                "{} {}",
                                pl.track_count,
                                theme::plural_ru(pl.track_count as i64, "трек", "трека", "треков")
                            ),
                        }
                    };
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
                            .p(card_pad)
                            .rounded(px(card_r))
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
                                    .child(self.cover_img(pl.cover_url(200), card_cov, cover_r))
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
                                    })
                                    .when_some(yt_tag, |d, tag| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_1p5()
                                                .left_1p5()
                                                .child(self.render_source_pill(
                                                    tag,
                                                    tag == "YT",
                                                    false,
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
                    .child(self.render_collection_tabs(tab, cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Плейлисты"))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .when(self.is_yt_ui_enabled(), |d| {
                                        d.child(
                                            div()
                                                .id("coll_import_yt_pl_btn")
                                                .px_3p5()
                                                .h(self.spx(34.))
                                                .rounded_full()
                                                .bg(theme::bg_chip())
                                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                                .active(|s| s.opacity(0.8))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.focus_handle.focus(window, cx);
                                                    this.open_yt_playlist_import(cx);
                                                }))
                                                .child(icon(Icon::Link, self.s(13.0), theme::danger_red()))
                                                .child("Импорт из YT Music"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("coll_new_pl_btn")
                                            .px_3p5()
                                            .h(self.spx(34.))
                                            .rounded_full()
                                            .bg(theme::accent_gold())
                                            .hover(|s| s.bg(theme::accent_gold_hover()))
                                            .active(|s| s.opacity(0.8))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_on_accent())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.creating_playlist = !this.creating_playlist;
                                                if this.creating_playlist {
                                                    this.focus_handle.focus(window, cx);
                                                    this.active_field = ActiveField::NewPlaylist;
                                                } else {
                                                    this.new_playlist_name.clear();
                                                    if this.active_field == ActiveField::NewPlaylist
                                                    {
                                                        this.active_field = ActiveField::None;
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child(icon(
                                                Icon::Plus,
                                                self.s(14.0),
                                                theme::text_on_accent(),
                                            ))
                                            .child("Новый плейлист"),
                                    ),
                            ),
                    )
                    .when(self.creating_playlist, |d| {
                        let new_pl_r = self.lg_card_radius(10.0);
                        d.child(
                            div()
                                .p_3()
                                .rounded(px(new_pl_r))
                                .bg(theme::bg_card())
                                .border_1()
                                .border_color(theme::hairline())
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w(self.spx(220.)).child(
                                    self.render_input_box(
                                        "coll_new_pl_input",
                                        ActiveField::NewPlaylist,
                                        &self.new_playlist_name,
                                        "Название нового плейлиста...",
                                        cx,
                                    ),
                                ))
                                .child(
                                    div()
                                        .id("coll_new_pl_submit")
                                        .px_4()
                                        .h(self.spx(36.))
                                        .rounded_full()
                                        .bg(theme::accent_gold())
                                        .hover(|s| s.bg(theme::accent_gold_hover()))
                                        .active(|s| s.opacity(0.8))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let name = this.new_playlist_name.trim().to_string();
                                            if name.is_empty() {
                                                this.show_toast("Введи название плейлиста");
                                            } else {
                                                this.creating_playlist = false;
                                                this.new_playlist_name.clear();
                                                this.active_field = ActiveField::None;
                                                let c = this.core.clone();
                                                this.rt.spawn(async move {
                                                    c.create_playlist(name).await;
                                                });
                                            }
                                            cx.notify();
                                        }))
                                        .child("Создать"),
                                )
                                .child(
                                    div()
                                        .id("coll_new_pl_cancel")
                                        .px_3()
                                        .h(self.spx(36.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_secondary())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.creating_playlist = false;
                                            this.new_playlist_name.clear();
                                            if this.active_field == ActiveField::NewPlaylist {
                                                this.active_field = ActiveField::None;
                                            }
                                            cx.notify();
                                        }))
                                        .child("Отмена"),
                                ),
                        )
                    })
                    .child(folders_row)
                    .child(if self.ui.playlists.is_empty() {
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Нажми «+ Новый плейлист» выше, чтобы собрать свою подборку.")
                    } else if !has_visible_playlists {
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Все плейлисты разложены по папкам выше.")
                    } else {
                        grid
                    })
            }
            CollectionTab::History => {
                let body = if self.ui.history_tracks.is_empty() {
                    div()
                        .py_4()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("История прослушиваний пока пуста. Включи любой трек, и он появится здесь.")
                } else {
                    let mut list = div().flex().flex_col().child(self.render_table_header());
                    for (i, tr) in self.ui.history_tracks.iter().enumerate() {
                        list =
                            list.child(self.render_track_row(tr, i, TrackSource::History, None, cx));
                    }
                    list
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(self.render_collection_tabs(tab, cx))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Недавно прослушано"),
                    )
                    .child(body)
            }
            CollectionTab::Offline => {
                let total_bytes: u64 = self
                    .ui
                    .offline_tracks
                    .iter()
                    .fold(0u64, |acc, (_, sz)| acc.saturating_add(*sz));
                let total_mb = total_bytes as f64 / (1024.0 * 1024.0);
                let total_n = self.ui.offline_tracks.len();
                let filtered: Vec<(&Track, u64)> = self
                    .ui
                    .offline_tracks
                    .iter()
                    .filter(|(t, _)| self.matches_track_filter(t, &self.offline_filter, false))
                    .map(|(t, sz)| (t, *sz))
                    .collect();
                let filtered_bytes: u64 = filtered
                    .iter()
                    .fold(0u64, |acc, (_, sz)| acc.saturating_add(*sz));
                let filtered_mb = filtered_bytes as f64 / (1024.0 * 1024.0);
                let subtitle = if filtered.len() != total_n {
                    format!(
                        "{} из {} {} • {filtered_mb:.1} из {total_mb:.1} МБ",
                        filtered.len(),
                        total_n,
                        theme::plural_ru(total_n as i64, "трека", "треков", "треков")
                    )
                } else {
                    format!(
                        "{} {} • {total_mb:.1} МБ",
                        total_n,
                        theme::plural_ru(total_n as i64, "трек", "трека", "треков")
                    )
                };

                let action_bar = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .id("off_play_all")
                                    .size(self.spx(46.))
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_source(TrackSource::Offline, 0, false, cx);
                                    }))
                                    .child(icon(Icon::Play, self.s(20.0), theme::text_on_accent())),
                            )
                            .child(
                                div()
                                    .id("off_shuf_btn")
                                    .p_2()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_source(TrackSource::Offline, 0, true, cx);
                                    }))
                                    .child(icon(Icon::Shuffle, self.s(19.0), theme::text_secondary())),
                            )
                            .when(!self.ui.offline_tracks.is_empty(), |d| {
                                let confirming = self.confirm_clear_offline;
                                d.child(
                                    div()
                                        .id("off_clear_all")
                                        .px_3p5()
                                        .h(self.spx(34.))
                                        .rounded_full()
                                        .bg(if confirming {
                                            theme::danger_red()
                                        } else {
                                            rgba(0xff4d4f18).into()
                                        })
                                        .hover(move |s| {
                                            s.bg(if confirming {
                                                theme::danger_red()
                                            } else {
                                                rgba(0xff4d4f2c).into()
                                            })
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_weight(if confirming {
                                            FontWeight::BOLD
                                        } else {
                                            FontWeight::SEMIBOLD
                                        })
                                        .text_color(if confirming {
                                            theme::white()
                                        } else {
                                            theme::danger_red()
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.confirm_clear_offline {
                                                this.confirm_clear_offline = false;
                                                let c = this.core.clone();
                                                this.rt.spawn(async move {
                                                    c.clear_all_offline_tracks().await;
                                                });
                                            } else {
                                                this.confirm_clear_offline = true;
                                                this.show_toast(
                                                    "Нажми ещё раз, чтобы очистить все офлайн-треки",
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon(
                                            Icon::Trash,
                                            self.s(13.0),
                                            if confirming {
                                                theme::white()
                                            } else {
                                                theme::danger_red()
                                            },
                                        ))
                                        .child(if confirming {
                                            "Точно очистить?"
                                        } else {
                                            "Очистить офлайн"
                                        }),
                                )
                            }),
                    )
                    .child(div().w(self.spx(260.)).child(self.render_input_box(
                        "off_filter_in",
                        ActiveField::OfflineFilter,
                        &self.offline_filter,
                        "Фильтр офлайн-треков...",
                        cx,
                    )));

                let mut list = div().flex().flex_col().gap_1();
                if self.ui.offline_tracks.is_empty() {
                    list = list.child(
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Пока нет скачанных треков. Открой меню ⋯ у любого трека или нажми ↓ в альбоме."),
                    );
                } else if filtered.is_empty() {
                    list = list.child(
                        div()
                            .py_4()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Ничего не найдено по фильтру"),
                    );
                } else {
                    list = list.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(self.render_table_header()))
                            .child(div().w(self.spx(96.)).flex_shrink_0()),
                    );
                    for (i, (tr, sz)) in filtered.into_iter().enumerate() {
                        let mb = sz as f64 / (1024.0 * 1024.0);
                        let tid = tr.id.clone();
                        list = list.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(self.render_track_row(tr, i, TrackSource::Offline, None, cx)),
                                )
                                .child(
                                    div()
                                        .w(self.spx(56.))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .when(self.is_liquid_glass(), |d| {
                                            d.font_features(lg_tabular_nums())
                                        })
                                        .child(format!("{mb:.1} МБ")),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("off_del_{i}")))
                                        .flex_shrink_0()
                                        .p_2()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.core.remove_offline_track(&tid);
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Close, self.s(14.0), theme::danger_red())),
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if this.confirm_clear_offline {
                                this.confirm_clear_offline = false;
                                cx.notify();
                            }
                        }),
                    )
                    .child(self.render_collection_tabs(tab, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Офлайн-треки"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_secondary())
                                    .child(subtitle),
                            ),
                    )
                    .child(action_bar)
                    .child(list)
            }
        }
    }

}
