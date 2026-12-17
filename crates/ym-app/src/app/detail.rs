use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    div, prelude::*, px, rgb, rgba,
    Context, FontWeight, MouseButton, SharedString,
};
use ym_api::Track;

impl YmApp {
    // ─────────────────────────── Detail Views (Artist / Album / Playlist) ───────────────────────────

    pub(super) fn render_artist_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.detail_loading {
            return div()
                .px_6()
                .text_sm()
                .text_color(theme::text_secondary())
                .child("Загружаю артиста...");
        }
        let Some(ref info) = self.artist_detail else {
            return div().px_6().text_sm().text_color(theme::text_muted()).child("Артист не найден");
        };

        let art_id = info.artist.id.clone();
        let art_name = info.artist.name.clone();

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
                    .child(self.cover_img(info.artist.cover_url(300), 176.0, 88.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::white()).child("Исполнитель"))
                    .child(
                        div()
                            .text_size(px(46.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(info.artist.name.clone()),
                    ),
            );

        let actions = div()
            .flex()
            .items_center()
            .gap_4()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("art_play")
                    .size(px(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::ArtistPopular, 0, false, cx);
                    }))
                    .child(icon(Icon::Play, 22.0, theme::text_on_accent())),
            )
            .child(
                div()
                    .id("art_wave")
                    .px_4()
                    .h(px(36.))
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
                    .child(icon(Icon::Wave, 15.0, theme::white()))
                    .child("Волна по артисту"),
            );

        let mut pop_list = div().flex().flex_col().px_4();
        for (i, tr) in info.popular_tracks.iter().take(15).enumerate() {
            pop_list = pop_list.child(self.render_track_row(tr, i, TrackSource::ArtistPopular, None, cx));
        }

        let mut albs = div().flex().flex_wrap().gap_4().px_6();
        for (i, alb) in info.albums.iter().take(12).enumerate() {
            let aid = alb.id.clone();
            let rmb_key = album_key(&alb.id);
            let rmb_orig = alb.title.clone();
            let rmb_cov = alb.cover_url(300);
            let wave_seed = format!("album:{}", alb.id);
            albs = albs.child(
                div()
                    .id(SharedString::from(format!("art_alb_{i}")))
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
                            .child(alb.year.map(|y| y.to_string()).unwrap_or_default()),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_4()
            .pb_8()
            .child(header)
            .child(actions)
            .child(
                div()
                    .px_6()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Популярные треки"),
            )
            .child(pop_list)
            .child(
                div()
                    .px_6()
                    .pt_4()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Альбомы"),
            )
            .child(albs)
    }

    pub(super) fn render_album_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.detail_loading {
            return div().px_6().text_sm().text_color(theme::text_secondary()).child("Загружаю альбом...");
        }
        let Some(ref alb) = self.album_detail else {
            return div().px_6().text_sm().text_color(theme::text_muted()).child("Альбом не найден");
        };
        let tracks = alb.all_tracks();
        let alb_key = album_key(&alb.id);
        let alb_display = self.item_display_name(&alb_key, &alb.title);
        let alb_pinned = self.ui.settings.is_pinned(&alb_key);
        let alb_id_wave = alb.id.clone();
        let alb_title_wave = alb_display.clone();
        let alb_cover_wave = alb.cover_url(300);
        let alb_key_pin = alb_key.clone();
        let alb_key_ren = alb_key.clone();
        let alb_orig_ren = alb.title.clone();
        let alb_cur_ren = alb_display.clone();
        let artists_str = alb
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");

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
                    .child(self.cover_img(alb.cover_url(300), 192.0, 8.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::white()).child("Альбом"))
                    .child(
                        div()
                            .text_size(px(40.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(alb_display),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "{}{} • {} треков",
                                artists_str,
                                alb.year.map(|y| format!(" • {y}")).unwrap_or_default(),
                                tracks.len()
                            )),
                    ),
            );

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
                    .id("alb_smart_shuf")
                    .px_3p5()
                    .h(self.spx(36.))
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
                    .child(icon(Icon::StarFilled, self.s(12.0), rgb(0xd6bcfa).into()))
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
                    .child(icon(Icon::Eq, self.s(13.0), theme::accent_gold()))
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
                        this.show_toast(format!("Скачиваю {} треков офлайн...", list.len()));
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            for t in list {
                                if !c.state.read().offline_ids.contains(&t.id) {
                                    c.download_offline_track(t).await;
                                }
                            }
                        });
                        cx.notify();
                    }))
                    .child(icon(Icon::Offline, self.s(18.0), theme::white())),
            );

        let mut list = div().flex().flex_col().px_4().pb_8().child(self.render_table_header());
        for (i, tr) in tracks.iter().enumerate() {
            list = list.child(self.render_track_row(tr, i, TrackSource::Album, None, cx));
        }

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(actions)
            .child(list)
    }

    pub(super) fn render_playlist_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.detail_loading {
            return div().px_6().text_sm().text_color(theme::text_secondary()).child("Загружаю плейлист...");
        }
        let Some(ref pl) = self.playlist_detail else {
            return div().px_6().text_sm().text_color(theme::text_muted()).child("Плейлист не найден");
        };
        let track_refs: Vec<&Track> = pl.tracks.iter().filter_map(|e| e.track.as_ref()).collect();
        let show_toolbar =
            self.ui.settings.modules.playlist_tools || self.ui.settings.modules.tagify;
        let display_items = self.apply_track_sort_and_tag_filter_refs(&track_refs);
        let use_transformed = self.has_active_track_view_transform();
        let count_label = if display_items.len() != track_refs.len() {
            format!("{} из {} треков", display_items.len(), track_refs.len())
        } else {
            format!("{} треков", track_refs.len())
        };
        let is_mine = self
            .ui
            .account
            .as_ref()
            .map(|a| a.account.uid == pl.owner_uid())
            .unwrap_or(false);
        let owner_uid = pl.owner_uid();
        let kind = pl.kind;
        let pl_key = playlist_key(owner_uid, kind);
        let pl_display = self.item_display_name(&pl_key, &pl.title);
        let pl_pinned = self.ui.settings.is_pinned(&pl_key);
        let pl_title = pl_display.clone();
        let pl_cover = pl.cover_url(300);
        let pl_key_pin = pl_key.clone();
        let pl_key_ren = pl_key.clone();
        let pl_orig_ren = pl.title.clone();
        let pl_cur_ren = pl_display.clone();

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
                    .child(self.cover_img(pl.cover_url(300), 192.0, 8.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::white()).child("Плейлист"))
                    .child(
                        div()
                            .text_size(px(40.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(pl_display),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child(count_label),
                    ),
            );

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
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source_smart_shuffle(
                            TrackSource::Playlist,
                            Some(format!("playlist:{owner_uid}_{kind}")),
                            cx,
                        );
                    }))
                    .child(icon(Icon::StarFilled, self.s(12.0), rgb(0xd6bcfa).into()))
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
                    .child(icon(Icon::Eq, self.s(13.0), theme::accent_gold()))
                    .child("DJ-микс"),
            )
            .child(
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
            .when(!is_mine, |d| {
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
                        this.show_toast(format!("Скачиваю {} треков офлайн...", list.len()));
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            for t in list {
                                if !c.state.read().offline_ids.contains(&t.id) {
                                    c.download_offline_track(t).await;
                                }
                            }
                        });
                        cx.notify();
                    }))
                    .child(icon(Icon::Offline, self.s(18.0), theme::text_secondary())),
            );

        if is_mine && kind != 3 {
            actions = actions
                .child(div().w(px(210.)).child(self.render_input_box(
                    "pl_ren_in",
                    ActiveField::RenamePlaylist,
                    &self.playlist_rename_input,
                    "Переименовать (Enter)...",
                    cx,
                )))
                .child({
                    let confirming = self.confirm_delete_playlist == Some((owner_uid, kind));
                    div()
                        .id("pl_del")
                        .px_3()
                        .h(px(34.))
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
                                cx.notify();
                            }
                        }))
                        .child(if confirming { "Точно удалить?" } else { "Удалить" })
                });
        }

        let rem_kind = if is_mine && kind != 3 { Some(kind) } else { None };
        let list = self.render_virtual_tracks_transformed(
            &display_items,
            TrackSource::Playlist,
            use_transformed,
            rem_kind,
            if show_toolbar { 366.0 } else { 310.0 },
            cx,
        );

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(actions)
            .when(show_toolbar, |d| {
                d.child(self.render_sort_tag_toolbar("pl", &track_refs, cx))
            })
            .child(list)
    }

}
