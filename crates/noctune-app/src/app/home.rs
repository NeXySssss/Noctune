use super::liquid_glass_views::{lg_secondary_ink, lg_tabular_nums, LgViewTokens};
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::{
    eq_bars, soft_card_shadow,
};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba,
    Context, FontWeight, MouseButton, SharedString,
};
use noctune_api::Track;
use noctune_core::{TrackSource as CoreTrackSource, UnifiedSearchResponse};

const NEW_RELEASES_CARD_W: f32 = 178.0;
const NEW_RELEASES_CARD_GAP: f32 = 16.0; // matches `.gap_4()` (1rem = 16px * ui_scale)
const NEW_RELEASES_SHELF_OVERSCAN: usize = 4;

/// Pure horizontal shelf virtualization math shared by `HomeBlock::Albums` and unit tests.
///
/// Returns `(start_idx, end_idx, left_spacer_px, right_spacer_px)` for rendering
/// `[left_spacer (if > 0), cards[start_idx..end_idx], right_spacer (if > 0)]` inside a
/// flex row with `gap_px` between every adjacent child, preserving exact total content
/// width `total * card_w + (total - 1) * gap_px` and exact card x-offsets without jumps.
fn compute_horizontal_shelf_window(
    total: usize,
    scroll_left: f32,
    viewport_w: f32,
    card_w: f32,
    gap_px: f32,
    overscan: usize,
) -> (usize, usize, f32, f32) {
    if total == 0 {
        return (0, 0, 0.0, 0.0);
    }
    if !card_w.is_finite() || card_w <= 0.0 {
        return (0, total, 0.0, 0.0);
    }
    let gap = if gap_px.is_finite() {
        gap_px.max(0.0)
    } else {
        0.0
    };
    let vp_w = if viewport_w.is_finite() {
        viewport_w.max(0.0)
    } else {
        0.0
    };
    let stride = card_w + gap;
    let total_w = total as f32 * stride - gap;
    let max_scroll = (total_w - vp_w).max(0.0);
    let clamped_scroll = if scroll_left.is_finite() {
        scroll_left.clamp(0.0, max_scroll)
    } else {
        0.0
    };

    let first_visible = ((clamped_scroll / stride).floor() as usize).min(total - 1);
    let last_visible_excl = (((clamped_scroll + vp_w) / stride).ceil() as usize)
        .clamp(first_visible + 1, total);

    let start_idx = first_visible.saturating_sub(overscan);
    let end_idx = last_visible_excl.saturating_add(overscan).min(total);

    let left_spacer_px = if start_idx > 0 {
        (start_idx as f32 * stride - gap).max(0.0)
    } else {
        0.0
    };
    let remaining_right = total - end_idx;
    let right_spacer_px = if remaining_right > 0 {
        (remaining_right as f32 * stride - gap).max(0.0)
    } else {
        0.0
    };

    (start_idx, end_idx, left_spacer_px, right_spacer_px)
}

impl NoctuneApp {
    // ─────────────────────────── Home View (Spotify + YT Music) ───────────────────────────

    pub(super) fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let default_wave_playing = self.is_default_wave_active() && self.ui.is_playing;

        // 1. YT Music-style mood chips row + unmistakable 1-click "▶ Моя волна" button!
        let moods: &[(&str, &[&str])] = &[
            ("Заряд энергии", &["user:onyourwave", "settingMoodEnergy:active"]),
            ("Спокойное", &["user:onyourwave", "settingMoodEnergy:calm"]),
            ("Весёлое", &["user:onyourwave", "settingMoodEnergy:fun"]),
            ("Грустное", &["user:onyourwave", "settingMoodEnergy:sad"]),
            ("Незнакомое", &["user:onyourwave", "settingDiversity:discover"]),
            ("Любимое", &["user:onyourwave", "settingDiversity:favorite"]),
            ("Без слов", &["user:onyourwave", "settingLanguage:without-words"]),
        ];

