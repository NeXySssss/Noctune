use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::eq_bars;
use gpui::{
    div, prelude::*, px, rgb, rgba,
    Context, FontWeight, MouseButton, Pixels,
    Point, SharedString,
};

impl NoctuneApp {
    pub(super) fn set_sidebar_collapsed(&mut self, collapsed: bool) {
        self.sidebar_collapsed = collapsed;
        self.ui.settings.desktop_sidebar_collapsed = collapsed;
        self.core.mutate_settings(|settings| settings.desktop_sidebar_collapsed = collapsed);
    }

    pub(super) fn sidebar_content_alpha(&self) -> f32 {
        theme::smoothstep((self.sidebar_collapse - 0.5).abs() * 2.0)
    }

    // ─────────────────────────── Left Sidebar (Spotify 2-Island) ───────────────────────────

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = self.sidebar_collapse >= 0.5;
        let (sb_w, _, _) = self.effective_pane_widths();
        let toggle = div().id("sidebar_toggle").size(self.spx(28.0))
            .rounded_full().cursor_pointer().flex().items_center().justify_center()
            .bg(theme::bg_row_active()).hover(|s| s.bg(theme::bg_row_hover()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_sidebar_collapsed(!this.sidebar_collapsed);
                cx.notify();
            }))
            .child(icon(if compact { Icon::Forward } else { Icon::Back },
                self.s(14.0), theme::text_primary()));
        let header = div().w_full().flex().items_center()
            .when(compact, |d| d.justify_center())
            .when(!compact, |d| d.justify_end().pr_2())
            .child(toggle);
        let shell = div().w(px(sb_w)).flex_shrink_0().h_full().overflow_hidden()
            .flex().flex_col().gap_2().child(header);
        if compact {
            let rail_item = |id: &'static str, glyph: Icon, page: Page, cx: &mut Context<Self>| {
                let active = self.page == page;
                div()
                    .id(id)
                    .size(self.spx(42.0))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(active, |d| d.bg(theme::bg_row_active()))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let is_search = page == Page::Search;
                        this.navigate(page.clone(), cx);
                        if is_search {
                            this.active_field = ActiveField::Search;
                            this.input_select_all = !this.search_query.is_empty();
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }
                    }))
                    .child(icon(
                        glyph,
                        self.s(19.),
                        if active {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
            };
            let rail = div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .opacity(self.sidebar_content_alpha())
                .child(rail_item("rail_home", Icon::Home, Page::Home, cx))
                .child(rail_item("rail_search", Icon::Search, Page::Search, cx))
                .child(rail_item("rail_wave", Icon::Wave, Page::Wave, cx))
                .child(rail_item("rail_ai", Icon::Sliders, Page::AiPlaylist, cx))
                .child(rail_item("rail_modules", Icon::Star, Page::Modules, cx))
                .when(self.ui.settings.modules.listening_stats, |d| {
                    d.child(rail_item("rail_stats", Icon::ChartBar, Page::Stats, cx))
                })
                .child(rail_item(
                    "rail_library",
                    Icon::Library,
                    Page::Collection(CollectionTab::Playlists),
                    cx,
                ));
            return shell.child(rail);
        }
        let nav_item = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        target: Page,
                        active: bool,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .h(px(40.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(active, |d| d.bg(theme::bg_row_active()))
                .hover(|s| s.bg(theme::bg_row_hover()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let is_search = target == Page::Search;
                    this.navigate(target.clone(), cx);
                    if is_search {
                        this.active_field = ActiveField::Search;
                        this.input_select_all = !this.search_query.is_empty();
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    }
                }))
                .child(icon(
                    ic,
                    19.0,
                    if active {
                        theme::white()
                    } else {
                        theme::text_secondary()
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            theme::white()
                        } else {
                            theme::text_secondary()
                        })
                        .child(label),
                )
        };

        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let default_wave_playing = self.is_default_wave_active() && self.ui.is_playing;
        let top_island = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(px(10.))
            .bg(theme::bg_island())
            .child(nav_item(
                "nav_home",
                Icon::Home,
                "Главная",
                Page::Home,
                self.page == Page::Home,
                cx,
            ))
            .child(nav_item(
                "nav_search",
                Icon::Search,
                "Поиск",
                Page::Search,
                self.page == Page::Search,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("nav_wave")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .h(px(40.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(self.page == Page::Wave, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                            .child(if wave_playing {
                                div()
                                    .w(px(19.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(eq_bars(true, theme::accent_gold(), 15.0))
                            } else {
                                div().flex_shrink_0().child(icon(
                                    Icon::Wave,
                                    19.0,
                                    if self.ui.wave_active || self.page == Page::Wave {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    },
                                ))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if self.ui.wave_active || self.page == Page::Wave {
                                        theme::white()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(self.wave_label()),
                            ),
                    )
                    .child(
                        div()
                            .id("nav_wave_play")
                            .size(px(30.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                            .child(icon(
                                if default_wave_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                },
                                13.0,
                                theme::text_on_accent(),
                            )),
                    ),
            )
            .child(nav_item(
                "nav_ai_playlist",
                Icon::Sliders,
                "AI-плейлист",
                Page::AiPlaylist,
                self.page == Page::AiPlaylist,
                cx,
            ))
            .child(nav_item(
                "nav_modules",
                Icon::Star,
                "Модули",
                Page::Modules,
                self.page == Page::Modules,
                cx,
            ))
            .when(self.ui.settings.modules.listening_stats, |d| {
                d.child(nav_item(
                    "nav_stats",
                    Icon::ChartBar,
                    "Статистика",
                    Page::Stats,
                    self.page == Page::Stats,
                    cx,
                ))
            });

        let lib_island = self.render_library_panel(false, cx);

        let snow = self.snow_visible;
        shell
            .child(
                div()
                    .relative()
                    .opacity(self.sidebar_content_alpha())
                    .w_full()
                    .child(top_island)
                    .when(snow, |d| d.child(crate::snow::render_snow_cap(37, 8.0, 10.0))),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .opacity(self.sidebar_content_alpha())
                    .child(lib_island)
                    .when(snow, |d| d.child(crate::snow::render_snow_cap(53, 8.5, 10.0))),
            )
    }

    pub(super) fn render_library_panel(
        &self,
        embedded_in_hub: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // Library island (Spotify style: pinned Liked Songs + real covers!)
        let filter_pill = |id: &'static str, label: &'static str, f: SidebarFilter, cx: &mut Context<Self>| {
            let active = self.sidebar_filter == f;
            div()
                .id(id)
                .when(embedded_in_hub, |d| {
                    d.flex_1().min_w_0().px_1().h(self.spx(26.)).rounded(px(7.))
                })
                .when(!embedded_in_hub, |d| d.px_3().py_1().rounded_full())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if active {
                    theme::white()
                } else if embedded_in_hub {
                    rgba(0x00000000).into()
                } else {
                    theme::bg_chip()
                })
                .text_color(if active {
                    theme::text_dark()
                } else if embedded_in_hub {
                    theme::text_secondary()
                } else {
                    theme::text_primary()
                })
                .hover(|s| {
                    s.bg(if active {
                        theme::white()
                    } else if embedded_in_hub {
                        rgba(0xffffff0c).into()
                    } else {
                        theme::bg_chip_hover()
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sidebar_filter = f;
                    match f {
                        SidebarFilter::Albums => {
                            let albs = this.ui.liked_albums.clone();
                            for a in albs.iter().take(24) {
                                this.request_cover(a.cover_url(100));
                            }
                        }
                        SidebarFilter::Artists => {
                            let arts = this.ui.liked_artists.clone();
                            for a in arts.iter().take(24) {
                                this.request_cover(a.cover_url(100));
                            }
                        }
                        SidebarFilter::Playlists => {}
                    }
                    cx.notify();
                }))
                .child(div().min_w_0().max_w_full().truncate().child(label))
        };

        let mut lib_list = div()
            .w_full()
            .min_h_full()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if this.sidebar_scroll.on_wheel(ev) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_1()
            .pr_1();

        let likes_active = self.page == Page::Collection(CollectionTab::Likes);
        let off_active = self.page == Page::Collection(CollectionTab::Offline);
        if embedded_in_hub {
            // Mobile Hub: compact side-by-side pinned Liked + Offline pair
            lib_list = lib_list.child(
                div()
                    .w_full()
                    .pb_1()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("lib_likes_row")
                            .flex_1()
                            .min_w_0()
                            .p_2()
                            .rounded(px(10.))
                            .bg(if likes_active {
                                theme::bg_card_hover()
                            } else {
                                theme::bg_card()
                            })
                            .border_1()
                            .border_color(if likes_active {
                                theme::with_alpha(theme::accent_gold(), 0.42)
                            } else {
                                theme::hairline()
                            })
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Collection(CollectionTab::Likes), cx);
                            }))
                            .child(self.liked_gradient_cover(32.0, 7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .child("Мне нравится"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .text_color(theme::text_secondary())
                                            .child(format!("{} треков", self.ui.liked_tracks.len())),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("lib_offline_row")
                            .flex_1()
                            .min_w_0()
                            .p_2()
                            .rounded(px(10.))
                            .bg(if off_active {
                                theme::bg_card_hover()
                            } else {
                                theme::bg_card()
                            })
                            .border_1()
                            .border_color(if off_active {
                                theme::with_alpha(theme::badge_green(), 0.42)
                            } else {
                                theme::hairline()
                            })
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Collection(CollectionTab::Offline), cx);
                            }))
                            .child(
                                div()
                                    .size(self.spx(32.))
                                    .flex_shrink_0()
                                    .rounded(self.spx(7.))
                                    .bg(rgb(0x163826))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Offline, self.s(15.0), theme::badge_green())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .child("Офлайн"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .text_color(theme::text_secondary())
                                            .child(format!("{} треков", self.ui.offline_tracks.len())),
                                    ),
                            ),
                    ),
            );
        } else {
            // Classic / RightPlayer sidebar: full-row pinned cards
            lib_list = lib_list.child(
                div()
                    .id("lib_likes_row")
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(likes_active, |d| d.bg(theme::bg_row_active()))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Collection(CollectionTab::Likes), cx);
                    }))
                    .child(self.liked_gradient_cover(46.0, 7.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if likes_active {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .child("Мне нравится"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("Плейлист • {} треков", self.ui.liked_tracks.len())),
                            ),
                    ),
            );

            lib_list = lib_list.child(
                div()
                    .id("lib_offline_row")
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(off_active, |d| d.bg(theme::bg_row_active()))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Collection(CollectionTab::Offline), cx);
                    }))
                    .child(
                        div()
                            .size(self.spx(46.))
                            .flex_shrink_0()
                            .rounded(self.spx(7.))
                            .bg(rgb(0x163826))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Offline, self.s(20.0), theme::badge_green())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if off_active {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .child("Офлайн"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("Скачано • {}", self.ui.offline_tracks.len())),
                            ),
                    ),
            );
        }

        let (sb_w_raw, _, rp_w_raw) = self.effective_pane_widths();
        let pop_x = if embedded_in_hub {
            (self.viewport_w - rp_w_raw - self.s(300.0) - 24.0).max(12.0)
        } else {
            sb_w_raw + 16.0
        };

        let gap_px = 4.0f32;
        let item_row_h = (self.s(46.0) + 16.0).max(52.0);
        let stride_h = item_row_h + gap_px;
        let pinned_h = if embedded_in_hub {
            self.s(32.0) + 22.0 + gap_px
        } else {
            2.0 * (self.s(46.0) + 16.0 + gap_px)
        };
        let show_folders = matches!(
            self.sidebar_filter,
            SidebarFilter::Playlists | SidebarFilter::Albums
        ) && !self.ui.settings.folders.is_empty();
        let folders_h = if show_folders {
            self.ui.settings.folders.len() as f32 * (self.s(46.0) + 18.0 + gap_px)
        } else {
            0.0
        };
        let header_offset_px = pinned_h + folders_h;
        let raw_scroll_y = (-f32::from(self.sidebar_scroll.offset().y)).max(0.0);
        let scroll_y = if raw_scroll_y.is_finite() {
            raw_scroll_y
        } else {
            0.0
        };
        let measured_vp = f32::from(self.sidebar_scroll.bounds().size.height);
        let vp_h = if measured_vp.is_finite() && measured_vp > 0.0 {
            measured_vp
        } else {
            self.viewport_h.max(900.0)
        };
        let list_scroll = (scroll_y - header_offset_px).max(0.0);
        let overscan = 4usize;
        let virtual_range = |total: usize| -> (usize, usize, f32, f32) {
            let start = ((list_scroll / stride_h).floor() as usize)
                .saturating_sub(overscan)
                .min(total);
            let visible_count = ((vp_h / stride_h).ceil() as usize) + overscan * 2 + 1;
            let end = start.saturating_add(visible_count).min(total);
            let top_pad = if start > 0 {
                (start as f32 * stride_h - gap_px).max(0.0)
            } else {
                0.0
            };
            let bot_count = total.saturating_sub(end);
            let bot_pad = if bot_count > 0 {
                (bot_count as f32 * stride_h - gap_px).max(0.0)
            } else {
                0.0
            };
            (start, end, top_pad, bot_pad)
        };

        // Folders (visible in Playlists & Albums views; click opens floating popover, drop moves item in!)
        if show_folders {
            let valid_keys: std::collections::HashSet<String> = self
                .ui
                .playlists
                .iter()
                .map(|pl| playlist_key(pl.owner_uid(), pl.kind))
                .chain(self.ui.liked_albums.iter().map(|alb| album_key(&alb.id)))
                .collect();
            for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                let fid = folder.id.clone();
                let fid_click = fid.clone();
                let fid_rmb = fid.clone();
                let fid_drop = fid.clone();
                let fname = folder.name.clone();
                let fname_drop = fname.clone();
                let item_count = folder
                    .items
                    .iter()
                    .filter(|k| valid_keys.contains(k.as_str()))
                    .count();
                let is_open = self
                    .folder_popover
                    .as_ref()
                    .map(|p| p.folder_id == fid)
                    .unwrap_or(false);

                lib_list = lib_list.child(
                    div()
                        .id(SharedString::from(format!("sb_folder_{fi}")))
                        .flex()
                        .items_center()
                        .gap_3()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if is_open {
                            theme::accent_gold()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .bg(if is_open {
                            theme::with_alpha(theme::accent_gold(), 0.10)
                        } else {
                            rgba(0x00000000).into()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .drag_over::<DragLibraryItem>(|style, _, _, _| {
                            style
                                .bg(theme::with_alpha(theme::accent_gold(), 0.18))
                                .border_1()
                                .border_color(theme::accent_gold())
                        })
                        .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                            let key = dragged.key.clone();
                            let fid_m = fid_drop.clone();
                            this.core.mutate_settings(|s| {
                                s.move_item_to_folder(&key, &fid_m);
                            });
                            this.show_toast(format!(
                                "«{}» → папка «{}»",
                                dragged.title, fname_drop
                            ));
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                let already = this
                                    .folder_popover
                                    .as_ref()
                                    .map(|p| p.folder_id == fid_click)
                                    .unwrap_or(false);
                                this.close_all_popovers();
                                if !already {
                                    this.folder_scroll.reset();
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: pop_x,
                                        y: f32::from(ev.position.y) - 24.0,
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
                        .child(
                            div()
                                .size(self.spx(46.))
                                .flex_shrink_0()
                                .rounded(px(7.))
                                .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                                .border_1()
                                .border_color(theme::with_alpha(theme::accent_gold(), 0.24))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Folder, self.s(20.0), theme::accent_gold())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_open {
                                            theme::accent_gold()
                                        } else {
                                            theme::white()
                                        })
                                        .child(fname),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(format!("Папка • {item_count}")),
                                ),
                        )
                        .child(icon(Icon::Forward, self.s(13.0), theme::text_muted())),
                );
            }
        }

        match self.sidebar_filter {
            SidebarFilter::Playlists => {
                // Sort pinned playlists first (in pin order), skipping items tucked inside a folder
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

                let (start, end, top_pad, bot_pad) = virtual_range(indices.len());
                if top_pad > 0.5 {
                    lib_list = lib_list.child(div().h(px(top_pad)).flex_shrink_0());
                }
                for &i in indices.iter().take(end).skip(start) {
                    let pl = &self.ui.playlists[i];
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let key = playlist_key(owner, kind);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &pl.title);
                    let subtitle = if owner == 0 && pl.track_count == 0 {
                        "YouTube Music".to_string()
                    } else {
                        format!("Плейлист • {}", pl.track_count)
                    };
                    let active = matches!(
                        self.page,
                        Page::Playlist { owner_uid, kind: k } if owner_uid == owner && k == kind
                    );
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = pl.title.clone();
                    let rmb_cover = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_pl_{i}")))
                            .h(px(item_row_h))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_all_popovers();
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
                            .child(self.cover_img(pl.cover_url(100), 46.0, 7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(display_title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(subtitle),
                                    ),
                            )
                            .when(pinned, |d| {
                                d.child(icon(Icon::Pin, self.s(13.0), theme::accent_gold()))
                            }),
                    );
                }
                if bot_pad > 0.5 {
                    lib_list = lib_list.child(div().h(px(bot_pad)).flex_shrink_0());
                }
            }
            SidebarFilter::Albums => {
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
                    let alb = &self.ui.liked_albums[i];
                    let k = album_key(&alb.id);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                let (start, end, top_pad, bot_pad) = virtual_range(indices.len());
                if top_pad > 0.5 {
                    lib_list = lib_list.child(div().h(px(top_pad)).flex_shrink_0());
                }
                for &i in indices.iter().take(end).skip(start) {
                    let alb = &self.ui.liked_albums[i];
                    let aid = alb.id.clone();
                    let key = album_key(&aid);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &alb.title);
                    let subtitle = alb.artist_names();
                    let active = matches!(&self.page, Page::Album(id) if id == &aid);
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = alb.title.clone();
                    let rmb_cover = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_alb_{i}")))
                            .h(px(item_row_h))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_all_popovers();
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
                            .child(self.cover_img(alb.cover_url(100), 46.0, 7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(display_title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(subtitle),
                                    ),
                            )
                            .when(pinned, |d| {
                                d.child(icon(Icon::Pin, self.s(13.0), theme::accent_gold()))
                            }),
                    );
                }
                if bot_pad > 0.5 {
                    lib_list = lib_list.child(div().h(px(bot_pad)).flex_shrink_0());
                }
            }
            SidebarFilter::Artists => {
                let (start, end, top_pad, bot_pad) = virtual_range(self.ui.liked_artists.len());
                if top_pad > 0.5 {
                    lib_list = lib_list.child(div().h(px(top_pad)).flex_shrink_0());
                }
                for (i, a) in self.ui.liked_artists.iter().enumerate().take(end).skip(start) {
                    let aid = a.id.clone();
                    let active = matches!(&self.page, Page::Artist(id) if id == &aid);
                    let rmb_id = a.id.clone();
                    let rmb_name = a.name.clone();
                    let rmb_cov = a.cover_url(300);
                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_art_{i}")))
                            .h(px(item_row_h))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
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
                                this.close_all_popovers();
                                this.navigate(Page::Artist(aid.clone()), cx);
                            }))
                            .child(self.cover_img(a.cover_url(100), 46.0, 23.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(a.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child("Исполнитель"),
                                    ),
                            ),
                    );
                }
                if bot_pad > 0.5 {
                    lib_list = lib_list.child(div().h(px(bot_pad)).flex_shrink_0());
                }
            }
        }

        let filter_row = if embedded_in_hub {
            div().px_2().child(
                div()
                    .w_full()
                    .p(px(3.))
                    .rounded(px(9.))
                    .bg(theme::bg_recessed())
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(filter_pill("sf_pl", "Плейлисты", SidebarFilter::Playlists, cx))
                    .child(filter_pill("sf_alb", "Альбомы", SidebarFilter::Albums, cx))
                    .child(filter_pill("sf_art", "Артисты", SidebarFilter::Artists, cx)),
            )
        } else {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .px_2()
                .child(filter_pill("sf_pl", "Плейлисты", SidebarFilter::Playlists, cx))
                .child(filter_pill("sf_alb", "Альбомы", SidebarFilter::Albums, cx))
                .child(filter_pill("sf_art", "Артисты", SidebarFilter::Artists, cx))
        };

        let mut lib_island = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .when(embedded_in_hub, |d| d.px_2().pt_3().pb_1())
            .when(!embedded_in_hub, |d| {
                d.p_2().rounded(px(10.)).bg(theme::bg_island())
            })
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .pt_1()
                    .child(
                        div()
                            .id("lib_header_btn")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Collection(CollectionTab::Playlists), cx);
                            }))
                            .when(!embedded_in_hub, |d| {
                                d.child(icon(Icon::Library, 18.0, theme::text_secondary()))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .when(embedded_in_hub, |d| {
                                        d.text_base().text_color(theme::white())
                                    })
                                    .when(!embedded_in_hub, |d| {
                                        d.text_sm().text_color(theme::text_secondary())
                                    })
                                    .font_weight(FontWeight::BOLD)
                                    .child("Медиатека"),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(self.is_yt_ui_enabled(), |d| {
                                d.child(
                                    div()
                                        .id("btn_yt_import_classic_sb")
                                        .px_2()
                                        .h(px(22.))
                                        .rounded_full()
                                        .bg(theme::with_alpha(theme::danger_red(), 0.20))
                                        .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.34)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_yt_playlist_import(cx);
                                        }))
                                        .child("+ YT"),
                                )
                            })
                            .child(
                                div()
                                    .id("btn_albums_sb")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate(Page::Collection(CollectionTab::Albums), cx);
                                    }))
                                    .child(icon(Icon::Disc, 15.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("btn_history_sb")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate(Page::Collection(CollectionTab::History), cx);
                                    }))
                                    .child(icon(Icon::History, 15.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("btn_new_folder")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_input_modal(
                                            InputModal::CreateFolder { initial_item: None },
                                            String::new(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::FolderPlus, 15.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("btn_new_pl")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.creating_playlist = !this.creating_playlist;
                                        if this.creating_playlist {
                                            this.focus_handle.focus(window, cx);
                                            this.active_field = ActiveField::NewPlaylist;
                                        } else {
                                            this.active_field = ActiveField::None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Plus, 16.0, theme::text_secondary())),
                            ),
                    ),
            )
            .child(filter_row);

        if self.creating_playlist {
            let can_create = !self.new_playlist_name.trim().is_empty();
            lib_island = lib_island.child(
                div()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.render_input_box(
                                "new_pl_input",
                                ActiveField::NewPlaylist,
                                &self.new_playlist_name,
                                "Название плейлиста...",
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("btn_new_pl_submit")
                            .flex_shrink_0()
                            .h(self.spx(36.))
                            .px_3()
                            .rounded_full()
                            .bg(if can_create {
                                theme::accent_gold()
                            } else {
                                theme::bg_chip()
                            })
                            .hover(move |s| {
                                if can_create {
                                    s.bg(theme::accent_gold_hover())
                                } else {
                                    s.bg(theme::bg_chip_hover())
                                }
                            })
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if can_create {
                                theme::text_on_accent()
                            } else {
                                theme::text_muted()
                            })
                            .whitespace_nowrap()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let name = this.new_playlist_name.trim().to_string();
                                if name.is_empty() {
                                    this.focus_handle.focus(window, cx);
                                    this.active_field = ActiveField::NewPlaylist;
                                    this.show_toast("Введи название плейлиста");
                                    cx.notify();
                                    return;
                                }
                                this.creating_playlist = false;
                                this.new_playlist_name.clear();
                                this.active_field = ActiveField::None;
                                this.input_select_all = false;
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.create_playlist(name).await });
                                cx.notify();
                            }))
                            .child("Создать"),
                    ),
            );
        }

        lib_island.child(
            div()
                .id("sidebar_lib_scroll")
                .track_scroll(&self.sidebar_scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(lib_list),
        )
    }

    // ─────────────────────────── Top Bar inside Center Island ───────────────────────────

    pub(super) fn render_center_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_mobile_hub = self.layout_mode() == noctune_cache::LayoutMode::MobileHub;
        let narrow_top = self.center_w() < self.s(480.0);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_5()
            .h(self.spx(60.))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("nav_back")
                            .flex_shrink_0()
                            .size(self.spx(32.))
                            .rounded_full()
                            .bg(rgba(0x00000080))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!self.back_stack.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x000000cc)))
                                    .active(|s| s.opacity(0.72))
                                    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                            })
                            .child(icon(
                                Icon::Back,
                                self.s(16.0),
                                if self.back_stack.is_empty() {
                                    theme::text_muted()
                                } else {
                                    theme::white()
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("nav_forward")
                            .flex_shrink_0()
                            .size(self.spx(32.))
                            .rounded_full()
                            .bg(rgba(0x00000080))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!self.forward_stack.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x000000cc)))
                                    .active(|s| s.opacity(0.72))
                                    .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
                            })
                            .child(icon(
                                Icon::Forward,
                                self.s(16.0),
                                if self.forward_stack.is_empty() {
                                    theme::text_muted()
                                } else {
                                    theme::white()
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(self.spx(340.))
                            .child(self.render_input_box(
                                "top_search",
                                ActiveField::Search,
                                &self.search_query,
                                self.search_placeholder(),
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.release_bell(cx))
                    .when(!is_mobile_hub && self.is_yt_ui_enabled(), |d| {
                        let yt_status = match &self.ui.yt_transport_status {
                            noctune_core::YtTransportStatus::Socks5 { .. }
                            | noctune_core::YtTransportStatus::HttpProxy { .. } => {
                                Some((theme::badge_green(), "YT Proxy"))
                            }
                            noctune_core::YtTransportStatus::LanGateway { .. } => {
                                Some((theme::accent_gold(), "YT LAN"))
                            }
                            noctune_core::YtTransportStatus::Direct => None,
                            noctune_core::YtTransportStatus::Unavailable { .. } => {
                                Some((theme::danger_red(), "YT !"))
                            }
                        };
                        let Some((yt_tint, yt_badge_lbl)) = yt_status else {
                            return d;
                        };
                        let yt_bg = theme::with_alpha(yt_tint, 0.13);
                        let yt_hover = theme::with_alpha(yt_tint, 0.22);
                        let yt_border = theme::with_alpha(yt_tint, 0.28);
                        d.child(
                            div()
                                .id("top_yt_status")
                                .h(self.spx(30.))
                                .px_2p5()
                                .rounded_full()
                                .bg(yt_bg)
                                .border_1()
                                .border_color(yt_border)
                                .hover(move |s| s.bg(yt_hover))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Settings, cx);
                                }))
                                .child(div().size(px(6.5)).rounded_full().bg(yt_tint))
                                .when(!narrow_top, |r| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                            .child(yt_badge_lbl),
                                    )
                                }),
                        )
                    })
                    .when(!is_mobile_hub, |d| {
                        let login = self.active_profile_display_label();
                        let profile_active = self.page == Page::Profile;
                        let settings_active = self.settings_open;
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .h(self.spx(34.))
                                .rounded_full()
                                .bg(rgba(0x00000075))
                                .border_1()
                                .border_color(if profile_active || settings_active {
                                    theme::with_alpha(theme::accent_gold(), 0.36)
                                } else {
                                    rgba(0xffffff10).into()
                                })
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id("top_profile_btn")
                                        .h_full()
                                        .rounded_l_full()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .pl(px(4.0))
                                        .pr(px(if narrow_top { 7.0 } else { 10.0 }))
                                        .when(profile_active, |d| {
                                            d.bg(theme::with_alpha(theme::accent_gold(), 0.16))
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff16)))
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate(Page::Profile, cx);
                                        }))
                                        .child(self.user_avatar_el(24.0))
                                        .when(!narrow_top, |d| {
                                            d.child(
                                                div()
                                                    .max_w(self.spx(130.))
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if profile_active {
                                                        theme::accent_gold()
                                                    } else {
                                                        theme::white()
                                                    })
                                                    .whitespace_nowrap()
                                                    .child(login),
                                            )
                                        }),
                                )
                                .child(div().w(px(1.)).h(self.spx(16.)).bg(rgba(0xffffff18)))
                                .child(
                                    div()
                                        .id("top_settings_btn")
                                        .h_full()
                                        .rounded_r_full()
                                        .pl(px(8.0))
                                        .pr(px(10.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(settings_active, |d| {
                                            d.bg(theme::with_alpha(theme::accent_gold(), 0.16))
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff16)))
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .relative()
                                        .child(self.settings_anchor_marker())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate(Page::Settings, cx);
                                        }))
                                        .child(icon(
                                            Icon::Settings,
                                            self.s(15.0),
                                            if settings_active {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_secondary()
                                            },
                                        )),
                                ),
                        )
                    })
                    .when(
                        matches!(
                            self.layout_mode(),
                            noctune_cache::LayoutMode::RightPlayer
                                | noctune_cache::LayoutMode::MobileHub
                        ) && !self.right_open,
                        |d| {
                            let playing = self.ui.is_playing;
                            let has_tr = self.ui.current_track.is_some();
                            let title = self
                                .ui
                                .current_track
                                .as_ref()
                                .map(|t| truncate(&t.display_title(), 18))
                                .unwrap_or_else(|| "Плеер".to_string());
                            d.child(
                                div()
                                    .h(self.spx(34.))
                                    .pl_1()
                                    .pr_2p5()
                                    .rounded_full()
                                    .bg(theme::with_alpha(theme::accent_gold(), 0.16))
                                    .border_1()
                                    .border_color(theme::with_alpha(theme::accent_gold(), 0.36))
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("top_collapsed_play")
                                            .size(self.spx(26.))
                                            .rounded_full()
                                            .bg(theme::accent_gold())
                                            .hover(|s| s.bg(theme::accent_gold_hover()))
                                            .active(|s| s.opacity(0.75))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if has_tr {
                                                    this.core.toggle_play_pause();
                                                    cx.notify();
                                                } else {
                                                    this.start_default_wave(cx);
                                                }
                                            }))
                                            .child(icon(
                                                if playing { Icon::Pause } else { Icon::Play },
                                                self.s(11.0),
                                                theme::text_on_accent(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("top_collapsed_open")
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.82))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.right_open = true;
                                                this.switch_right_tab(RightTab::NowPlaying, cx);
                                            }))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                            .child(title),
                                    ),
                            )
                        },
                    )
                    .when(!is_mobile_hub, |d| {
                        d.child(
                            div()
                                .id("top_toggle_dock")
                                .size(self.spx(34.))
                                .rounded(px(8.))
                                .bg(if self.right_open {
                                    theme::with_alpha(theme::accent_gold(), 0.16)
                                } else {
                                    rgba(0x00000075).into()
                                })
                                .border_1()
                                .border_color(if self.right_open {
                                    theme::with_alpha(theme::accent_gold(), 0.36)
                                } else {
                                    theme::hairline()
                                })
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .active(|s| s.opacity(0.72))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.right_open = !this.right_open;
                                    cx.notify();
                                }))
                                .child(icon(
                                    Icon::PanelRight,
                                    self.s(15.0),
                                    if self.right_open {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    },
                                )),
                        )
                    }),
            )
    }

}
