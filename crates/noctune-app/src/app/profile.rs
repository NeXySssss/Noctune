use super::liquid_glass_views::lg_tabular_nums;
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::soft_card_shadow;
use chrono::{DateTime, Datelike, Local, TimeZone, Utc};
use gpui::{
    div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, Context, FontWeight,
    ObjectFit, SharedString,
};
use noctune_api::SubscriptionSummary;

const RU_MONTHS_GEN: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

fn format_ru_date_from_utc(dt_utc: DateTime<Utc>) -> String {
    let local = dt_utc.with_timezone(&Local);
    let month = RU_MONTHS_GEN
        .get(local.month0() as usize)
        .copied()
        .unwrap_or("");
    format!("{} {} {}", local.day(), month, local.year())
}

fn format_ru_date(iso: &str) -> Option<String> {
    let parsed = DateTime::parse_from_rfc3339(iso).ok()?;
    Some(format_ru_date_from_utc(parsed.with_timezone(&Utc)))
}

fn format_unix_date_with_days(ts: u64, now: DateTime<Utc>) -> Option<String> {
    let dt = Utc.timestamp_opt(i64::try_from(ts).ok()?, 0).single()?;
    let date = format_ru_date_from_utc(dt);
    let diff_secs = (dt - now).num_seconds();
    if diff_secs < 0 {
        Some(format!("{date} · истёк"))
    } else {
        let days = (diff_secs + 43_199) / 86_400;
        if days > 0 {
            Some(format!("{date} ({days} дн.)"))
        } else {
            Some(date)
        }
    }
}

fn format_days_remaining(iso: &str, now: DateTime<Utc>) -> Option<(i64, String)> {
    let target = DateTime::parse_from_rfc3339(iso).ok()?.with_timezone(&Utc);
    let diff_secs = (target - now).num_seconds();
    if diff_secs < 0 {
        return Some((-1, "истекла".to_string()));
    }
    let days = (diff_secs + 43_199) / 86_400;
    let label = if days == 0 {
        "истекает сегодня".to_string()
    } else {
        let word = theme::plural_ru(days, "день", "дня", "дней");
        format!("осталось {days} {word}")
    };
    Some((days, label))
}

fn format_price(amount: f64, currency: &str) -> Option<String> {
    if !amount.is_finite() || amount <= 0.0 {
        return None;
    }
    let num = if (amount.fract()).abs() < 0.005 {
        format!("{:.0}", amount)
    } else {
        format!("{:.2}", amount)
    };
    let cur = currency.trim().to_uppercase();
    let out = match cur.as_str() {
        "RUB" | "RUR" => format!("{num} ₽"),
        "USD" => format!("${num}"),
        "EUR" => format!("€{num}"),
        "KZT" => format!("{num} ₸"),
        "BYN" => format!("{num} Br"),
        "" => num,
        _ => format!("{num} {cur}"),
    };
    Some(out)
}

fn format_duration_days(days: u32) -> Option<String> {
    match days {
        0 => None,
        28..=31 => Some("в месяц".into()),
        88..=93 => Some("за 3 мес.".into()),
        175..=186 => Some("за 6 мес.".into()),
        360..=370 => Some("в год".into()),
        n => {
            let word = theme::plural_ru(i64::from(n), "день", "дня", "дней");
            Some(format!("на {n} {word}"))
        }
    }
}

fn humanize_plus_option(slug: &str) -> String {
    match slug.trim().to_ascii_lowercase().as_str() {
        "bookmate" => "Яндекс Книги (Букмейт)".into(),
        "lumen" => "Опция Плюса (Lumen)".into(),
        "kids" | "plus_kids" => "Детям".into(),
        "amediateka" => "Амедиатека".into(),
        "more" | "more_tv" => "more.tv".into(),
        "kinopoisk" => "Кинопоиск".into(),
        "start" => "START".into(),
        "s7" | "travel" => "Путешественникам".into(),
        "plus_multi" => "Плюс Мульти".into(),
        "music" => "Яндекс Музыка".into(),
        other if !other.is_empty() => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
        _ => String::new(),
    }
}

fn vendor_label(vendor: &str) -> String {
    match vendor.trim() {
        "Yandex" => "Яндекс".into(),
        "Apple" => "App Store".into(),
        "Google" => "Google Play".into(),
        other => other.to_string(),
    }
}

fn humanize_auth_method(raw: &str) -> &str {
    match raw.trim() {
        "" | "OAuth-токен" => "Вход по токену",
        "Magic QR (Passport)" => "QR-код (Яндекс ID)",
        "OAuth (автообновление)" => "Яндекс ID (автообновление)",
        other => other,
    }
}

struct YtProfileSummary {
    yt_authed: bool,
    yt_is_premium: bool,
    display_name: String,
    handle: String,
    status_text: String,
    badge_text: &'static str,
    badge_color: gpui::Hsla,
}

struct SubscriptionCardData {
    headline: String,
    subtext: Option<String>,
    countdown_badge: Option<(String, gpui::Hsla)>,
    tiles: Vec<(&'static str, String, gpui::Hsla)>,
}

impl NoctuneApp {
    pub(super) fn page_opacity(&self) -> f32 {
        let start = if self.page == Page::Profile { 0.0 } else { 0.5 };
        start + (1.0 - start) * theme::smoothstep(self.page_anim)
    }

    pub(super) fn profile_enter_offset(&self, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return 0.0;
        }
        if self.page == Page::Profile {
            self.s(12.0) * (1.0 - theme::smoothstep(self.page_anim))
        } else {
            0.0
        }
    }