        let mut mood_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("home_wave_go")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                    .child(if default_wave_playing {
                        div()
                            .flex()
                            .items_center()
                            .child(eq_bars(true, theme::text_on_accent(), self.s(14.0)))
                    } else {
                        div().child(icon(Icon::Play, self.s(15.0), theme::text_on_accent()))
                    })
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .child(if default_wave_playing {
                                format!("{} • Пауза", self.wave_label())
                            } else {
                                self.wave_label().to_string()
                            }),
                    ),
            );

        for (i, (label, seeds)) in moods.iter().enumerate() {
            let svec: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
            let title = (*label).to_string();
            mood_bar = mood_bar.child(
                div()
                    .id(SharedString::from(format!("mood_chip_{i}")))
                    .px_3p5()
                    .h(self.spx(34.))
                    .rounded(px(8.))
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave(svec.clone(), title.clone(), cx);
                    }))
                    .child(*label),
            );
        }

        mood_bar = mood_bar
            .child(
                div()
                    .id("mood_tune_btn")
                    .px_3()
                    .h(self.spx(34.))
                    .rounded(px(8.))
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                    .child(icon(Icon::Sliders, self.s(13.0), theme::text_secondary()))
                    .child("Настроить"),
            )
            .child(
                div()
                    .id("home_refresh_btn")
                    .px_3()
                    .h(self.spx(34.))
                    .rounded(px(8.))
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload_current_page(cx);
                    }))
                    .child(icon(Icon::Refresh, self.s(13.0), theme::text_secondary()))
                    .child(if self.landing_refreshing {
                        "Обновляю..."
                    } else {
                        "Обновить"
                    }),
            );

        let is_lg = self.is_liquid_glass();
        let qtile_r = if is_lg {
            LgViewTokens::QUICK_TILE_RADIUS
        } else {
            6.0
        };
        let qtile_cov_r = if is_lg {
            LgViewTokens::QUICK_TILE_COVER_RADIUS
        } else {
            6.0
        };

        // 2. Responsive Spotify Quick-Access Grid (3 cols when wide, 2 cols when narrow!)
        let cols_per_row = if self.center_w() < self.s(560.0) { 2 } else { 3 };
        let mut quick_tiles: Vec<gpui::AnyElement> = Vec::with_capacity(6);

        // Tile 0: Моя волна
        quick_tiles.push(
            div()
                .id("qtile_wave")
                .group("qt_wave")
                .flex_1()
                .min_w_0()
                .h(self.spx(58.))
                .rounded(px(qtile_r))
                .overflow_hidden()
                .bg(rgba(0xffffff12))
                .hover(|s| s.bg(rgba(0xffffff22)))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .pr_3()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::Wave, cx);
                }))
                .child(
                    div()
                        .size(self.spx(58.))
                        .flex_shrink_0()
                        .rounded_l(px(qtile_cov_r))
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(rgb(0xffcc00), 0.0),
                            linear_color_stop(rgb(0xff6b00), 1.0),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Wave, self.s(24.0), theme::text_dark())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::white())
                        .child(self.wave_label()),
                )
                .child(
                    div()
                        .id("qtile_wave_play")
                        .flex_shrink_0()
                        .size(self.spx(34.))
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.8))
                        .shadow(soft_card_shadow())
                        .opacity(if default_wave_playing { 1.0 } else { 0.0 })
                        .group_hover("qt_wave", |s| s.opacity(1.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.start_default_wave(cx);
                        }))
                        .child(icon(
                            if default_wave_playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            },
                            self.s(14.0),
                            theme::text_on_accent(),
                        )),
                )
                .into_any_element(),
        );

        // Tile 1: Мне нравится
        quick_tiles.push(
            div()
                .id("qtile_likes")
                .group("qt_likes")
                .flex_1()
                .min_w_0()
                .h(self.spx(58.))
                .rounded(px(qtile_r))
                .overflow_hidden()
                .bg(rgba(0xffffff12))
                .hover(|s| s.bg(rgba(0xffffff22)))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .pr_3()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::Collection(CollectionTab::Likes), cx);
                }))
                .child(self.liked_gradient_cover_left_rounded(58.0, qtile_cov_r))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::white())
                        .child("Мне нравится"),
                )
                .child(
                    div()
                        .id("qtile_likes_play")
                        .flex_shrink_0()
                        .size(self.spx(34.))
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.8))
                        .shadow(soft_card_shadow())
                        .opacity(0.0)
                        .group_hover("qt_likes", |s| s.opacity(1.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.play_source(TrackSource::LikedAll, 0, false, cx);
                        }))
                        .child(icon(Icon::Play, self.s(14.0), theme::text_on_accent())),
                )
                .into_any_element(),
        );

        // Tiles 2..6: Top 4 user playlists
        for (idx, pl) in self.ui.playlists.iter().take(4).enumerate() {
            let owner = pl.owner_uid();
            let kind = pl.kind;
            let grp = SharedString::from(format!("qt_pl_{idx}"));
            let rmb_key = playlist_key(owner, kind);
            let display_title = self.item_display_name(&rmb_key, &pl.title);
            let rmb_orig = pl.title.clone();
            let rmb_cover = pl.cover_url(300);
            let wave_seed = format!("playlist:{owner}_{kind}");
            quick_tiles.push(
                div()
                    .id(SharedString::from(format!("qtile_pl_{idx}")))
                    .group(grp.clone())
                    .flex_1()
                    .min_w_0()
                    .h(self.spx(58.))
                    .rounded(px(qtile_r))
                    .overflow_hidden()
                    .bg(rgba(0xffffff12))
                    .hover(|s| s.bg(rgba(0xffffff22)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pr_3()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_lib_context_menu(
                                LibraryContextMenu {
                                    key: rmb_key.clone(),
                                    original_title: rmb_orig.clone(),
                                    cover_url: rmb_cover.clone(),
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
                    .child(self.cover_img_left_rounded(pl.cover_url(100), 58.0, qtile_cov_r))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(display_title),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("qtile_pl_play_{idx}")))
                            .flex_shrink_0()
                            .size(self.spx(34.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .active(|s| s.opacity(0.8))
                            .opacity(0.0)
                            .group_hover(grp, |s| s.opacity(1.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.play_playlist_by_id(owner, kind).await;
                                });
                                cx.notify();
                            }))
                            .child(icon(Icon::Play, self.s(14.0), theme::text_on_accent())),
                    )
                    .into_any_element(),
            );
        }

        let mut quick_grid = div().flex().flex_col().gap_2p5();
        let mut iter = quick_tiles.into_iter();
        while let Some(first) = iter.next() {
            let mut row = div().flex().gap_2p5().child(first);
            for _ in 1..cols_per_row {
                if let Some(el) = iter.next() {
                    row = row.child(el);
                } else {
                    row = row.child(div().flex_1().min_w_0());
                }
            }
            quick_grid = quick_grid.child(row);
        }

        let show_no_plus_banner = !self.is_youtube_only()
            && !self.auth_busy
            && self.ui.account.as_ref().is_some_and(|a| !a.has_active_plus());

        let no_plus_banner = if show_no_plus_banner {
            Some(
                div()
                    .px_4()
                    .py_2p5()
                    .rounded(px(self.lg_card_radius(10.)))
                    .bg(theme::with_alpha(theme::accent_gold(), 0.10))
                    .border_1()
                    .border_color(theme::with_alpha(theme::accent_gold(), 0.28))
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
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Star, self.s(15.0), theme::accent_gold()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(
                                        "Подписка Яндекс Плюс неактивна — часть треков и Lossless могут быть недоступны",
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("home_plus_profile_btn")
                            .flex_shrink_0()
                            .px_3()
                            .h(self.spx(28.))
                            .rounded_full()
                            .bg(theme::with_alpha(theme::accent_gold(), 0.20))
                            .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.32)))
                            .active(|s| s.opacity(0.8))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent_gold())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Profile, cx);
                            }))
                            .child("Профиль"),
                    ),
            )
        } else {
            None
        };

        let preset_row_opt = if !self.ui.settings.wave_presets.is_empty() {
            let mut preset_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if is_lg {
                            lg_secondary_ink()
                        } else {
                            theme::text_muted()
                        })
                        .pr_1()
                        .child("МОИ ПРЕСЕТЫ:"),
                );
            for (pi, pr) in self.ui.settings.wave_presets.iter().enumerate() {
                let pr_clone = pr.clone();
                let active_now = self.ui.wave_active
                    && (self.active_wave_preset_id.as_deref() == Some(pr.id.as_str())
                        || (self.active_wave_preset_id.is_none()
                            && self.active_wave_seeds == pr.seeds));
                preset_row = preset_row.child(
                    div()
                        .id(SharedString::from(format!("home_wp_{pi}")))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_3()
                        .h(self.spx(32.))
                        .rounded_full()
                        .bg(if active_now {
                            theme::with_alpha(theme::accent_gold(), 0.16)
                        } else {
                            theme::with_alpha(theme::accent_gold(), 0.08)
                        })
                        .border_1()
                        .border_color(if active_now {
                            theme::accent_gold()
                        } else {
                            theme::with_alpha(theme::accent_gold(), 0.22)
                        })
                        .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.17)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.launch_wave_preset(pr_clone.clone(), cx);
                        }))
                        .child(icon(Icon::StarFilled, self.s(12.0), theme::accent_gold()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .child(pr.name.clone()),
                        ),
                );
            }
            Some(preset_row)
        } else {
            None
        };

        let (lg_hero, mut body) = if is_lg {
            let mut hero_inner = div()
                .flex()
                .flex_col()
                .gap_4()
                .px_6()
                .pb_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(self.spx(28.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("Главная"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(lg_secondary_ink())
                                .child("Персональная волна, настроение и быстрый доступ"),
                        ),
                );
            if let Some(banner) = no_plus_banner {
                hero_inner = hero_inner.child(banner);
            }
            hero_inner = hero_inner.child(mood_bar);
            if let Some(prow) = preset_row_opt {
                hero_inner = hero_inner.child(prow);
            }
            (
                // Home already sits on the Liquid Glass shell's full-window ambient canvas.
                // Keep the floating-capsule clearance, but do not paint another hero scrim:
                // its opaque gradient ends at the home header bounds as a visible rectangle.
                Some(
                    div()
                        .w_full()
                        .pt(px(self.lg_hero_top_clearance()))
                        .child(hero_inner),
                ),
                div().flex().flex_col().gap_6().px_6().pb_8(),
            )
        } else {
            let mut classic = div().flex().flex_col().gap_6().px_6().pb_8();
            if let Some(banner) = no_plus_banner {
                classic = classic.child(banner);
            }
            classic = classic.child(mood_bar);
            if let Some(prow) = preset_row_opt {
                classic = classic.child(prow);
            }
            (None, classic)
        };

        body = body.child(quick_grid);

        // 3. Pre-parsed Landing blocks from Yandex Music API (ZERO JSON parsing per frame!)
        // Mount the New Year spruce strictly beside the compact top shelf ("Собираем для вас", 3 items)
        // so "Новые релизы" and all shelves below always keep 100% of the window width.
        if self.tree_visible && self.center_w() >= self.s(900.0) {
            let mut left_col = div().flex_1().min_w_0().flex().flex_col().gap_6();
            if let Some(ref err) = self.landing_error
                && self.landing_blocks.is_empty()
            {
                left_col = left_col.child(self.render_landing_error(err, cx));
            } else if self.landing_loaded {
                if let Some(first) = self.landing_blocks.first() {
                    left_col = left_col.child(self.render_home_block(0, first, cx));
                }
            } else {
                left_col = left_col.child(
                    div()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("Загружаю рекомендации..."),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap_6()
                    .child(left_col)
                    .child(self.render_holiday_tree_card(cx)),
            );
            if self.landing_loaded {
                for (bi, block) in self.landing_blocks.iter().enumerate().skip(1) {
                    body = body.child(self.render_home_block(bi, block, cx));
                }
            }
        } else {
            if self.tree_visible {
                body = body.child(
                    div()
                        .flex()
                        .justify_center()
                        .child(self.render_holiday_tree_card(cx)),
                );
            }
            if let Some(ref err) = self.landing_error
                && self.landing_blocks.is_empty()
            {
                body = body.child(self.render_landing_error(err, cx));
            } else if self.landing_loaded {
                for (bi, block) in self.landing_blocks.iter().enumerate() {
                    body = body.child(self.render_home_block(bi, block, cx));
                }
            } else {
                body = body.child(
                    div()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("Загружаю рекомендации..."),
                );
            }
        }

        if let Some(hero) = lg_hero {
            div().flex().flex_col().w_full().gap_4().child(hero).child(body)
        } else {
            body
        }
    }

    fn render_landing_error(&self, err: &str, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .p_4()
            .rounded(px(12.))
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
                            .child("Не удалось загрузить рекомендации"),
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
                    .id("home_landing_retry")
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
                        this.landing_loaded = false;
                        this.reload_current_page(cx);
                    }))
                    .child("Повторить"),
            )
    }

    fn render_holiday_tree_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::holiday_tree::{
            self, CANVAS_H, CANVAS_W, MAX_ORNAMENTS, ORNAMENTS, STAR_CENTER, STAR_SIZE, TreeHover,
        };

        let scale = self.ui_scale;
        let default_wave_playing = self.is_default_wave_active() && self.ui.is_playing;
        let artists = &self.holiday_tree_artists;
        let decorative_count = if artists.is_empty() {
            MAX_ORNAMENTS
        } else {
            artists.len().min(MAX_ORNAMENTS)
        };

        let mut scene = div()
            .relative()
            .w(px(CANVAS_W * scale))
            .h(px(CANVAS_H * scale))
            .child(holiday_tree::render_tree_backdrop(
                scale,
                self.anim_clock,
                default_wave_playing,
                self.ui.is_playing,
                decorative_count,
                self.holiday_tree_hover,
            ));

        // 1. Clickable "My Wave" star topper on the crooked tree crown
        let star_hovered = self.holiday_tree_hover == Some(TreeHover::Star);
        let star_left = (STAR_CENTER.0 - STAR_SIZE * 0.5) * scale;
        let star_top = (STAR_CENTER.1 - STAR_SIZE * 0.5) * scale;
        scene = scene.child(
            div()
                .id("holiday_tree_star")
                .absolute()
                .left(px(star_left))
                .top(px(star_top))
                .size(px(STAR_SIZE * scale))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    let next = if *hovered {
                        Some(TreeHover::Star)
                    } else if this.holiday_tree_hover == Some(TreeHover::Star) {
                        None
                    } else {
                        return;
                    };
                    if this.holiday_tree_hover != next {
                        this.holiday_tree_hover = next;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                .child(holiday_tree::render_wave_star(
                    scale,
                    self.anim_clock,
                    default_wave_playing,
                    star_hovered,
                ))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if default_wave_playing {
                            eq_bars(true, theme::text_dark(), self.s(11.0)).into_any_element()
                        } else {
                            icon(Icon::Wave, self.s(13.0), theme::text_dark()).into_any_element()
                        }),
                ),
        );

        // 2. Glossy artist baubles hanging across the tree canopy
        if !artists.is_empty() {
            for (idx, artist) in artists.iter().take(MAX_ORNAMENTS).enumerate() {
                let slot = ORNAMENTS[idx];
                let hovered = self.holiday_tree_hover == Some(TreeHover::Artist(idx));
                let active_artist_wave = self.ui.wave_active
                    && !artist.artist_id.is_empty()
                    && self.active_wave_seeds.len() == 1
                    && self.active_wave_seeds[0] == format!("artist:{}", artist.artist_id);
                let lift = if hovered { -1.5 } else { 0.0 };
                let d = slot.diameter;
                let inner = (d - 3.0).max(16.0);
                let left = (slot.x - d * 0.5) * scale;
                let top = (slot.y - d * 0.5 + lift) * scale;

                let art_id = artist.artist_id.clone();
                let art_name = artist.name.clone();
                let art_cover = artist.cover_url.clone();
                let rmb_id = artist.artist_id.clone();
                let rmb_name = artist.name.clone();
                let rmb_cover = artist.cover_url.clone();

                let body_el = if artist.cover_url.is_some() {
                    self.cover_img(artist.cover_url.clone(), inner, inner * 0.5)
                        .into_any_element()
                } else {
                    div()
                        .size(self.spx(inner))
                        .rounded_full()
                        .bg(linear_gradient(
                            140.0,
                            linear_color_stop(rgb(slot.rim_hex), 0.0),
                            linear_color_stop(theme::bg_card(), 1.0),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::white())
                        .child(holiday_tree::artist_initials(&artist.name))
                        .into_any_element()
                };

                let rim_color: gpui::Hsla = if active_artist_wave || hovered {
                    theme::accent_gold()
                } else {
                    theme::with_alpha(rgb(slot.rim_hex).into(), 0.78)
                };

                scene = scene.child(
                    div()
                        .id(SharedString::from(format!("holiday_bauble_{idx}")))
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .size(px(d * scale))
                        .rounded_full()
                        .border_1()
                        .border_color(rim_color)
                        .bg(theme::bg_recessed())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                            let target = TreeHover::Artist(idx);
                            let next = if *is_over {
                                Some(target)
                            } else if this.holiday_tree_hover == Some(target) {
                                None
                            } else {
                                return;
                            };
                            if this.holiday_tree_hover != next {
                                this.holiday_tree_hover = next;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                if !rmb_id.is_empty() {
                                    cx.stop_propagation();
                                    this.open_artist_context_menu(
                                        rmb_id.clone(),
                                        rmb_name.clone(),
                                        rmb_cover.clone(),
                                        ev.position,
                                        cx,
                                    );
                                }
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !art_id.is_empty() {
                                this.start_wave_full(
                                    vec![format!("artist:{art_id}")],
                                    format!("Похоже на {art_name}"),
                                    Some(format!("Ёлка • Волна по {art_name}")),
                                    art_cover.clone(),
                                    cx,
                                );
                            } else {
                                this.show_toast(format!(
                                    "Запускаю {} по {art_name}…",
                                    this.wave_label_acc()
                                ));
                                this.core.start_artist_wave_by_name(art_name.clone());
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .relative()
                                .size(self.spx(inner))
                                .rounded_full()
                                .overflow_hidden()
                                .child(body_el)
                                // Delicate curved specular highlight at upper-left of glass sphere
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(inner * 0.16 * scale))
                                        .top(px(inner * 0.10 * scale))
                                        .w(px(inner * 0.30 * scale))
                                        .h(px(inner * 0.13 * scale))
                                        .rounded_full()
                                        .bg(rgba(0xffffff33)),
                                )
                                .when(active_artist_wave && self.ui.is_playing, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .rounded_full()
                                            .bg(rgba(0x00000078))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(eq_bars(true, theme::accent_gold(), self.s(12.0))),
                                    )
                                }),
                        ),
                );
            }
        } else {
            for slot in ORNAMENTS.iter().take(decorative_count) {
                let d = slot.diameter;
                let left = (slot.x - d * 0.5) * scale;
                let top = (slot.y - d * 0.5) * scale;
                scene = scene.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .size(px(d * scale))
                        .rounded_full()
                        .border_1()
                        .border_color(rgba(0xffffff48))
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(rgb(slot.rim_hex), 0.0),
                            linear_color_stop(theme::bg_card(), 1.0),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Note, self.s(14.0), rgba(0xffffffcc).into())),
                );
            }
        }

        let active_bauble = artists.iter().find(|a| {
            self.ui.wave_active
                && !a.artist_id.is_empty()
                && self.active_wave_seeds.len() == 1
                && self.active_wave_seeds[0] == format!("artist:{}", a.artist_id)
        });

        let (caption_title, caption_sub, caption_accent) = match self.holiday_tree_hover {
            Some(TreeHover::Star) => (
                self.wave_label().to_string(),
                if default_wave_playing {
                    "Сейчас играет • клик — пауза".to_string()
                } else {
                    "Нажми на звезду, чтобы запустить".to_string()
                },
                true,
            ),
            Some(TreeHover::Artist(idx)) => match artists.get(idx) {
                Some(a) => (
                    a.name.clone(),
                    format!(
                        "{} • клик — {}",
                        holiday_tree::format_artist_badge(a.plays, a.from_history),
                        self.wave_label()
                    ),
                    false,
                ),
                None => (
                    "Новогодняя ёлка".to_string(),
                    format!("Клик по шарику — {} по артисту", self.wave_label()),
                    false,
                ),
            },
            None => {
                if let Some(a) = active_bauble {
                    (
                        format!("Волна • {}", a.name),
                        "Кликни другой шарик или звезду сверху".to_string(),
                        true,
                    )
                } else if default_wave_playing {
                    (
                        format!("Играет {}", self.wave_label()),
                        "Шарики — твои частые исполнители".to_string(),
                        true,
                    )
                } else if artists.is_empty() {
                    (
                        "Новогодняя ёлка".to_string(),
                        "Послушай треки — на ветках появятся любимые артисты".to_string(),
                        false,
                    )
                } else {
                    (
                        "Ёлка твоих хитов".to_string(),
                        format!("Звезда — {} • Шарики — Волна по артисту", self.wave_label()),
                        false,
                    )
                }
            }
        };

        div()
            .relative()
            .w(px((CANVAS_W + 12.0) * scale))
            .flex_shrink_0()
            .rounded(px(14.0))
            .bg(rgba(0xffffff06))
            .border_1()
            .border_color(rgba(0xffffff10))
            .px_1p5()
            .pt_1()
            .pb_2()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(scene)
            .child(
                div()
                    .w_full()
                    .h(self.spx(42.0))
                    .px_2p5()
                    .rounded(px(9.0))
                    .bg(rgba(0xffffff08))
                    .border_1()
                    .border_color(if caption_accent {
                        theme::with_alpha(theme::accent_gold(), 0.21)
                    } else {
                        rgba(0xffffff0c).into()
                    })
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if caption_accent {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child(caption_title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(self.spx(11.0))
                            .text_color(theme::text_secondary())
                            .child(caption_sub),
                    ),
            )
    }

    fn render_home_block(
        &self,
        bi: usize,
        block: &HomeBlock,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match block {
            HomeBlock::Playlists { title, items } => {
                let mut shelf_inner = div()
                    .flex()
                    .flex_shrink_0()
                    .min_w_full()
                    .gap_4()
                    .pb_2();
                if self.home_shelf_scrolls.get(bi).is_some() {
                    shelf_inner = shelf_inner.on_scroll(cx.listener(
                        move |this, ev: &gpui::ScrollEvent, _, cx| {
                            if let Some(s) = this.home_shelf_scrolls.get_mut(bi)
                                && s.on_wheel(ev)
                            {
                                this.trackpad_nav.note_horizontal_scroll();
                                cx.stop_propagation();
                                cx.notify();
                            }
                        },
                    ));
                }
                for (ei, pl) in items.iter().take(8).enumerate() {
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let grp = SharedString::from(format!("card_pl_{bi}_{ei}"));
                    let rmb_key = playlist_key(owner, kind);
                    let display_title = self.item_display_name(&rmb_key, &pl.title);
                    let track_count_label = if owner == 0 && pl.track_count == 0 {
                        "YouTube Music".to_string()
                    } else {
                        format!(
                            "{} {}",
                            pl.track_count,
                            theme::plural_ru(pl.track_count as i64, "трек", "трека", "треков")
                        )
                    };
                    let rmb_orig = pl.title.clone();
                    let rmb_cover = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");
                    let card_r = self.lg_card_radius(8.0);
                    let card_cov_r = self.lg_card_cover_radius(7.0);
                    let (card_pad, card_cov) = self.card_pad_and_cover(178.0);
                    shelf_inner = shelf_inner.child(
                        div()
                            .id(SharedString::from(format!("c_pl_{bi}_{ei}")))
                            .group(grp.clone())
                            .w(self.spx(178.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(self.spx(card_pad))
                            .rounded(px(card_r))
                            .bg(theme::bg_card())
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_lib_context_menu(
                                        LibraryContextMenu {
                                            key: rmb_key.clone(),
                                            original_title: rmb_orig.clone(),
                                            cover_url: rmb_cover.clone(),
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
                            .child(
                                div()
                                    .relative()
                                    .size(self.spx(card_cov))
                                    .shadow(soft_card_shadow())
                                    .child(self.cover_img(pl.cover_url(300), card_cov, card_cov_r))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("c_pl_play_{bi}_{ei}")))
                                            .absolute()
                                            .right_2()
                                            .bottom_2()
                                            .size(self.spx(42.))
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
                                                this.rt.spawn(async move {
                                                    c.play_playlist_by_id(owner, kind).await;
                                                });
                                                cx.notify();
                                            }))
                                            .child(icon(
                                                Icon::Play,
                                                self.s(18.0),
                                                theme::text_on_accent(),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_sm()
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
                                            .child(track_count_label),
                                    ),
                            ),
                    );
                }
                let mut shelf = div()
                    .id(SharedString::from(format!("shelf_pl_{bi}")))
                    .flex()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis();
                if let Some(scroll) = self.home_shelf_scrolls.get(bi) {
                    shelf = shelf.track_scroll(scroll);
                }
                shelf = shelf.child(shelf_inner);
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(title.clone()),
                    )
                    .child(shelf)
                    .into_any_element()
            }
            HomeBlock::Albums { title, items } => {
                let today = chrono::Local::now().date_naive();
                let all_n = items.len();
                let albums_n = items.iter().filter(|a| a.is_full_album()).count();
                let singles_n = items.iter().filter(|a| a.is_single()).count();
                let filtered: Vec<&noctune_api::Album> = items
                    .iter()
                    .filter(|a| self.new_releases_filter.matches(a))
                    .collect();

                let mut filter_chips = div().flex().flex_wrap().items_center().gap_1p5();
                for (flt, cnt) in [
                    (ReleaseFilter::All, all_n),
                    (ReleaseFilter::Albums, albums_n),
                    (ReleaseFilter::Singles, singles_n),
                ] {
                    let active = self.new_releases_filter == flt;
                    filter_chips = filter_chips.child(
                        div()
                            .id(SharedString::from(format!("nr_flt_{bi}_{}", flt.label())))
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
                                this.new_releases_filter = flt;
                                for (idx, blk) in this.landing_blocks.iter().enumerate() {
                                    if matches!(blk, HomeBlock::Albums { .. })
                                        && let Some(sc) = this.home_shelf_scrolls.get_mut(idx)
                                    {
                                        sc.reset();
                                    }
                                }
                                cx.notify();
                            }))
                            .child(format!("{} ({cnt})", flt.label())),
                    );
                }

                let expand_btn = div()
                    .id(SharedString::from(format!("nr_expand_{bi}")))
                    .px_3()
                    .h(self.spx(28.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.new_releases_expanded = !this.new_releases_expanded;
                        for (idx, blk) in this.landing_blocks.iter().enumerate() {
                            if matches!(blk, HomeBlock::Albums { .. })
                                && let Some(sc) = this.home_shelf_scrolls.get_mut(idx)
                            {
                                sc.reset();
                            }
                        }
                        cx.notify();
                    }))
                    .child(icon(Icon::Grid, self.s(12.0), theme::text_secondary()))
                    .child(if self.new_releases_expanded {
                        "Полкой"
                    } else {
                        "Все сеткой"
                    });

                let content = if filtered.is_empty() {
                    div()
                        .py_2()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("В этой категории пока нет новинок.")
                        .into_any_element()
                } else if self.new_releases_expanded {
                    let total_filtered = filtered.len();
                    let limit = self
                        .home_shelf_scrolls
                        .get(bi)
                        .map_or(DEFAULT_EXPANDED_GRID_LIMIT, |s| {
                            s.visible_limit.max(DEFAULT_EXPANDED_GRID_LIMIT)
                        });
                    let shown = total_filtered.min(limit);
                    let remaining = total_filtered.saturating_sub(shown);
                    let mut grid = div()
                        .id(SharedString::from(format!("shelf_nr_grid_{bi}")))
                        .flex()
                        .flex_wrap()
                        .gap_4()
                        .pb_2();
                    for (ei, alb) in filtered.iter().take(shown).enumerate() {
                        grid = grid.child(self.render_new_release_card(bi, ei, alb, today, cx));
                    }
                    if remaining > 0 {
                        let next_batch = remaining.min(DEFAULT_EXPANDED_GRID_LIMIT);
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(grid)
                            .child(
                                div().flex().justify_center().pt_1().child(
                                    div()
                                        .id(SharedString::from(format!("nr_show_more_{bi}")))
                                        .px_4()
                                        .h(self.spx(34.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| {
                                            s.bg(theme::bg_chip_hover()).text_color(theme::white())
                                        })
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.home_shelf_scrolls.len() <= bi {
                                                this.home_shelf_scrolls
                                                    .resize_with(bi + 1, SmoothScrollX::new);
                                            }
                                            if let Some(sc) = this.home_shelf_scrolls.get_mut(bi) {
                                                sc.show_more(
                                                    DEFAULT_EXPANDED_GRID_LIMIT,
                                                    total_filtered,
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child(format!(
                                            "Показать ещё {next_batch} (осталось {remaining})"
                                        )),
                                ),
                            )
                            .into_any_element()
                    } else {
                        grid.into_any_element()
                    }
                } else {
                    let scroll = self.home_shelf_scrolls.get(bi);
                    let scroll_left =
                        scroll.map_or(0.0, |s| (-f32::from(s.offset().x)).max(0.0));
                    let bounds_w = scroll.map_or(0.0, |s| f32::from(s.bounds().size.width));
                    let viewport_w = if bounds_w > 1.0 {
                        bounds_w
                    } else {
                        (self.center_w() - self.s(48.0)).max(self.s(320.0))
                    };
                    let (start_idx, end_idx, left_spacer_px, right_spacer_px) =
                        compute_horizontal_shelf_window(
                            filtered.len(),
                            scroll_left,
                            viewport_w,
                            self.s(NEW_RELEASES_CARD_W),
                            self.s(NEW_RELEASES_CARD_GAP),
                            NEW_RELEASES_SHELF_OVERSCAN,
                        );

                    let mut shelf_inner = div()
                        .flex()
                        .flex_shrink_0()
                        .min_w_full()
                        .gap_4()
                        .pb_2();
                    if scroll.is_some() {
                        shelf_inner = shelf_inner.on_scroll(cx.listener(
                            move |this, ev: &gpui::ScrollEvent, _, cx| {
                                if let Some(sc) = this.home_shelf_scrolls.get_mut(bi)
                                    && sc.on_wheel(ev)
                                {
                                    this.trackpad_nav.note_horizontal_scroll();
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            },
                        ));
                    }
                    if start_idx > 0 && left_spacer_px > 0.5 {
                        shelf_inner = shelf_inner
                            .child(div().w(px(left_spacer_px)).h(px(1.0)).flex_shrink_0());
                    }
                    for (offset, alb) in filtered[start_idx..end_idx].iter().enumerate() {
                        let ei = start_idx + offset;
                        shelf_inner = shelf_inner
                            .child(self.render_new_release_card(bi, ei, alb, today, cx));
                    }
                    if end_idx < filtered.len() && right_spacer_px > 0.5 {
                        shelf_inner = shelf_inner
                            .child(div().w(px(right_spacer_px)).h(px(1.0)).flex_shrink_0());
                    }

                    let mut shelf = div()
                        .id(SharedString::from(format!("shelf_nr_{bi}")))
                        .flex()
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis();
                    if let Some(sc) = scroll {
                        shelf = shelf.track_scroll(sc);
                    }
                    shelf.child(shelf_inner).into_any_element()
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(title.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(filter_chips)
                                    .child(expand_btn),
                            ),
                    )
                    .child(content)
                    .into_any_element()
            }
            HomeBlock::Chart { title, tracks } => {
                let single_col = self.center_w() < self.s(700.0);
                let src = TrackSource::HomeChart(bi);
                let grid = if single_col {
                    let mut col = div().w_full().min_w_0().flex().flex_col().gap_1();
                    for (i, tr) in tracks.iter().enumerate() {
                        col = col.child(self.render_compact_home_track(bi, tr, i, src, cx));
                    }
                    col
                } else {
                    let mut left_col = div().flex_1().min_w_0().flex().flex_col().gap_1();
                    let mut right_col = div().flex_1().min_w_0().flex().flex_col().gap_1();
                    let split = tracks.len().div_ceil(2);
                    for (i, tr) in tracks.iter().enumerate() {
                        let row_el = self.render_compact_home_track(bi, tr, i, src, cx);
                        if i < split {
                            left_col = left_col.child(row_el);
                        } else {
                            right_col = right_col.child(row_el);
                        }
                    }
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .gap_4()
                        .child(left_col)
                        .child(right_col)
                };
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(title.clone()),
                    )
                    .child(grid)
                    .into_any_element()
            }
        }
    }

    fn render_new_release_card(
        &self,
        bi: usize,
        ei: usize,
        alb: &noctune_api::Album,
        today: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let aid = alb.id.clone();
        let alb_id_play = alb.id.clone();
        let grp = SharedString::from(format!("card_nr_{bi}_{ei}"));
        let rmb_key = album_key(&alb.id);
        let display_title = self.item_display_name(&rmb_key, &alb.display_title());
        let rmb_orig = alb.title.clone();
        let rmb_cover = alb.cover_url(300);
        let wave_seed = format!("album:{}", alb.id);
        let is_fresh = alb.is_fresh_release(today, 30);
        let meta_line = match alb.release_date_short() {
            Some(d) => format!("{} • {d}", alb.kind_label()),
            None => alb.kind_label().to_string(),
        };

        let card_r = self.lg_card_radius(8.0);
        let card_cov_r = self.lg_card_cover_radius(7.0);
        let (card_pad, card_cov) = self.card_pad_and_cover(NEW_RELEASES_CARD_W);

        div()
            .id(SharedString::from(format!("c_nr_{bi}_{ei}")))
            .group(grp.clone())
            .w(self.spx(NEW_RELEASES_CARD_W))
            .flex_shrink_0()
            .overflow_hidden()
            .p(self.spx(card_pad))
            .rounded(px(card_r))
            .bg(theme::bg_card())
            .hover(|s| s.bg(theme::bg_card_hover()))
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap_2p5()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_lib_context_menu(
                        LibraryContextMenu {
                            key: rmb_key.clone(),
                            original_title: rmb_orig.clone(),
                            cover_url: rmb_cover.clone(),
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
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(alb.cover_url(300), card_cov, card_cov_r))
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
                    .child(
                        div()
                            .id(SharedString::from(format!("c_nr_play_{bi}_{ei}")))
                            .absolute()
                            .right_2()
                            .bottom_2()
                            .size(self.spx(42.))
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
                                let alb_id = alb_id_play.clone();
                                this.rt.spawn(async move {
                                    c.play_album_by_id(alb_id).await;
                                });
                                cx.notify();
                            }))
                            .child(icon(Icon::Play, self.s(18.0), theme::text_on_accent())),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_sm()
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
            )
    }

    pub(super) fn render_compact_home_track(
        &self,
        bi: usize,
        track: &Track,
        idx: usize,
        source: TrackSource,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_cur = self
            .ui
            .current_track
            .as_ref()
            .map(|t| t.id == track.id)
            .unwrap_or(false);
        let liked = self.ui.liked_ids.contains(&track.id);

        let mut chart_artists = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_xs()
            .text_color(theme::text_secondary());
        if track.artists.is_empty() {
            chart_artists = chart_artists.child(track.artist_names());
        } else {
            for (ai, art) in track.artists.iter().enumerate() {
                if ai > 0 {
                    chart_artists = chart_artists.child(div().flex_shrink_0().mr_1().child(","));
                }
                let aid = art.id.clone();
                chart_artists = chart_artists.child(
                    div()
                        .id(SharedString::from(format!("hc_art_{bi}_{idx}_{ai}")))
                        .min_w_0()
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

        let is_blocked_ym = self.is_track_blocked_by_ym(track);
        let red = theme::danger_red();
        let menu_open = self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.track.id == track.id && m.index == idx);

        let is_lg = self.is_liquid_glass();
        let row_r = if is_lg {
            LgViewTokens::TRACK_ROW_RADIUS
        } else {
            6.0
        };
        let row_cov_r = if is_lg {
            LgViewTokens::TRACK_ROW_COVER_RADIUS
        } else {
            5.0
        };

        div()
            .id(SharedString::from(format!("hchart_{bi}_{idx}")))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1p5()
            .rounded(px(row_r))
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
                    this.open_track_menu_from_source(source, idx, None, ev.position, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play_source(source, idx, false, cx);
            }))
            .child(
                div()
                    .w(self.spx(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if is_blocked_ym {
                        icon(Icon::Dislike, self.s(14.0), red).into_any_element()
                    } else if is_cur && self.ui.is_playing {
                        eq_bars(true, theme::accent_gold(), self.s(14.0))
                            .into_any_element()
                    } else {
                        div()
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("{}", idx + 1))
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .when(is_blocked_ym, |d| d.opacity(0.65))
                    .child(self.cover_img(track.cover_url(100), 44.0, row_cov_r)),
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
                                    .id(SharedString::from(format!("hc_tit_{bi}_{idx}")))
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
                            .when(is_blocked_ym, |d| d.child(self.blocked_track_badge()))
                            .when_some(
                                self.track_origin_badge(
                                    track,
                                    self.ui.current_track.as_ref().map(|t| t.id.as_str()),
                                ),
                                |d, (label, is_yt)| {
                                    d.child(self.render_source_pill(
                                        label,
                                        is_yt,
                                        label == "FLAC",
                                    ))
                                },
                            ),
                    )
                    .child(chart_artists),
            )
            .child(
                div()
                    .id(SharedString::from(format!("hchart_like_{bi}_{idx}")))
                    .flex_shrink_0()
                    .p_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_row_hover()))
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
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(format_mmss(track.duration_secs())),
            )
            .child(
                div()
                    .id(SharedString::from(format!("hchart_menu_{bi}_{idx}")))
                    .flex_shrink_0()
                    .p_1()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_chip()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_track_menu_from_source(source, idx, None, ev.position, cx);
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
    }

    pub(crate) fn render_source_pill(
        &self,
        label: impl Into<SharedString>,
        is_yt: bool,
        is_flac: bool,
    ) -> gpui::Div {
        if self.is_liquid_glass() {
            // Solid WCAG AA (>= 4.5:1) high-contrast pills over light/vibrant Liquid Glass surfaces.
            let (bg, border) = if is_flac {
                (rgb(0x065f46), rgb(0x047857))
            } else if is_yt {
                (rgb(0xb91c1c), rgb(0x991b1b))
            } else {
                (rgb(0x92400e), rgb(0xb45309))
            };
            return div()
                .flex_shrink_0()
                .px_1p5()
                .py(px(1.))
                .rounded(px(4.))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_size(self.spx(10.0))
                .line_height(self.spx(12.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::white())
                .whitespace_nowrap()
                .child(label.into());
        }
        let color = if is_flac {
            theme::badge_green()
        } else if is_yt {
            theme::danger_red()
        } else {
            theme::accent_gold()
        };
        div()
            .flex_shrink_0()
            .px_1p5()
            .py(px(1.))
            .rounded(px(4.))
            .bg(theme::with_alpha(color, 0.16))
            .border_1()
            .border_color(theme::with_alpha(color, 0.42))
            .text_size(self.spx(10.0))
            .line_height(self.spx(12.0))
            .font_weight(FontWeight::BOLD)
            .text_color(color)
            .whitespace_nowrap()
            .child(label.into())
    }

    pub(super) fn render_unified_search_body(
        &self,
        unified: &UnifiedSearchResponse,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let is_lg = self.is_liquid_glass();
        let card_r = self.lg_card_radius(8.0);
        let card_cov_r = self.lg_card_cover_radius(6.0);
        let row_r = if is_lg {
            LgViewTokens::TRACK_ROW_RADIUS
        } else {
            8.0
        };
        let row_cov_r = if is_lg {
            LgViewTokens::TRACK_ROW_COVER_RADIUS
        } else {
            5.0
        };
        let mut col = div().flex().flex_col().gap_5();
        let show_other_sections = self.search_tab == SearchTab::All;
        let track_limit = if self.search_tab == SearchTab::Tracks {
            usize::MAX
        } else {
            12
        };
        let mut any_results = false;

        if show_other_sections && !unified.artists.is_empty() {
            any_results = true;
            let mut grid = div().flex().flex_wrap().gap_4();
            let (art_pad, art_cov) = self.card_pad_and_cover(148.0);
            for (i, a) in unified.artists.iter().take(6).enumerate() {
                let aid = a.id.clone();
                let is_yt = aid.starts_with("yt:");
                let rmb_id = a.id.clone();
                let rmb_name = a.name.clone();
                let rmb_cov = a.cover_url(300);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("us_art_{i}")))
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
                        .child(self.cover_img(a.cover_url(200), art_cov, art_cov * 0.5))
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
                                        .child(a.name.clone()),
                                )
                                .when(is_yt && !self.is_youtube_only(), |d| {
                                    d.child(self.render_source_pill("YT", true, false))
                                }),
                        ),
                );
            }
            let mut hdr = div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_lg().font_weight(FontWeight::BOLD).child("Исполнители"));
            if unified.artists.len() > 6 {
                hdr = hdr.child(
                    div()
                        .id("us_more_artists")
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page_anim = 0.0;
                            this.center_scroll.reset();
                            this.search_tab = SearchTab::Artists;
                            this.submit_search(cx);
                        }))
                        .child("Все ›"),
                );
            }
            col = col.child(div().flex().flex_col().gap_3().child(hdr).child(grid));
        }

        let active_tracks: Vec<_> = unified
            .tracks
            .iter()
            .filter_map(|group| group.active_track().map(|track| (group, track)))
            .collect();

        if !active_tracks.is_empty() {
            any_results = true;
            let active_id = self.ui.current_track.as_ref().map(|t| t.id.as_str());
            let mut list = div().flex().flex_col().gap_1();

            for (i, &(group, track)) in active_tracks.iter().take(track_limit).enumerate() {
                let is_cur = active_id == Some(track.id.as_str());
                let is_yt_selected =
                    matches!(group.selected_source, CoreTrackSource::YouTube { .. });
                let is_blocked_ym = !is_yt_selected && self.is_track_blocked_by_ym(track);
                let liked = self.ui.liked_ids.contains(&track.id);
                let can_switch = group.can_switch_source();
                let canonical_key = group.canonical_key.clone();
                let ver_track = group.ym_track.clone().unwrap_or_else(|| track.clone());
                let menu_open = self
                    .context_menu
                    .as_ref()
                    .is_some_and(|m| m.track.id == track.id && m.index == i);

                let lossless_selected =
                    self.ui.settings.quality == noctune_api::AudioQuality::Lossless;
                let group_badge_label: &str = if !lossless_selected && group.badge == "FLAC · YT" {
                    "YM · YT"
                } else if !lossless_selected && group.badge == "FLAC" {
                    "YM"
                } else {
                    group.badge
                };
                let badge_is_flac = lossless_selected && group_badge_label.contains("FLAC");
                let badge_is_yt = is_yt_selected || group_badge_label == "YT";
                let show_group_badge = !(self.is_youtube_only() && group.badge == "YT");
                let origin_pill = self.track_origin_badge(track, active_id);

                let red = theme::danger_red();
                let row = div()
                    .id(SharedString::from(format!("us_tr_{i}")))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(row_r))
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
                                TrackSource::Search,
                                i,
                                None,
                                ev.position,
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::Search, i, false, cx);
                    }))
                    .child(
                        div()
                            .w(self.spx(22.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if is_blocked_ym {
                                icon(Icon::Dislike, self.s(14.0), red).into_any_element()
                            } else if is_cur && self.ui.is_playing {
                                eq_bars(true, theme::accent_gold(), self.s(14.0))
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if is_cur {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .child(format!("{}", i + 1))
                                    .into_any_element()
                            }),
                    )
                    .child(self.cover_img(track.cover_url(100), 40.0, row_cov_r))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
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
                                    .when(show_group_badge, |d| {
                                        d.child(self.render_source_pill(
                                            group_badge_label,
                                            badge_is_yt,
                                            badge_is_flac,
                                        ))
                                    })
                                    .when_some(origin_pill, |d, (lbl, o_yt)| {
                                        if matches!(lbl, "ЯМ → YT" | "ЯМ · UNCUT" | "YT FALLBACK" | "YT UNCUT") {
                                            d.child(self.render_source_pill(lbl, o_yt, false))
                                        } else {
                                            d
                                        }
                                    })
                                    .when(is_blocked_ym, |d| d.child(self.blocked_track_badge())),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(if track.album_title().is_empty() {
                                        track.artist_names()
                                    } else {
                                        format!("{} · {}", track.artist_names(), track.album_title())
                                    }),
                            ),
                    )
                    .when(can_switch, |d| {
                        let key_for_click = canonical_key.clone();
                        d.child(
                            div()
                                .id(SharedString::from(format!("us_sw_{i}")))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .p(px(2.))
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .border_1()
                                .border_color(theme::hairline())
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.switch_unified_source(&key_for_click, cx);
                                }))
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_full()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .bg(if !is_yt_selected {
                                            theme::accent_gold()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_color(if !is_yt_selected {
                                            theme::text_on_accent()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child("YM"),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_full()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .bg(if is_yt_selected {
                                            theme::danger_red()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_color(if is_yt_selected {
                                            theme::white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child("YT"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("us_ytver_{i}")))
                            .flex_shrink_0()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .cursor_pointer()
                            .text_size(self.spx(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_yt_versions(ver_track.clone(), cx);
                            }))
                            .child(if self.is_youtube_only() {
                                "Версии"
                            } else {
                                "Версии YT"
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("us_like_{i}")))
                            .flex_shrink_0()
                            .p_1p5()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_like_from_source(TrackSource::Search, i);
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
                            .flex_shrink_0()
                            .w(self.spx(42.))
                            .text_right()
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format_mmss(track.duration_secs())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("us_more_{i}")))
                            .flex_shrink_0()
                            .p_1()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_track_menu_from_source(
                                        TrackSource::Search,
                                        i,
                                        None,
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
                    );

                list = list.child(row);
            }

            let mut hdr = div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_lg().font_weight(FontWeight::BOLD).child("Треки"))
                        .when(!self.is_youtube_only(), |d| {
                            d.child(self.render_source_pill("YM + YT", false, false))
                        }),
                );
            if self.search_tab == SearchTab::All && active_tracks.len() > track_limit {
                hdr = hdr.child(
                    div()
                        .id("us_more_tracks")
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page_anim = 0.0;
                            this.center_scroll.reset();
                            this.search_tab = SearchTab::Tracks;
                            this.submit_search(cx);
                        }))
                        .child(format!("Все ({}) ›", active_tracks.len())),
                );
            }
            col = col.child(div().flex().flex_col().gap_2().child(hdr).child(list));
            if self.search_tab == SearchTab::Tracks
                && !self.search_exhausted
                && let Some(tb) = self
                    .search_result
                    .as_ref()
                    .and_then(|sr| sr.tracks.as_ref())
                && tb.has_more(self.search_page)
            {
                let loaded = active_tracks.len();
                let total = tb.total as usize;
                col = col.child(
                    div().pt_1().flex().child(
                        div()
                            .id("us_search_load_more_btn")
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
                            } else if total > loaded {
                                format!("Загрузить ещё ({loaded} из {total})")
                            } else {
                                format!("Загрузить ещё ({loaded})")
                            }),
                    ),
                );
            }
        }

        if show_other_sections && !unified.albums.is_empty() {
            any_results = true;
            let mut grid = div().flex().flex_wrap().gap_4();
            for (i, alb) in unified.albums.iter().take(8).enumerate() {
                let aid = alb.id.clone();
                let is_yt = aid.starts_with("yt:");
                let rmb_key = album_key(&alb.id);
                let display_title = self.item_display_name(&rmb_key, &alb.title);
                let rmb_orig = alb.title.clone();
                let rmb_cov = alb.cover_url(300);
                let wave_seed = format!("album:{}", alb.id);
                let meta_line = match (alb.year, alb.track_count) {
                    (Some(y), Some(n)) if n > 0 => format!("{y} · {n} треков"),
                    (Some(y), _) => y.to_string(),
                    (_, Some(n)) if n > 0 => format!("{n} треков"),
                    _ => {
                        if is_yt {
                            "YouTube Music".to_string()
                        } else {
                            "Альбом".to_string()
                        }
                    }
                };
                let (alb_pad, alb_cov) = self.card_pad_and_cover(164.0);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("us_alb_{i}")))
                        .w(self.spx(164.))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .p(self.spx(alb_pad))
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
                        .child(self.cover_img(alb.cover_url(200), alb_cov, card_cov_r))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(display_title),
                                )
                                .when(is_yt && !self.is_youtube_only(), |d| {
                                    d.child(self.render_source_pill("YT", true, false))
                                }),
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
            let mut hdr = div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_lg().font_weight(FontWeight::BOLD).child("Альбомы"));
            if unified.albums.len() > 8 {
                hdr = hdr.child(
                    div()
                        .id("us_more_albums")
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page_anim = 0.0;
                            this.center_scroll.reset();
                            this.search_tab = SearchTab::Albums;
                            this.submit_search(cx);
                        }))
                        .child("Все ›"),
                );
            }
            col = col.child(div().flex().flex_col().gap_3().child(hdr).child(grid));
        }

        if show_other_sections && !unified.playlists.is_empty() {
            any_results = true;
            let mut grid = div().flex().flex_wrap().gap_4();
            for (i, pl) in unified.playlists.iter().take(8).enumerate() {
                let owner = pl.owner_uid();
                let kind = pl.kind;
                let is_yt = owner == 0 || pl.is_hybrid_or_youtube();
                let rmb_key = playlist_key(owner, kind);
                let display_title = self.item_display_name(&rmb_key, &pl.title);
                let rmb_orig = pl.title.clone();
                let rmb_cov = pl.cover_url(300);
                let wave_seed = format!("playlist:{owner}_{kind}");
                let (pl_pad, pl_cov) = self.card_pad_and_cover(164.0);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("us_pl_{i}")))
                        .w(self.spx(164.))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .p(self.spx(pl_pad))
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
                        .child(self.cover_img(pl.cover_url(200), pl_cov, card_cov_r))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(display_title),
                                )
                                .when(is_yt && !self.is_youtube_only(), |d| {
                                    d.child(self.render_source_pill("YT", true, false))
                                }),
                        ),
                );
            }
            let mut hdr = div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_lg().font_weight(FontWeight::BOLD).child("Плейлисты"));
            if unified.playlists.len() > 8 {
                hdr = hdr.child(
                    div()
                        .id("us_more_playlists")
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page_anim = 0.0;
                            this.center_scroll.reset();
                            this.search_tab = SearchTab::Playlists;
                            this.submit_search(cx);
                        }))
                        .child("Все ›"),
                );
            }
            col = col.child(div().flex().flex_col().gap_3().child(hdr).child(grid));
        }

        if !any_results {
            col = col.child(
                div()
                    .text_sm()
                    .text_color(theme::text_secondary())
                    .child("Ничего не найдено"),
            );
        }

        col
    }
}

