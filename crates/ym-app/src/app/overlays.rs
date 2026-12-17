use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    div, prelude::*, px, rgba,
    Context, FontWeight, MouseButton, SharedString, Window,
};
use ym_api::Track;

impl YmApp {
    pub(super) fn render_context_menu(
        &self,
        menu: &TrackContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let track = &menu.track;
        let idx = menu.index;
        let removable_playlist_kind = menu.removable_playlist_kind;
        let offline = self.ui.offline_ids.contains(&track.id);
        let mods = &self.ui.settings.modules;
        let is_current_track = self
            .ui
            .current_track
            .as_ref()
            .map(|t| t.id == track.id)
            .unwrap_or(false);
        let first_artist_id = track
            .artists
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());
        let first_artist_name = track
            .artists
            .first()
            .map(|a| a.name.trim().to_string())
            .filter(|s| !s.is_empty());
        let cur_rating = self.ui.track_ratings.get(&track.id).copied().unwrap_or(0);
        let existing_override = mods
            .local_audio_overrides
            .get(&track.id)
            .cloned()
            .unwrap_or_default();
        let has_override = !existing_override.is_empty();

        let menu_w = self.s(264.0);
        let mut base_h = 284.0;
        if first_artist_id.is_some() {
            base_h += 32.0;
        }
        if mods.tagify {
            base_h += 32.0;
        }
        if mods.bookmarks_enabled && is_current_track {
            base_h += 32.0;
        }
        // Local audio override (Uncensor / Module #19)
        base_h += 32.0;
        if mods.trashbin {
            base_h += 32.0;
        }
        if self.ui.jam.role == ym_core::JamRole::Guest {
            base_h += 32.0;
        }
        let min_top = self.top_inset() + 8.0;
        let est_h = self.s(base_h);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(min_top))
            .max(min_top);

        type MenuClick = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static>;
        let item_row = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        danger: bool,
                        on_click: MenuClick| {
            let fg = if danger {
                theme::danger_red()
            } else {
                theme::white()
            };
            let ic_col = if danger {
                theme::danger_red()
            } else {
                theme::text_secondary()
            };
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2p5()
                .px_2p5()
                .py_1p5()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff16)))
                .active(|s| s.opacity(0.75))
                .on_click(move |ev, win, app| on_click(ev, win, app))
                .child(icon(ic, self.s(14.0), ic_col))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(label),
                )
        };

        let tr1 = track.clone();
        let tr_tail = track.clone();
        let tr_jam = track.clone();
        let tr2 = track.clone();
        let tr2_mix = track.clone();
        let tr3 = track.clone();
        let tr4 = track.clone();
        let tr5 = track.clone();
        let tr6 = track.clone();
        let menu_max_h = (self.viewport_h - top_y - 12.0).max(160.0);

        let mut card = div()
            .id("ctx_menu_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .max_h(px(menu_max_h))
            .overflow_y_scroll()
            .p_1()
            .rounded(px(8.))
            .bg(theme::bg_popover())
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(item_row(
                "ctx_next",
                Icon::Queue,
                "Играть следующим",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    let t = tr1.clone();
                    this.rt.spawn(async move {
                        c.enqueue_next(t).await;
                    });
                    this.show_toast("Добавлено следующим в очередь");
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_tail",
                Icon::Queue,
                "В конец очереди",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.core.enqueue_tail(tr_tail.clone());
                    this.show_toast("Добавлено в конец очереди");
                    cx.notify();
                })),
            ))
            .when(self.ui.jam.role == ym_core::JamRole::Guest, |d| {
                d.child(item_row(
                    "ctx_jam_add",
                    Icon::Link,
                    "Добавить в комнату Jam",
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.core.jam_guest_add_track(tr_jam.clone());
                        this.show_toast("Отправлено в комнату Jam");
                        cx.notify();
                    })),
                ))
            })
            .child(item_row(
                "ctx_wave",
                Icon::Wave,
                "Волна по треку",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.start_wave_full(
                        vec![format!("track:{}", tr2.id)],
                        format!("Похоже на {}", tr2.title),
                        Some(format!("По треку • {}", tr2.artist_names())),
                        tr2.cover_url(300),
                        cx,
                    );
                })),
            ))
            .child(item_row(
                "ctx_wave_mix",
                Icon::Plus,
                "В конструктор волны",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.wave_base_seed = Some((
                        format!("track:{}", tr2_mix.id),
                        format!("Трек: {}", tr2_mix.title),
                    ));
                    this.navigate(Page::Wave, cx);
                    this.show_toast(format!(
                        "«{}» добавлен базой в конструктор Волны",
                        tr2_mix.title
                    ));
                })),
            ))
            .child(item_row(
                "ctx_pl",
                Icon::Plus,
                "Добавить в плейлист…",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.modal_scroll.reset();
                    this.playlist_picker_track = Some(tr3.clone());
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_off",
                Icon::Offline,
                if offline { "Скачано ✓" } else { "Скачать офлайн" },
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    if offline {
                        this.show_toast("Трек уже сохранён офлайн");
                    } else {
                        this.show_toast(format!("Скачиваю «{}»...", tr4.title));
                        let c = this.core.clone();
                        let t = tr4.clone();
                        this.rt.spawn(async move { c.download_offline_track(t).await });
                    }
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_link",
                Icon::Link,
                "Скопировать ссылку",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(tr5.track_url()));
                    this.show_toast("Ссылка скопирована");
                    cx.notify();
                })),
            ));

        if let Some(aid) = first_artist_id {
            card = card.child(item_row(
                "ctx_art",
                Icon::Artist,
                "Перейти к артисту",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.navigate(Page::Artist(aid.clone()), cx);
                })),
            ));
        }

        card = card.child(div().my_1().h(px(1.)).bg(theme::hairline()));

        if mods.tagify {
            let tag_tid = track.id.clone();
            let tag_title = track.display_title();
            let mut stars = div().flex().items_center().gap_0p5();
            for star in 1u8..=5u8 {
                let filled = star <= cur_rating;
                let rate_tid = track.id.clone();
                stars = stars.child(
                    div()
                        .id(SharedString::from(format!("ctx_star_{star}")))
                        .p_0p5()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff1a)))
                        .active(|s| s.opacity(0.75))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next_r = if cur_rating == star { 0 } else { star };
                            this.core.set_track_rating(&rate_tid, next_r);
                            if next_r == 0 {
                                this.ui.track_ratings.remove(&rate_tid);
                                this.show_toast("Оценка снята");
                            } else {
                                this.ui.track_ratings.insert(rate_tid.clone(), next_r);
                                this.show_toast(format!("Оценка: ★{next_r}"));
                            }
                            this.context_menu = None;
                            cx.notify();
                        }))
                        .child(icon(
                            if filled { Icon::StarFilled } else { Icon::Star },
                            self.s(13.0),
                            if filled {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            },
                        )),
                );
            }
            card = card.child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child("Оценка"),
                    )
                    .child(stars)
                    .child(
                        div()
                            .id("ctx_tagify_add")
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(rgba(0xffffff0e))
                            .hover(|s| s.bg(rgba(0xffffff1c)).text_color(theme::accent_gold()))
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_input_modal(
                                    InputModal::AddTrackTag {
                                        track_id: tag_tid.clone(),
                                        track_title: tag_title.clone(),
                                    },
                                    String::new(),
                                    window,
                                    cx,
                                );
                            }))
                            .child("+Тег"),
                    ),
            );
        }

        if mods.bookmarks_enabled && is_current_track {
            card = card.child(item_row(
                "ctx_bookmark",
                Icon::Pin,
                "Закладка на текущий момент",
                false,
                Box::new(cx.listener(|this, _, window, cx| {
                    this.open_input_modal(InputModal::AddBookmark, String::new(), window, cx);
                })),
            ));
        }

        {
            let ov_tid = track.id.clone();
            let ov_title = track.display_title();
            let ov_init = existing_override.clone();
            card = card.child(
                div()
                    .id("ctx_local_override")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .active(|s| s.opacity(0.75))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::SetLocalAudioOverride {
                                track_id: ov_tid.clone(),
                                track_title: ov_title.clone(),
                            },
                            ov_init.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(
                        Icon::Note,
                        self.s(14.0),
                        if has_override {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if has_override {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child("Подменить локальным аудио…"),
                    ),
            );
        }

        card = card.child(div().my_1().h(px(1.)).bg(theme::hairline()));

        if mods.trashbin {
            let blk_tid = track.id.clone();
            let danger_muted = theme::with_alpha(theme::danger_red(), 0.85);
            let mut trash_row = div()
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .py_0p5()
                .child(
                    div()
                        .id("ctx_block_track")
                        .flex_1()
                        .min_w_0()
                        .py_1p5()
                        .px_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xff4d4f18)))
                        .active(|s| s.opacity(0.75))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(danger_muted)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.core.block_track(blk_tid.clone());
                            cx.notify();
                        }))
                        .child("Скрыть трек"),
                );
            if let Some(artist_name) = first_artist_name {
                trash_row = trash_row
                    .child(div().w(px(1.)).h(px(14.)).bg(theme::hairline()))
                    .child(
                        div()
                            .id("ctx_block_artist")
                            .flex_1()
                            .min_w_0()
                            .py_1p5()
                            .px_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xff4d4f18)))
                            .active(|s| s.opacity(0.75))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(danger_muted)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.core.block_artist(artist_name.clone());
                                cx.notify();
                            }))
                            .child("Скрыть артиста"),
                    );
            }
            card = card.child(trash_row);
        }

        if let Some(kind) = removable_playlist_kind {
            let track_id_rem = track.id.clone();
            card = card.child(item_row(
                "ctx_rem",
                Icon::Close,
                "Удалить из плейлиста",
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    let tid = track_id_rem.clone();
                    this.rt
                        .spawn(async move { c.remove_track_from_playlist(kind, idx, Some(tid)).await });
                    cx.notify();
                })),
            ));
        } else {
            card = card.child(item_row(
                "ctx_dis",
                Icon::Dislike,
                "Не нравится",
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    let t = tr6.clone();
                    this.rt.spawn(async move { c.dislike_track(t).await });
                    cx.notify();
                })),
            ));
        }

        div()
            .id("ctx_menu_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    pub(super) fn render_lib_context_menu(
        &self,
        menu: &LibraryContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pinned = self.ui.settings.is_pinned(&menu.key);
        let has_custom = self.ui.settings.custom_names.contains_key(&menu.key);
        let cur_folder_id = self.ui.settings.item_folder_id(&menu.key).map(|s| s.to_string());
        let display_name = self.item_display_name(&menu.key, &menu.original_title);

        let min_top = self.top_inset() + 8.0;
        let menu_w = self.s(252.0);
        let item_url = if let Some(alb_id) = menu.key.strip_prefix("alb:") {
            Some(format!("https://music.yandex.ru/album/{alb_id}"))
        } else if let Some(rest) = menu.key.strip_prefix("pl:") {
            rest.split_once(':')
                .map(|(owner, kind)| format!("https://music.yandex.ru/users/{owner}/playlists/{kind}"))
        } else {
            None
        };
        let mut base_h = 296.0 + (self.ui.settings.folders.len() as f32) * 34.0;
        if has_custom {
            base_h += 36.0;
        }
        if cur_folder_id.is_some() {
            base_h += 34.0;
        }
        let est_h = self.s(base_h);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(min_top))
            .max(min_top);

        let key_pin = menu.key.clone();
        let key_ren = menu.key.clone();
        let orig_ren = menu.original_title.clone();
        let disp_ren = display_name.clone();
        let key_rst = menu.key.clone();
        let key_rm_fld = menu.key.clone();
        let key_new_fld = menu.key.clone();
        let wave_seed = menu.wave_seed.clone();
        let wave_title = format!("Волна: {display_name}");
        let wave_sub = format!(
            "{} • {}",
            if menu.is_album { "По альбому" } else { "По плейлисту" },
            display_name
        );
        let wave_cover = menu.cover_url.clone();

        let lib_max_h = (self.viewport_h - top_y - 12.0).max(160.0);
        let mut card = div()
            .id("lib_ctx_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .max_h(px(lib_max_h))
            .overflow_y_scroll()
            .p_1p5()
            .rounded(px(10.))
            .bg(theme::bg_popover())
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("lctx_pin")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        let k = key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        this.show_toast(if now_pinned { "Закреплено" } else { "Откреплено" });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(15.0),
                        if pinned { theme::accent_gold() } else { theme::text_secondary() },
                    ))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if pinned { "Открепить" } else { "Закрепить" }),
                    ),
            )
            .child(
                div()
                    .id("lctx_rename")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::RenameLibraryItem {
                                key: key_ren.clone(),
                                original_title: orig_ren.clone(),
                            },
                            disp_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Переименовать"),
                    ),
            )
            .when(has_custom, |d| {
                d.child(
                    div()
                        .id("lctx_reset_name")
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lib_context_menu = None;
                            let k = key_rst.clone();
                            this.core.mutate_settings(|s| {
                                s.custom_names.remove(&k);
                            });
                            this.show_toast("Оригинальное название восстановлено");
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, self.s(14.0), theme::text_secondary()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_secondary())
                                .child("Сбросить название"),
                        ),
                )
            })
            .child(
                div()
                    .id("lctx_wave")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![wave_seed.clone()],
                            wave_title.clone(),
                            Some(wave_sub.clone()),
                            wave_cover.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(15.0), theme::accent_gold()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if menu.is_album {
                                "Волна по альбому"
                            } else {
                                "Волна по плейлисту"
                            }),
                    ),
            )
            .when_some(item_url, |d, url| {
                d.child(
                    div()
                        .id("lctx_copy_link")
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lib_context_menu = None;
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                            this.show_toast("Ссылка скопирована");
                            cx.notify();
                        }))
                        .child(icon(Icon::Link, self.s(15.0), theme::text_secondary()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child("Скопировать ссылку"),
                        ),
                )
            })
            .child(div().h(px(1.)).my_1().bg(rgba(0xffffff14)))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text_muted())
                    .child("В ПАПКУ"),
            );

        for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
            let in_this = cur_folder_id.as_deref() == Some(folder.id.as_str());
            let fid = folder.id.clone();
            let fname = folder.name.clone();
            let k = menu.key.clone();
            card = card.child(
                div()
                    .id(SharedString::from(format!("lctx_fld_{fi}")))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        let key_m = k.clone();
                        let fid_m = fid.clone();
                        if in_this {
                            this.core.mutate_settings(|s| {
                                s.remove_item_from_folders(&key_m);
                            });
                            this.show_toast(format!("Убрано из папки «{fname}»"));
                        } else {
                            this.core.mutate_settings(|s| {
                                s.move_item_to_folder(&key_m, &fid_m);
                            });
                            this.show_toast(format!("Перенесено в папку «{fname}»"));
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        if in_this { Icon::Check } else { Icon::Folder },
                        self.s(14.0),
                        if in_this {
                            theme::accent_gold()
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
                            .text_color(if in_this {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child(folder.name.clone()),
                    ),
            );
        }

        if cur_folder_id.is_some() {
            card = card.child(
                div()
                    .id("lctx_rm_fld")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        let k = key_rm_fld.clone();
                        this.core.mutate_settings(|s| {
                            s.remove_item_from_folders(&k);
                        });
                        this.show_toast("Убрано из папки");
                        cx.notify();
                    }))
                    .child(icon(Icon::Close, self.s(14.0), theme::danger_red()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::danger_red())
                            .child("Убрать из папки"),
                    ),
            );
        }

        card = card.child(
            div()
                .id("lctx_new_fld")
                .flex()
                .items_center()
                .gap_2p5()
                .px_3()
                .py_1p5()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff16)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_input_modal(
                        InputModal::CreateFolder {
                            initial_item: Some(key_new_fld.clone()),
                        },
                        String::new(),
                        window,
                        cx,
                    );
                }))
                .child(icon(Icon::FolderPlus, self.s(14.0), theme::accent_gold()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_gold())
                        .child("Создать новую папку…"),
                ),
        );

        div()
            .id("lib_ctx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lib_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.lib_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    pub(super) fn render_folder_popover(
        &self,
        pop: &FolderPopover,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(folder) = self
            .ui
            .settings
            .folders
            .iter()
            .find(|f| f.id == pop.folder_id)
        else {
            return div().id("fld_pop_empty");
        };

        let fid_ren = folder.id.clone();
        let fname_ren = folder.name.clone();
        let fid_del = folder.id.clone();
        let fname_del = folder.name.clone();
        let fid_drop = folder.id.clone();
        let fname_drop = folder.name.clone();

        let min_top = self.top_inset() + 8.0;
        let pop_w = self.s(300.0);
        let max_h = self.s(420.0);
        let left_x = pop
            .x
            .min((self.viewport_w - pop_w - 14.0).max(10.0))
            .max(10.0);
        let top_y = pop
            .y
            .min((self.viewport_h - max_h - 90.0).max(min_top))
            .max(min_top);

        let rows_max_h = (self.viewport_h - top_y - 110.0).clamp(140.0, self.s(340.0));
        let mut rows_inner = div()
            .w_full()
            .min_h_full()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.folder_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_1();

        let mut shown = 0usize;
        for (idx, item_key) in folder.items.iter().enumerate() {
            if let Some(alb_id) = item_key.strip_prefix("alb:") {
                if let Some(alb) = self.ui.liked_albums.iter().find(|a| a.id == alb_id) {
                    shown += 1;
                    let aid = alb.id.clone();
                    let k = item_key.clone();
                    let k_rm = k.clone();
                    let disp = self.item_display_name(&k, &alb.title);
                    let sub = alb.artist_names();
                    let orig = alb.title.clone();
                    let cov = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    rows_inner = rows_inner.child(
                        div()
                            .id(SharedString::from(format!("fpop_item_{idx}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(7.))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_popover = None;
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: k.clone(),
                                        original_title: orig.clone(),
                                        cover_url: cov.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(alb.cover_url(100), 40.0, 6.0))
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
                                            .text_color(theme::white())
                                            .child(disp),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(format!("Альбом • {sub}")),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("fpop_rm_{idx}")))
                                    .p_1()
                                    .rounded_full()
                                    .hover(|s| s.bg(rgba(0xffffff22)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let key_m = k_rm.clone();
                                        this.ui.settings.remove_item_from_folders(&key_m);
                                        this.core.mutate_settings(|s| {
                                            s.remove_item_from_folders(&key_m);
                                        });
                                        this.show_toast("Убрано из папки");
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, self.s(12.0), theme::text_muted())),
                            ),
                    );
                }
            } else if let Some(rest) = item_key.strip_prefix("pl:")
                && let Some((o_str, k_str)) = rest.split_once(':')
                    && let (Ok(owner), Ok(kind)) = (o_str.parse::<u64>(), k_str.parse::<u64>())
                        && let Some(pl) = self
                            .ui
                            .playlists
                            .iter()
                            .find(|p| p.owner_uid() == owner && p.kind == kind)
                        {
                            shown += 1;
                            let k = item_key.clone();
                            let k_rm = k.clone();
                            let disp = self.item_display_name(&k, &pl.title);
                            let sub = format!("Плейлист • {}", pl.track_count);
                            let orig = pl.title.clone();
                            let cov = pl.cover_url(300);
                            let wave_seed = format!("playlist:{owner}_{kind}");

                            rows_inner = rows_inner.child(
                                div()
                                    .id(SharedString::from(format!("fpop_item_{idx}")))
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .p_1p5()
                                    .rounded(px(7.))
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.folder_popover = None;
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
                                            this.lib_context_menu = Some(LibraryContextMenu {
                                                key: k.clone(),
                                                original_title: orig.clone(),
                                                cover_url: cov.clone(),
                                                is_album: false,
                                                wave_seed: wave_seed.clone(),
                                                x: f32::from(ev.position.x),
                                                y: f32::from(ev.position.y),
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(self.cover_img(pl.cover_url(100), 40.0, 6.0))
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
                                                    .text_color(theme::white())
                                                    .child(disp),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(sub),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("fpop_rm_{idx}")))
                                            .p_1()
                                            .rounded_full()
                                            .hover(|s| s.bg(rgba(0xffffff22)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let key_m = k_rm.clone();
                                                this.ui.settings.remove_item_from_folders(&key_m);
                                                this.core.mutate_settings(|s| {
                                                    s.remove_item_from_folders(&key_m);
                                                });
                                                this.show_toast("Убрано из папки");
                                                cx.notify();
                                            }))
                                            .child(icon(
                                                Icon::Close,
                                                self.s(12.0),
                                                theme::text_muted(),
                                            )),
                                    ),
                            );
                        }
        }

        if shown == 0 {
            rows_inner = rows_inner.child(
                div()
                    .py_6()
                    .px_3()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .text_center()
                    .child("Папка пуста — перетащи альбом/плейлист на папку в медиатеке или добавь через ПКМ"),
            );
        }

        let rows = div()
            .id("fld_pop_scroll")
            .track_scroll(&self.folder_scroll)
            .max_h(px(rows_max_h))
            .overflow_y_scroll()
            .child(rows_inner);

        let card = div()
            .id("fld_pop_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(pop_w))
            .p_3()
            .rounded(px(12.))
            .bg(theme::bg_popover())
            .border_1()
            .border_color(rgba(0xffffff20))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_2p5()
            .drag_over::<DragLibraryItem>(|s, _, _, _| s.border_color(theme::accent_gold()))
            .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                let k = dragged.key.clone();
                let f = fid_drop.clone();
                this.core.mutate_settings(|s| s.move_item_to_folder(&k, &f));
                this.show_toast(format!("«{}» → папка «{}»", dragged.title, fname_drop));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pb_1()
                    .border_b_1()
                    .border_color(rgba(0xffffff14))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(folder.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("fpop_ren")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_input_modal(
                                            InputModal::RenameFolder {
                                                folder_id: fid_ren.clone(),
                                            },
                                            fname_ren.clone(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("fpop_del")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.folder_popover = None;
                                        let f = fid_del.clone();
                                        this.core.mutate_settings(|s| {
                                            s.folders.retain(|x| x.id != f);
                                        });
                                        this.show_toast(format!("Папка «{fname_del}» удалена"));
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Trash, self.s(13.0), theme::danger_red())),
                            ),
                    ),
            )
            .child(rows);

        div()
            .id("fld_pop_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.folder_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.folder_popover = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    pub(super) fn render_artist_context_menu(
        &self,
        menu: &ArtistContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let min_top = self.top_inset() + 8.0;
        let menu_w = self.s(236.0);
        let trashbin_on = self.ui.settings.modules.trashbin;
        let est_h = self.s(if trashbin_on { 216.0 } else { 176.0 });
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(min_top))
            .max(min_top);

        let aid_open = menu.artist_id.clone();
        let aid_wave = menu.artist_id.clone();
        let name_wave = menu.artist_name.clone();
        let cov_wave = menu.cover_url.clone();
        let aid_mix = menu.artist_id.clone();
        let name_mix = menu.artist_name.clone();
        let artist_url = format!("https://music.yandex.ru/artist/{}", menu.artist_id);
        let name_block = menu.artist_name.clone();

        let card = div()
            .id("actx_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .p_1p5()
            .rounded(px(10.))
            .bg(theme::bg_popover())
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("actx_open")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        this.navigate(Page::Artist(aid_open.clone()), cx);
                    }))
                    .child(icon(Icon::Artist, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Открыть артиста"),
                    ),
            )
            .child(
                div()
                    .id("actx_wave")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![format!("artist:{aid_wave}")],
                            format!("Похоже на {name_wave}"),
                            Some(format!("По артисту • {name_wave}")),
                            cov_wave.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(15.0), theme::accent_gold()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Волна по артисту"),
                    ),
            )
            .child(
                div()
                    .id("actx_wave_mix")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        this.wave_base_seed = Some((
                            format!("artist:{aid_mix}"),
                            format!("Артист: {name_mix}"),
                        ));
                        this.navigate(Page::Wave, cx);
                        this.show_toast(format!("«{name_mix}» добавлен базой в конструктор Волны"));
                    }))
                    .child(icon(Icon::Plus, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("В конструктор волны"),
                    ),
            )
            .child(
                div()
                    .id("actx_link")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(artist_url.clone()));
                        this.show_toast("Ссылка скопирована");
                        cx.notify();
                    }))
                    .child(icon(Icon::Link, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Скопировать ссылку"),
                    ),
            )
            .when(trashbin_on, |d| {
                d.child(div().h(px(1.)).my_1().bg(rgba(0xffffff14)))
                    .child(
                        div()
                            .id("actx_block")
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xff4d4f18)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.artist_context_menu = None;
                                this.core.block_artist(name_block.clone());
                                cx.notify();
                            }))
                            .child(icon(Icon::Trash, self.s(14.0), theme::danger_red()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::danger_red())
                                    .child("Скрыть артиста"),
                            ),
                    )
            });

        div()
            .id("actx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.artist_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.artist_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    pub(super) fn render_folder_context_menu(
        &self,
        menu: &FolderContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(folder) = self
            .ui
            .settings
            .folders
            .iter()
            .find(|f| f.id == menu.folder_id)
        else {
            return div().id("fctx_empty");
        };
        let fid_ren = folder.id.clone();
        let fname_ren = folder.name.clone();
        let fid_del = folder.id.clone();
        let fname_del = folder.name.clone();

        let min_top = self.top_inset() + 8.0;
        let menu_w = self.s(210.0);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - self.s(110.0) - 12.0).max(min_top))
            .max(min_top);

        let card = div()
            .id("fctx_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .p_1p5()
            .rounded(px(10.))
            .bg(theme::bg_popover())
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("fctx_ren")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::RenameFolder {
                                folder_id: fid_ren.clone(),
                            },
                            fname_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(14.0), theme::text_secondary()))
                    .child(div().text_sm().text_color(theme::white()).child("Переименовать папку")),
            )
            .child(
                div()
                    .id("fctx_del")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.folder_context_menu = None;
                        let f = fid_del.clone();
                        this.core.mutate_settings(|s| {
                            s.folders.retain(|x| x.id != f);
                        });
                        this.show_toast(format!("Папка «{fname_del}» удалена"));
                        cx.notify();
                    }))
                    .child(icon(Icon::Trash, self.s(14.0), theme::danger_red()))
                    .child(div().text_sm().text_color(theme::danger_red()).child("Удалить папку")),
            );

        div()
            .id("fctx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.folder_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.folder_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    pub(super) fn render_input_modal(&self, modal: &InputModal, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, subtitle, placeholder, action_label): (
            &'static str,
            Option<String>,
            &'static str,
            &'static str,
        ) = match modal {
            InputModal::RenameLibraryItem { .. } => (
                "Переименовать",
                None,
                "Новое название (пустое — сброс)...",
                "Сохранить",
            ),
            InputModal::CreateFolder { .. } => (
                "Новая папка",
                None,
                "Например: Качалка, Ночное, 2026...",
                "Создать",
            ),
            InputModal::RenameFolder { .. } => (
                "Переименовать папку",
                None,
                "Название папки...",
                "Сохранить",
            ),
            InputModal::SaveWavePreset { .. } => (
                "Сохранить пресет волны",
                None,
                "Название пресета...",
                "Сохранить",
            ),
            InputModal::RenameWavePreset { .. } => (
                "Переименовать пресет",
                None,
                "Название пресета...",
                "Сохранить",
            ),
            InputModal::RenameMultivibeRoom { .. } => (
                "Переименовать «Мою волну на двоих»",
                None,
                "Новое название комнаты...",
                "Сохранить",
            ),
            InputModal::SaveQueueAsPlaylist => (
                "Сохранить очередь в плейлист",
                None,
                "Название нового плейлиста...",
                "Создать плейлист",
            ),
            InputModal::AddTrackTag { track_title, .. } => (
                "Добавить тег к треку",
                Some(track_title.clone()),
                "Например: gym, ночной, дрифт",
                "Добавить",
            ),
            InputModal::SetLocalAudioOverride { track_title, .. } => (
                "Локальная подмена аудио (Uncensor)",
                Some(track_title.clone()),
                "/путь/к/оригиналу.flac или .mp3 (пусто — сбросить)",
                "Сохранить",
            ),
            InputModal::AddBookmark => (
                "Закладка на таймкод",
                self.ui.current_track.as_ref().map(|t| {
                    format!(
                        "{} · {}",
                        t.display_title(),
                        theme::format_mmss(self.live_pos_secs)
                    )
                }),
                "Заметка (например: крутой дроп)",
                "Сохранить",
            ),
        };

        div()
            .id("input_modal_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.input_modal = None;
                    this.active_field = ActiveField::None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(self.spx(420.))
                    .max_w(px((self.viewport_w - 32.0).max(280.0)))
                    .p_5()
                    .rounded(px(14.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1e))
                    .shadow(soft_card_shadow())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child(title),
                                    )
                                    .when_some(subtitle, |d, sub| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(sub),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("modal_close_x")
                                    .p_1()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff16)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.input_modal = None;
                                        this.active_field = ActiveField::None;
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, self.s(14.0), theme::text_secondary())),
                            ),
                    )
                    .child(self.render_input_box(
                        "modal_text_input",
                        ActiveField::ModalInput,
                        &self.modal_input,
                        placeholder,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("modal_cancel_btn")
                                    .px_4()
                                    .py_2()
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.input_modal = None;
                                        this.active_field = ActiveField::None;
                                        cx.notify();
                                    }))
                                    .child("Отмена"),
                            )
                            .child(
                                div()
                                    .id("modal_submit_btn")
                                    .px_5()
                                    .py_2()
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_on_accent())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_input_modal(cx);
                                    }))
                                    .child(action_label),
                            ),
                    ),
            )
    }

    pub(super) fn render_playlist_picker(&self, track: &Track, cx: &mut Context<Self>) -> impl IntoElement {
        let my_uid = self.ui.account.as_ref().map(|a| a.account.uid).unwrap_or(0);
        let list_max_h = (self.viewport_h - 180.0).clamp(160.0, 360.0);
        let mut list_inner = div()
            .w_full()
            .min_h_full()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.modal_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_1();
        let mut editable_count = 0usize;
        for (i, pl) in self.ui.playlists.iter().enumerate() {
            if pl.owner_uid() != my_uid || pl.kind == 3 {
                continue;
            }
            editable_count += 1;
            let kind = pl.kind;
            let tr = track.clone();
            let disp_title = self.item_display_name(&playlist_key(pl.owner_uid(), pl.kind), &pl.title);
            list_inner = list_inner.child(
                div()
                    .id(SharedString::from(format!("pick_pl_{i}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded(px(6.))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.playlist_picker_track = None;
                        let c = this.core.clone();
                        let t = tr.clone();
                        this.rt
                            .spawn(async move { c.add_track_to_playlist(kind, t).await });
                        cx.notify();
                    }))
                    .child(self.cover_img(pl.cover_url(100), 38.0, 5.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(disp_title),
                    ),
            );
        }
        if editable_count == 0 {
            let empty_hint = if self.layout_mode() == ym_cache::LayoutMode::MobileHub {
                "Нет своих плейлистов. Создай новый плейлист в Медиатеке."
            } else {
                "Нет своих плейлистов. Создай новый в боковой панели."
            };
            list_inner = list_inner.child(
                div()
                    .py_6()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child(empty_hint),
            );
        }
        let list = div()
            .id("picker_scroll")
            .track_scroll(&self.modal_scroll)
            .max_h(px(list_max_h))
            .overflow_y_scroll()
            .child(list_inner);

        div()
            .id("picker_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.playlist_picker_track = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.playlist_picker_track = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(400.))
                    .max_w(px((self.viewport_w - 32.0).max(280.0)))
                    .p_5()
                    .rounded(px(12.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(theme::hairline())
                    .shadow(soft_card_shadow())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child(format!("Добавить «{}»", track.display_title())),
                            )
                            .child(
                                div()
                                    .id("pick_close")
                                    .flex_shrink_0()
                                    .p_1()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playlist_picker_track = None;
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, 15.0, theme::text_secondary())),
                            ),
                    )
                    .child(list),
            )
    }

}