    pub(super) fn trigger_profile_refresh(&mut self, cx: &mut Context<Self>) {
        if self.profile_refreshing {
            return;
        }
        self.profile_refreshing = true;
        let core = self.core.clone();
        self.rt.spawn(async move {
            let _ = core.refresh_account_status().await;
        });
        cx.notify();
    }

    fn trigger_yt_login_flow(&mut self, cx: &mut Context<Self>) {
        if self.yt_auth_busy {
            return;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let browsers =
                tokio::task::spawn_blocking(noctune_core::detect_installed_browsers)
                    .await
                    .unwrap_or_default();
            let _ = tx.send(browsers);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(browsers) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    let has_browsers = !browsers.is_empty();
                    this.yt_detected_browsers = browsers;
                    if has_browsers {
                        this.yt_login_from_browser(None, cx);
                    } else {
                        this.yt_auth_show_manual = true;
                        this.navigate(Page::Settings, cx);
                        this.show_toast("Войди в YouTube Music в разделе настроек");
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn profile_info_tile(
        &self,
        label: &'static str,
        value: String,
        value_col: gpui::Hsla,
    ) -> gpui::Div {
        let tile_r = self.lg_card_cover_radius(10.0);
        div()
            .flex_1()
            .min_w(self.spx(148.))
            .overflow_hidden()
            .p_3p5()
            .rounded(px(tile_r))
            .bg(theme::bg_recessed())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_size(self.spx(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .child(label),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(value_col)
                    .child(value),
            )
    }

    fn profile_stat_card(
        &self,
        id: &'static str,
        ic: Icon,
        label: &'static str,
        count: usize,
        tab: CollectionTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let accent = theme::accent_gold();
        let is_lg = self.is_liquid_glass();
        let stat_card_r = self.lg_card_radius(12.0);
        div()
            .id(id)
            .flex_1()
            .min_w(self.spx(136.))
            .p_4()
            .rounded(px(stat_card_r))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
            .hover(|s| s.bg(theme::bg_card_hover()))
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap_2()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.navigate(Page::Collection(tab), cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(icon(ic, self.s(15.0), accent))
                    .child(
                        div()
                            .text_size(self.spx(11.0))
                            .text_color(theme::text_muted())
                            .child("→"),
                    ),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(theme::white())
                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                    .child(count.to_string()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(label),
            )
    }

    fn profile_library_grid(&self, is_yt_only: bool, cx: &mut Context<Self>) -> gpui::Div {
        let (likes_id, pl_id, alb_id, art_id, off_id) = if is_yt_only {
            (
                "prof_yt_stat_likes",
                "prof_yt_stat_pl",
                "prof_yt_stat_alb",
                "prof_yt_stat_art",
                "prof_yt_stat_off",
            )
        } else {
            (
                "prof_stat_likes",
                "prof_stat_pl",
                "prof_stat_alb",
                "prof_stat_art",
                "prof_stat_off",
            )
        };
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(self.profile_stat_card(
                likes_id,
                Icon::HeartFilled,
                "Любимые треки",
                self.ui.liked_tracks.len(),
                CollectionTab::Likes,
                cx,
            ))
            .child(self.profile_stat_card(
                pl_id,
                Icon::Playlist,
                "Плейлисты",
                self.ui.playlists.len(),
                CollectionTab::Playlists,
                cx,
            ))
            .child(self.profile_stat_card(
                alb_id,
                Icon::Disc,
                "Альбомы",
                self.ui.liked_albums.len(),
                CollectionTab::Albums,
                cx,
            ))
            .child(self.profile_stat_card(
                art_id,
                Icon::Artist,
                "Исполнители",
                self.ui.liked_artists.len(),
                CollectionTab::Artists,
                cx,
            ))
            .child(self.profile_stat_card(
                off_id,
                Icon::Offline,
                "Офлайн-треки",
                self.ui.offline_tracks.len(),
                CollectionTab::Offline,
                cx,
            ))
    }

    fn profile_page_shell(&self, hero_card: gpui::Div, sections: Vec<gpui::Div>) -> gpui::Div {
        if self.is_liquid_glass() {
            let hero_band = self.lg_hero_band(
                self.cur_header_tint,
                div().px_6().pb_1().child(hero_card),
            );
            div()
                .flex()
                .flex_col()
                .gap_5()
                .pb_8()
                .child(hero_band)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_5()
                        .px_6()
                        .children(sections),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap_5()
                .px_6()
                .pb_8()
                .child(hero_card)
                .children(sections)
        }
    }

    fn yt_profile_summary(&self) -> YtProfileSummary {
        let yt = &self.ui.settings.yt_music;
        let yt_authed = self.is_yt_authenticated();
        let yt_is_premium = yt_authed && yt.account_is_premium;
        let display_name = if !yt.account_name.trim().is_empty() {
            yt.account_name.trim().to_string()
        } else if yt_authed {
            "Аккаунт YouTube Music".to_string()
        } else {
            "Гость YouTube Music".to_string()
        };
        let handle = yt.account_handle.trim().to_string();
        let status_text = if self.yt_status_text.trim().is_empty() {
            self.ui.yt_transport_status.ui_label().to_string()
        } else {
            self.yt_status_text.clone()
        };
        let (badge_text, badge_color) = if yt_is_premium {
            ("YouTube Premium", theme::accent_gold())
        } else if yt_authed {
            ("Авторизован", theme::badge_green())
        } else {
            ("Гость", theme::text_secondary())
        };
        YtProfileSummary {
            yt_authed,
            yt_is_premium,
            display_name,
            handle,
            status_text,
            badge_text,
            badge_color,
        }
    }

    fn yt_avatar_circle(&self, size_px: f32, display_name: &str) -> gpui::Div {
        let sz = self.s(size_px);
        let rad = sz * 0.5;
        let url_str = self.ui.settings.yt_music.account_avatar_url.trim();
        let initial = display_name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "Y".into());
        let base = div()
            .size(px(sz))
            .flex_shrink_0()
            .rounded_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        if !url_str.is_empty() {
            if let Some(path) = self.cover_paths.get(url_str) {
                return base.bg(theme::bg_card_hover()).child(
                    img(path.clone())
                        .size(px(sz))
                        .rounded(px(rad))
                        .object_fit(ObjectFit::Cover),
                );
            }
            if self.requested_covers.borrow_mut().insert(url_str.to_string()) {
                self.pending_covers.borrow_mut().push(url_str.to_string());
            }
        }
        base.bg(theme::danger_red())
            .text_size(px((sz * 0.44).clamp(10.0, 38.0)))
            .font_weight(FontWeight::BOLD)
            .text_color(theme::white())
            .child(initial)
    }

    fn yt_action_buttons(
        &self,
        id_prefix: &'static str,
        yt_authed: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = theme::text_on_accent();
        let mut row = div().flex().flex_wrap().items_center().gap_2();
        if yt_authed {
            row = row
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}_import_lib_btn")))
                        .px_3p5()
                        .h(self.spx(34.))
                        .rounded_full()
                        .bg(accent)
                        .hover(move |s| s.bg(accent_hover))
                        .active(|s| s.opacity(0.78))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(ink)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.yt_import_personal_library(cx);
                        }))
                        .child(if self.yt_library_sync_busy {
                            "Загружаю…"
                        } else {
                            "Загрузить медиатеку YT"
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}_verify_btn")))
                        .px_3p5()
                        .h(self.spx(34.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.yt_verify_account(cx);
                        }))
                        .child(if self.yt_auth_busy {
                            "Проверяю…"
                        } else {
                            "Проверить сессию"
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}_logout_btn")))
                        .px_3p5()
                        .h(self.spx(34.))
                        .rounded_full()
                        .bg(if self.confirm_yt_logout {
                            theme::danger_red()
                        } else {
                            rgba(0xff4d4f18).into()
                        })
                        .hover(|s| {
                            s.bg(if self.confirm_yt_logout {
                                theme::danger_red()
                            } else {
                                rgba(0xff4d4f2c).into()
                            })
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if self.confirm_yt_logout {
                            theme::white()
                        } else {
                            theme::danger_red()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.confirm_yt_logout {
                                this.clear_yt_cookies(cx);
                            } else {
                                this.confirm_yt_logout = true;
                                this.show_toast(
                                    "Нажми «Точно выйти?» ещё раз для выхода из YouTube Music",
                                );
                                cx.notify();
                            }
                        }))
                        .child(if self.confirm_yt_logout {
                            "Точно выйти?"
                        } else {
                            "Выйти из YT"
                        }),
                );
        } else {
            row = row.child(
                div()
                    .id(SharedString::from(format!("{id_prefix}_login_btn")))
                    .px_3p5()
                    .h(self.spx(34.))
                    .rounded_full()
                    .bg(accent)
                    .hover(move |s| s.bg(accent_hover))
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.trigger_yt_login_flow(cx);
                    }))
                    .child(if self.yt_auth_busy {
                        "Подключаю браузер…"
                    } else {
                        "Войти в YouTube Music"
                    }),
            );
        }
        row
    }

    fn yt_session_tiles(
        &self,
        yt_is_premium: bool,
        badge_text: &'static str,
        badge_color: gpui::Hsla,
        status_text: String,
    ) -> gpui::Div {
        let session_tiles = vec![
            (
                "Режим сервисов",
                self.provider_mode().label_ru().to_string(),
                theme::white(),
            ),
            ("Статус аккаунта", badge_text.to_string(), badge_color),
            ("Транспорт YT", status_text, theme::text_secondary()),
            (
                "Качество аудио",
                if yt_is_premium {
                    "Opus / AAC (до 256 кбит/с)".into()
                } else {
                    "Opus / AAC (YouTube Music)".into()
                },
                theme::white(),
            ),
        ];
        let mut row = div().flex().flex_wrap().gap_3();
        for (lbl, val, col) in session_tiles {
            row = row.child(self.profile_info_tile(lbl, val, col));
        }
        row
    }

    fn render_youtube_hybrid_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let YtProfileSummary {
            yt_authed,
            yt_is_premium,
            display_name,
            handle,
            status_text,
            badge_text,
            badge_color,
        } = self.yt_profile_summary();
        let hero_card_r = self.lg_card_radius(14.0);
        let mut meta_parts: Vec<String> = Vec::new();
        if !handle.is_empty() {
            meta_parts.push(if handle.starts_with('@') {
                handle
            } else {
                format!("@{handle}")
            });
        }
        meta_parts.push(status_text.clone());

        let mut card = div()
            .p_5()
            .rounded(px(hero_card_r))
            .bg(theme::bg_card())
            .border_1()
            .border_color(if yt_authed {
                theme::with_alpha(theme::danger_red(), 0.24)
            } else {
                theme::hairline()
            })
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_w_0()
                            .child(self.yt_avatar_circle(44.0, &display_name))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .truncate()
                                                    .child(display_name),
                                            )
                                            .child(
                                                div()
                                                    .px_2p5()
                                                    .py(px(1.5))
                                                    .rounded_full()
                                                    .bg(theme::with_alpha(badge_color, 0.16))
                                                    .border_1()
                                                    .border_color(theme::with_alpha(
                                                        badge_color,
                                                        0.38,
                                                    ))
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(badge_color)
                                                    .child(badge_text),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .truncate()
                                            .child(meta_parts.join(" • ")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(self.spx(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_muted())
                            .child("YOUTUBE MUSIC"),
                    ),
            )
            .child(self.yt_action_buttons("prof_hyb_yt", yt_authed, cx))
            .child(self.yt_session_tiles(yt_is_premium, badge_text, badge_color, status_text));

        if let Some(ref msg) = self.yt_auth_status_msg {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(theme::badge_green())
                    .child(msg.clone()),
            );
        }
        if let Some(ref err) = self.yt_auth_error {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(err.clone()),
            );
        }
        card
    }

    fn render_youtube_profile(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let card_bg = theme::bg_card();
        let YtProfileSummary {
            yt_authed,
            yt_is_premium,
            display_name,
            handle,
            status_text,
            badge_text,
            badge_color,
        } = self.yt_profile_summary();

        let avatar_ring = div()
            .p(px(3.))
            .rounded_full()
            .bg(if yt_is_premium {
                linear_gradient(
                    135.0,
                    linear_color_stop(accent, 0.0),
                    linear_color_stop(theme::danger_red(), 1.0),
                )
            } else if yt_authed {
                linear_gradient(
                    135.0,
                    linear_color_stop(theme::danger_red(), 0.0),
                    linear_color_stop(theme::badge_green(), 1.0),
                )
            } else {
                linear_gradient(
                    135.0,
                    linear_color_stop(theme::hairline(), 0.0),
                    linear_color_stop(theme::hairline(), 1.0),
                )
            })
            .shadow(soft_card_shadow())
            .child(self.user_avatar_el(92.0));

        let mut meta_parts: Vec<String> = Vec::new();
        if !handle.is_empty() {
            meta_parts.push(if handle.starts_with('@') {
                handle
            } else {
                format!("@{handle}")
            });
        }
        meta_parts.push(status_text.clone());

        let hero_card_r = self.lg_card_radius(14.0);

        let action_row = self
            .yt_action_buttons("prof_yt", yt_authed, cx)
            .child(
                div()
                    .id("prof_yt_switch_hybrid_btn")
                    .px_3p5()
                    .h(self.spx(34.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::white())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_provider_mode(noctune_core::MusicProviderMode::Hybrid, cx);
                    }))
                    .child(icon(Icon::Sparkles, self.s(13.0), accent))
                    .child("Переключить на ЯМ + YT"),
            )
            .child(
                div()
                    .id("prof_yt_open_settings")
                    .px_3p5()
                    .h(self.spx(34.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::white())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Settings, cx);
                    }))
                    .child(icon(Icon::Settings, self.s(13.0), theme::text_secondary()))
                    .child("Настройки"),
            )
            .when(self.ui.settings.modules.listening_stats, |d| {
                d.child(
                    div()
                        .id("prof_yt_open_stats")
                        .px_3p5()
                        .h(self.spx(34.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::Stats, cx);
                        }))
                        .child(icon(Icon::ChartBar, self.s(13.0), theme::text_secondary()))
                        .child("Статистика"),
                )
            });

        let mut hero_card = div()
            .p_6()
            .rounded(px(hero_card_r))
            .bg(card_bg)
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_5()
                    .child(avatar_ring)
                    .child(
                        div()
                            .flex_1()
                            .min_w(self.spx(220.))
                            .max_w_full()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(self.spx(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_muted())
                                            .child("ПРОФИЛЬ YOUTUBE MUSIC"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(1.5))
                                            .rounded_full()
                                            .bg(theme::with_alpha(theme::danger_red(), 0.16))
                                            .text_size(self.spx(10.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::danger_red())
                                            .child("Только YouTube Music"),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .max_w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(self.spx(30.0))
                                            .font_weight(FontWeight::EXTRA_BOLD)
                                            .text_color(theme::white())
                                            .child(display_name),
                                    )
                                    .child(
                                        div()
                                            .px_3()
                                            .py_1()
                                            .rounded_full()
                                            .bg(theme::with_alpha(badge_color, 0.16))
                                            .border_1()
                                            .border_color(theme::with_alpha(badge_color, 0.40))
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(badge_color)
                                            .child(icon(
                                                if yt_is_premium {
                                                    Icon::StarFilled
                                                } else {
                                                    Icon::Play
                                                },
                                                self.s(12.0),
                                                badge_color,
                                            ))
                                            .child(badge_text),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(meta_parts.join(" • ")),
                            ),
                    ),
            )
            .child(action_row);

        if let Some(ref msg) = self.yt_auth_status_msg {
            hero_card = hero_card.child(
                div()
                    .text_xs()
                    .text_color(theme::badge_green())
                    .child(msg.clone()),
            );
        }
        if let Some(ref err) = self.yt_auth_error {
            hero_card = hero_card.child(
                div()
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(err.clone()),
            );
        }

        let library_grid = self.profile_library_grid(true, cx);

        let session_card = div()
            .p_5()
            .rounded(px(hero_card_r))
            .bg(card_bg)
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::white())
                    .child("Сессия и транспорт YouTube Music"),
            )
            .child(self.yt_session_tiles(yt_is_premium, badge_text, badge_color, status_text));

        self.profile_page_shell(hero_card, vec![library_grid, session_card])
    }

    pub(super) fn render_profile(&self, cx: &mut Context<Self>) -> gpui::Div {
        if self.is_youtube_only() {
            return self.render_youtube_profile(cx);
        }

        let is_hybrid = self.provider_mode().is_hybrid();
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = theme::text_on_accent();
        let card_bg = theme::bg_card();
        let is_lg = self.is_liquid_glass();

        let Some(ref acc) = self.ui.account else {
            let empty_card = div()
                .p_6()
                .rounded(px(self.lg_card_radius(14.0)))
                .bg(card_bg)
                .border_1()
                .border_color(theme::hairline())
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .text_size(self.spx(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_muted())
                        .child("ПРОФИЛЬ ЯНДЕКС"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::text_secondary())
                        .child(if is_hybrid {
                            "Аккаунт Яндекс Музыки не загружен."
                        } else {
                            "Аккаунт не загружен."
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("prof_empty_refresh_btn")
                                .px_4()
                                .h(self.spx(34.))
                                .rounded_full()
                                .bg(accent)
                                .hover(move |s| s.bg(accent_hover))
                                .active(|s| s.opacity(0.78))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(ink)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_profile_refresh(cx);
                                }))
                                .child(if self.profile_refreshing {
                                    "Обновляю…"
                                } else {
                                    "Обновить статус"
                                }),
                        )
                        .when(is_hybrid && self.is_yt_authenticated(), |d| {
                            d.child(
                                div()
                                    .id("prof_empty_switch_yt_btn")
                                    .px_4()
                                    .h(self.spx(34.))
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_provider_mode(
                                            noctune_core::MusicProviderMode::YoutubeOnly,
                                            cx,
                                        );
                                    }))
                                    .child("Только YouTube Music"),
                            )
                        }),
                );
            return if is_hybrid {
                let yt_card = self.render_youtube_hybrid_card(cx);
                let library_grid = self.profile_library_grid(false, cx);
                self.profile_page_shell(empty_card, vec![yt_card, library_grid])
            } else {
                div()
                    .px_6()
                    .py_8()
                    .when(is_lg, |d| d.pt(px(self.lg_hero_top_clearance())))
                    .flex()
                    .flex_col()
                    .child(empty_card)
            };
        };

        let display_name = acc.best_display_name();
        let login = acc.account.login.clone();
        let show_handle = !login.is_empty() && !login.eq_ignore_ascii_case(&display_name);
        let email = acc
            .default_email
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string);
        let region_code = acc
            .account
            .region_code
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_uppercase());
        let has_plus = acc.has_active_plus();
        let is_family_member = acc.account.non_owner_family_member;
        let summary = acc.subscription_summary();
        let now = Utc::now();

        let plus_badge_text = if has_plus {
            if is_family_member {
                "Яндекс Плюс · Семейный"
            } else {
                "Яндекс Плюс"
            }
        } else {
            "Без Плюса"
        };

        let profile_url = if !login.is_empty() {
            Some(format!("https://music.yandex.ru/users/{login}"))
        } else {
            None
        };

        let auth_method = humanize_auth_method(&self.ui.auth_method);
        let token_expires = self
            .ui
            .token_expires_at
            .and_then(|ts| format_unix_date_with_days(ts, now));

        // ── Hero Card ─────────────────────────────────────────────────────────────────────────────
        let avatar_ring = div()
            .p(px(3.))
            .rounded_full()
            .bg(if has_plus {
                linear_gradient(
                    135.0,
                    linear_color_stop(accent, 0.0),
                    linear_color_stop(theme::liked_purple(), 1.0),
                )
            } else {
                linear_gradient(
                    135.0,
                    linear_color_stop(theme::hairline(), 0.0),
                    linear_color_stop(theme::hairline(), 1.0),
                )
            })
            .shadow(soft_card_shadow())
            .child(self.user_avatar_el(92.0));

        let mut meta_parts: Vec<String> = Vec::new();
        if show_handle {
            meta_parts.push(format!("@{login}"));
        }
        if let Some(ref em) = email {
            meta_parts.push(em.clone());
        }
        if acc.account.uid > 0 {
            meta_parts.push(format!("UID {}", acc.account.uid));
        }

        let hero_card_r = self.lg_card_radius(14.0);

        let hero_card = div()
            .p_6()
            .rounded(px(hero_card_r))
            .bg(card_bg)
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_5()
                    .child(avatar_ring)
                    .child(
                        div()
                            .flex_1()
                            .min_w(self.spx(220.))
                            .max_w_full()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(self.spx(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_muted())
                                            .child("ПРОФИЛЬ ЯНДЕКС"),
                                    )
                                    .when_some(region_code.clone(), |d, rc| {
                                        d.child(
                                            div()
                                                .px_2()
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(theme::bg_chip())
                                                .text_size(self.spx(10.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text_secondary())
                                                .child(rc),
                                        )
                                    })
                                    .when(acc.account.child, |d| {
                                        d.child(
                                            div()
                                                .px_2()
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(theme::with_alpha(accent, 0.16))
                                                .text_size(self.spx(10.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(accent)
                                                .child("Детский профиль"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .max_w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(self.spx(30.0))
                                            .font_weight(FontWeight::EXTRA_BOLD)
                                            .text_color(theme::white())
                                            .child(display_name),
                                    )
                                    .child(
                                        div()
                                            .px_3()
                                            .py_1()
                                            .rounded_full()
                                            .bg(if has_plus {
                                                theme::with_alpha(accent, 0.18)
                                            } else {
                                                theme::bg_chip()
                                            })
                                            .border_1()
                                            .border_color(if has_plus {
                                                theme::with_alpha(accent, 0.42)
                                            } else {
                                                theme::hairline()
                                            })
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if has_plus {
                                                accent
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .child(icon(
                                                if has_plus {
                                                    Icon::StarFilled
                                                } else {
                                                    Icon::Star
                                                },
                                                self.s(12.0),
                                                if has_plus {
                                                    accent
                                                } else {
                                                    theme::text_muted()
                                                },
                                            ))
                                            .child(plus_badge_text),
                                    ),
                            )
                            .when(!meta_parts.is_empty(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(meta_parts.join(" • ")),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("prof_refresh_btn")
                            .px_3p5()
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(accent)
                            .hover(move |s| s.bg(accent_hover))
                            .active(|s| s.opacity(0.78))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(ink)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_profile_refresh(cx);
                            }))
                            .child(if self.profile_refreshing {
                                "Обновляю…"
                            } else {
                                "Обновить статус"
                            }),
                    )
                    .child(
                        div()
                            .id("prof_manage_plus")
                            .px_3p5()
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let (tx, rx) = tokio::sync::oneshot::channel();
                                this.rt.spawn(async move {
                                    let res = tokio::task::spawn_blocking(|| {
                                        open::that("https://plus.yandex.ru/my")
                                            .map_err(|e| e.to_string())
                                    })
                                    .await
                                    .map_err(|e| e.to_string())
                                    .and_then(|r| r);
                                    let _ = tx.send(res);
                                });
                                cx.spawn(async move |this, cx| {
                                    if let Ok(res) = rx.await {
                                        let _ = this.update(cx, |this, cx| {
                                            match res {
                                                Ok(()) => {
                                                    this.show_toast(
                                                        "Открыл управление Яндекс Плюсом в браузере",
                                                    );
                                                }
                                                Err(e) => {
                                                    this.show_toast(format!(
                                                        "Не удалось открыть браузер: {e}"
                                                    ));
                                                }
                                            }
                                            cx.notify();
                                        });
                                    }
                                })
                                .detach();
                            }))
                            .child(icon(Icon::Star, self.s(13.0), accent))
                            .child("Управление Плюсом ↗"),
                    )
                    .when_some(profile_url, |d, url| {
                        d.child(
                            div()
                                .id("prof_copy_url")
                                .px_3p5()
                                .h(self.spx(34.))
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        url.clone(),
                                    ));
                                    this.show_toast("Ссылка на профиль скопирована");
                                    cx.notify();
                                }))
                                .child(icon(Icon::Link, self.s(13.0), theme::text_secondary()))
                                .child("Скопировать ссылку"),
                        )
                    })
                    .child(
                        div()
                            .id("prof_open_settings")
                            .px_3p5()
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Settings, cx);
                            }))
                            .child(icon(Icon::Settings, self.s(13.0), theme::text_secondary()))
                            .child("Настройки"),
                    )
                    .when(self.ui.settings.modules.listening_stats, |d| {
                        d.child(
                            div()
                                .id("prof_open_stats")
                                .px_3p5()
                                .h(self.spx(34.))
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Stats, cx);
                                }))
                                .child(icon(Icon::ChartBar, self.s(13.0), theme::text_secondary()))
                                .child("Статистика"),
                        )
                    })
                    .child(
                        div()
                            .id("prof_logout_btn")
                            .px_3p5()
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(if self.confirm_logout {
                                theme::danger_red()
                            } else {
                                rgba(0xff4d4f18).into()
                            })
                            .hover(|s| {
                                s.bg(if self.confirm_logout {
                                    theme::danger_red()
                                } else {
                                    rgba(0xff4d4f2c).into()
                                })
                            })
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if self.confirm_logout {
                                theme::white()
                            } else {
                                theme::danger_red()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.confirm_logout {
                                    this.confirm_logout = false;
                                    this.profile_refreshing = false;
                                    this.active_field = ActiveField::None;
                                    if this.provider_mode().is_hybrid() && this.is_yt_authenticated()
                                    {
                                        this.core.logout();
                                        this.set_provider_mode(
                                            noctune_core::MusicProviderMode::YoutubeOnly,
                                            cx,
                                        );
                                        this.show_toast(
                                            "Вышли из Яндекс Музыки — продолжаем в режиме YouTube Music",
                                        );
                                    } else {
                                        this.auth_provider_mode = this.provider_mode();
                                        this.core.logout();
                                        this.auth_required = true;
                                        this.auth_tab = super::auth::AuthTab::Qr;
                                        this.start_magic_qr_auth(true, cx);
                                    }
                                } else {
                                    this.confirm_logout = true;
                                    this.show_toast("Нажми «Точно выйти?» ещё раз для выхода");
                                }
                                cx.notify();
                            }))
                            .child(if self.confirm_logout {
                                "Точно выйти?"
                            } else {
                                "Выйти"
                            }),
                    ),
            );

        // ── Yandex Plus Subscription Card ─────────────────────────────────────────────────────────
        let sub_data = match summary {
            SubscriptionSummary::AutoRenewable {
                expires,
                finished,
                vendor,
                price_amount,
                price_currency,
                duration_days,
                is_family,
            } => {
                let date_str = expires
                    .as_deref()
                    .and_then(format_ru_date)
                    .unwrap_or_else(|| "не указана".into());
                let rem = expires.as_deref().and_then(|d| format_days_remaining(d, now));
                let is_expired = rem.as_ref().is_some_and(|(days, _)| *days < 0);
                let headline = if is_expired {
                    format!("Завершилась {date_str}")
                } else if finished {
                    format!("Закончится {date_str}")
                } else {
                    format!("Продление {date_str}")
                };
                let badge = rem.map(|(days, txt)| {
                    let col = if days < 0 {
                        theme::danger_red()
                    } else if days <= 7 {
                        rgb(0xf59e0b).into()
                    } else {
                        theme::badge_green()
                    };
                    (txt, col)
                });
                let mut tiles = vec![
                    (
                        "Тип подписки",
                        if is_family {
                            "Плюс Мульти (семейная)".into()
                        } else {
                            "Яндекс Плюс".into()
                        },
                        theme::white(),
                    ),
                    (
                        "Автопродление",
                        if finished || is_expired {
                            "Отключено".into()
                        } else {
                            "Включено".into()
                        },
                        if finished || is_expired {
                            theme::text_secondary()
                        } else {
                            theme::badge_green()
                        },
                    ),
                ];
                if let Some(price_str) =
                    price_amount.and_then(|a| format_price(a, price_currency.as_deref().unwrap_or("")))
                {
                    let period = duration_days
                        .and_then(format_duration_days)
                        .map(|p| format!(" {p}"))
                        .unwrap_or_default();
                    tiles.push(("Стоимость", format!("{price_str}{period}"), theme::white()));
                }
                if let Some(v) = vendor.filter(|s| !s.trim().is_empty()) {
                    tiles.push(("Оплата через", vendor_label(&v), theme::white()));
                }
                SubscriptionCardData {
                    headline,
                    subtext: Some(if is_expired {
                        "Срок действия подписки истёк.".into()
                    } else if finished {
                        "Автопродление отключено — после этой даты подписка завершится.".into()
                    } else {
                        "Подписка активна и продлевается автоматически.".into()
                    }),
                    countdown_badge: badge,
                    tiles,
                }
            }
            SubscriptionSummary::FamilyMember {
                access_confirmed_until,
            } => {
                let confirmed = access_confirmed_until.as_deref().and_then(format_ru_date);
                let mut tiles = vec![
                    (
                        "Тип подписки",
                        "Семейная (участник)".into(),
                        theme::white(),
                    ),
                    (
                        "Управление и оплата",
                        "Владелец семейной группы".into(),
                        theme::text_secondary(),
                    ),
                ];
                if let Some(ref d) = confirmed {
                    tiles.push((
                        "Проверка доступа до",
                        d.clone(),
                        theme::badge_green(),
                    ));
                }
                tiles.push((
                    "Музыка и Lossless",
                    "Доступны полностью".into(),
                    theme::badge_green(),
                ));
                SubscriptionCardData {
                    headline: "Семейная подписка активна".into(),
                    subtext: Some(
                        "Ты состоишь в семейной группе Яндекс Плюса — точная дата списания и продления видна только владельцу группы (Яндекс обновляет подтверждение доступа каждые 7 дней)."
                            .into(),
                    ),
                    countdown_badge: Some(("Активна".into(), theme::badge_green())),
                    tiles,
                }
            }
            SubscriptionSummary::NonAutoRenewable {
                end,
                remainder_days,
            } => {
                let date_str = end.as_deref().and_then(format_ru_date);
                let rem = end.as_deref().and_then(|d| format_days_remaining(d, now));
                let is_expired = rem.as_ref().is_some_and(|(days, _)| *days < 0);
                let headline = if is_expired {
                    if let Some(ref d) = date_str {
                        format!("Завершилась {d}")
                    } else {
                        "Срок действия подписки истёк".into()
                    }
                } else if let Some(ref d) = date_str {
                    format!("Закончится {d}")
                } else if let Some(days) = remainder_days {
                    let word = theme::plural_ru(i64::from(days), "день", "дня", "дней");
                    format!("Осталось {days} {word}")
                } else {
                    "Подписка активна".into()
                };
                let badge = rem
                    .map(|(days, txt)| {
                        let col = if days < 0 {
                            theme::danger_red()
                        } else if days <= 7 {
                            rgb(0xf59e0b).into()
                        } else {
                            theme::badge_green()
                        };
                        (txt, col)
                    })
                    .or_else(|| {
                        remainder_days.map(|days| {
                            let word = theme::plural_ru(i64::from(days), "день", "дня", "дней");
                            let col = if days <= 7 {
                                rgb(0xf59e0b).into()
                            } else {
                                theme::badge_green()
                            };
                            (format!("осталось {days} {word}"), col)
                        })
                    });
                let tiles = vec![
                    ("Тип подписки", "Предоплаченный Плюс".into(), theme::white()),
                    ("Автопродление", "Отключено".into(), theme::text_secondary()),
                    if is_expired {
                        ("Статус", "Истекла".into(), theme::danger_red())
                    } else {
                        ("Музыка и Lossless", "Доступны".into(), theme::badge_green())
                    },
                ];
                SubscriptionCardData {
                    headline,
                    subtext: Some(if is_expired {
                        "Срок действия подписки истёк.".into()
                    } else {
                        "Разовая или подарочная подписка без автоматического списания.".into()
                    }),
                    countdown_badge: badge,
                    tiles,
                }
            }
            SubscriptionSummary::ActiveUnknownExpiry => SubscriptionCardData {
                headline: "Яндекс Плюс активен".into(),
                subtext: Some(
                    "Сервер не вернул точную дату окончания — подробности доступны в кабинете Плюса."
                        .into(),
                ),
                countdown_badge: Some(("Активна".into(), theme::badge_green())),
                tiles: vec![
                    ("Статус", "Активна".into(), theme::badge_green()),
                    ("Музыка и Lossless", "Доступны".into(), theme::badge_green()),
                ],
            },
            SubscriptionSummary::Inactive {
                can_start_trial,
                had_any_subscription,
            } => SubscriptionCardData {
                headline: "Яндекс Плюс не подключён".into(),
                subtext: Some(
                    "Без Плюса ограничены полный каталог, Lossless FLAC и часть функций Яндекс Музыки."
                        .into(),
                ),
                countdown_badge: Some(("Не активна".into(), theme::text_muted())),
                tiles: vec![
                    (
                        "Пробный период",
                        if can_start_trial {
                            "Доступен".into()
                        } else if had_any_subscription {
                            "Уже использован".into()
                        } else {
                            "Недоступен".into()
                        },
                        if can_start_trial {
                            accent
                        } else {
                            theme::text_secondary()
                        },
                    ),
                    ("Lossless FLAC", "Требуется Плюс".into(), theme::text_muted()),
                ],
            },
        };
        let SubscriptionCardData {
            headline: sub_headline,
            subtext: sub_subtext,
            countdown_badge,
            tiles: sub_tiles,
        } = sub_data;

        let mut plus_card = div()
            .p_5()
            .rounded(px(hero_card_r))
            .bg(card_bg)
            .border_1()
            .border_color(if has_plus {
                theme::with_alpha(accent, 0.24)
            } else {
                theme::hairline()
            })
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::StarFilled, self.s(16.0), accent))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Яндекс Плюс и подписка"),
                            ),
                    )
                    .when_some(countdown_badge, |d, (label, col)| {
                        d.child(
                            div()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(theme::with_alpha(col, 0.16))
                                .border_1()
                                .border_color(theme::with_alpha(col, 0.38))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(col)
                                .child(label),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(sub_headline),
                    )
                    .when_some(sub_subtext, |d, desc| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(desc),
                        )
                    }),
            )
            .child({
                let mut row = div().flex().flex_wrap().gap_3();
                for (lbl, val, col) in sub_tiles {
                    row = row.child(self.profile_info_tile(lbl, val, col));
                }
                row
            });

        let options: Vec<String> = acc
            .has_options
            .iter()
            .map(|o| humanize_plus_option(o))
            .filter(|s| !s.is_empty())
            .collect();
        if !options.is_empty() {
            let mut pills = div().flex().flex_wrap().gap_2();
            for opt in options {
                pills = pills.child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .border_1()
                        .border_color(theme::hairline())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(opt),
                );
            }
            plus_card = plus_card.child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(self.spx(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_muted())
                            .child("ПОДКЛЮЧЁННЫЕ ОПЦИИ ПЛЮСА"),
                    )
                    .child(pills),
            );
        }

        // ── Library Summary Bento Row ─────────────────────────────────────────────────────────────
        let library_grid = self.profile_library_grid(false, cx);

        // ── Session & Technical Account Info Card ─────────────────────────────────────────────────
        let mut session_tiles = vec![
            ("Способ входа", auth_method.to_string(), theme::white()),
            (
                "Доступ к сервису",
                if acc.account.service_available.unwrap_or(true) {
                    "Доступен".into()
                } else {
                    "Ограничен в регионе".into()
                },
                if acc.account.service_available.unwrap_or(true) {
                    theme::badge_green()
                } else {
                    theme::danger_red()
                },
            ),
            (
                "Качество звука",
                self.ui.settings.quality.label().to_string(),
                theme::white(),
            ),
        ];
        if let Some(exp) = token_expires {
            session_tiles.push(("Токен до", exp, theme::text_secondary()));
        }

        let session_card = div()
            .p_5()
            .rounded(px(hero_card_r))
            .bg(card_bg)
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::white())
                    .child("Сессия и аккаунт"),
            )
            .child({
                let mut row = div().flex().flex_wrap().gap_3();
                for (lbl, val, col) in session_tiles {
                    row = row.child(self.profile_info_tile(lbl, val, col));
                }
                row
            });

        let mut sections = vec![plus_card];
        if is_hybrid {
            sections.push(self.render_youtube_hybrid_card(cx));
        }
        sections.push(library_grid);
        sections.push(session_card);
        self.profile_page_shell(hero_card, sections)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_formatters_handle_dates_plurals_prices_and_options() {
        let now = DateTime::parse_from_rfc3339("2026-12-18T10:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);
        let (days, lbl) = format_days_remaining("2026-12-21T10:00:00+00:00", now).unwrap();
        assert_eq!(days, 3);
        assert_eq!(lbl, "осталось 3 дня");

        let (days_past, lbl_past) = format_days_remaining("2026-12-10T10:00:00+00:00", now).unwrap();
        assert_eq!(days_past, -1);
        assert_eq!(lbl_past, "истекла");

        assert_eq!(format_price(399.0, "RUB").as_deref(), Some("399 ₽"));
        assert_eq!(format_price(4.99, "USD").as_deref(), Some("$4.99"));
        assert!(format_price(0.0, "RUB").is_none());

        assert_eq!(format_duration_days(30).as_deref(), Some("в месяц"));
        assert_eq!(format_duration_days(365).as_deref(), Some("в год"));
        assert_eq!(humanize_plus_option("bookmate"), "Яндекс Книги (Букмейт)");
        assert_eq!(humanize_plus_option("custom"), "Custom");
    }
}