#[cfg(test)]
mod home_shelf_virtualization_tests {
    use super::{
        compute_horizontal_shelf_window, NEW_RELEASES_CARD_GAP, NEW_RELEASES_CARD_W,
        NEW_RELEASES_SHELF_OVERSCAN,
    };

    fn rendered_flex_row_width(
        start_idx: usize,
        end_idx: usize,
        left_spacer_px: f32,
        right_spacer_px: f32,
        card_w: f32,
        gap: f32,
    ) -> f32 {
        let mut widths = Vec::new();
        if start_idx > 0 && left_spacer_px > 0.0 {
            widths.push(left_spacer_px);
        }
        for _ in start_idx..end_idx {
            widths.push(card_w);
        }
        if right_spacer_px > 0.0 {
            widths.push(right_spacer_px);
        }
        if widths.is_empty() {
            return 0.0;
        }
        widths.iter().sum::<f32>() + (widths.len() - 1) as f32 * gap
    }

    #[test]
    fn empty_and_small_shelves_do_not_emit_spacers() {
        assert_eq!(
            compute_horizontal_shelf_window(0, 0.0, 1000.0, 178.0, 16.0, 4),
            (0, 0, 0.0, 0.0)
        );
        assert_eq!(
            compute_horizontal_shelf_window(1, 0.0, 1000.0, 178.0, 16.0, 4),
            (0, 1, 0.0, 0.0)
        );
        assert_eq!(
            compute_horizontal_shelf_window(5, 0.0, 1000.0, 178.0, 16.0, 4),
            (0, 5, 0.0, 0.0)
        );
    }

    #[test]
    fn first_frame_renders_only_visible_window_plus_overscan() {
        let total = 100;
        let (start, end, left, right) = compute_horizontal_shelf_window(
            total,
            0.0,
            1000.0,
            NEW_RELEASES_CARD_W,
            NEW_RELEASES_CARD_GAP,
            NEW_RELEASES_SHELF_OVERSCAN,
        );
        assert_eq!(start, 0);
        assert_eq!(end, 10);
        assert_eq!(left, 0.0);
        assert!(right > 0.0);

        let expected_total_w =
            total as f32 * NEW_RELEASES_CARD_W + (total - 1) as f32 * NEW_RELEASES_CARD_GAP;
        let actual_w = rendered_flex_row_width(
            start,
            end,
            left,
            right,
            NEW_RELEASES_CARD_W,
            NEW_RELEASES_CARD_GAP,
        );
        assert!((actual_w - expected_total_w).abs() < 0.01);
    }

    #[test]
    fn scrolling_across_entire_shelf_preserves_exact_width_and_card_positions() {
        let total = 100;
        let card_w = NEW_RELEASES_CARD_W;
        let gap = NEW_RELEASES_CARD_GAP;
        let stride = card_w + gap;
        let expected_total_w = total as f32 * stride - gap;
        let vp_w = 1000.0;

        for step in 0..=200 {
            let scroll_left = step as f32 * 100.0;
            let (start, end, left, right) = compute_horizontal_shelf_window(
                total,
                scroll_left,
                vp_w,
                card_w,
                gap,
                NEW_RELEASES_SHELF_OVERSCAN,
            );
            assert!(start < end && end <= total);
            assert!(
                end - start <= 16,
                "rendered count {} too high at scroll_left={scroll_left}",
                end - start
            );

            // Exact total flex row width regardless of scroll position
            let actual_w = rendered_flex_row_width(start, end, left, right, card_w, gap);
            assert!(
                (actual_w - expected_total_w).abs() < 0.05,
                "width mismatch at scroll_left={scroll_left}: got {actual_w}, expected {expected_total_w}"
            );

            // Exact x-coordinate of the first rendered card
            let first_card_x = if start > 0 { left + gap } else { 0.0 };
            let expected_first_x = start as f32 * stride;
            assert!(
                (first_card_x - expected_first_x).abs() < 0.05,
                "card[{start}] x mismatch at scroll_left={scroll_left}: got {first_card_x}, expected {expected_first_x}"
            );
        }
    }

    #[test]
    fn clamps_negative_nan_and_past_end_scroll_offsets_and_handles_ui_scale() {
        let total = 100;
        let scale = 1.25;
        let card_w = NEW_RELEASES_CARD_W * scale;
        let gap = NEW_RELEASES_CARD_GAP * scale;
        let stride = card_w + gap;
        let expected_total_w = total as f32 * stride - gap;

        // Negative & NaN clamp to left edge
        let neg = compute_horizontal_shelf_window(total, -500.0, 900.0, card_w, gap, 3);
        let nan = compute_horizontal_shelf_window(total, f32::NAN, 900.0, card_w, gap, 3);
        let zero = compute_horizontal_shelf_window(total, 0.0, 900.0, card_w, gap, 3);
        assert_eq!(neg, zero);
        assert_eq!(nan, zero);

        // Huge scroll clamps to right edge with right_spacer == 0 and exact total width
        let (start, end, left, right) =
            compute_horizontal_shelf_window(total, 999_999.0, 900.0, card_w, gap, 3);
        assert_eq!(end, total);
        assert_eq!(right, 0.0);
        assert!(start < total);
        let actual_w = rendered_flex_row_width(start, end, left, right, card_w, gap);
        assert!((actual_w - expected_total_w).abs() < 0.05);

        // Zero viewport & zero overscan still yield valid non-empty window
        let (s0, e0, l0, r0) = compute_horizontal_shelf_window(total, 0.0, 0.0, card_w, gap, 0);
        assert_eq!((s0, e0, l0), (0, 1, 0.0));
        assert!((rendered_flex_row_width(s0, e0, l0, r0, card_w, gap) - expected_total_w).abs() < 0.05);
    }
}
