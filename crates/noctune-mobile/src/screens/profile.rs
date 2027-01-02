//! Yandex Profile & Plus subscription screen (shared across Monolith and Classic skins).

use crate::state::{plural_ru, LibrarySubTab, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{tint, tint_with_border};
use crate::widgets::touch_pad::tapped;
use chrono::{DateTime, Datelike, Local, TimeZone, Utc};
use makepad_widgets::*;
use noctune_api::{AudioQuality, SubscriptionSummary};
use noctune_core::PlayerCore;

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

const RU_MONTHS_SHORT: [&str; 12] = [
    "янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
];

fn format_ru_date_short_from_utc(dt_utc: DateTime<Utc>) -> String {
    let local = dt_utc.with_timezone(&Local);
    let month = RU_MONTHS_SHORT
        .get(local.month0() as usize)
        .copied()
        .unwrap_or("");
    format!("{} {} {}", local.day(), month, local.year())
}

fn format_unix_date_with_days(ts: u64, now: DateTime<Utc>) -> Option<String> {
    let dt = Utc.timestamp_opt(i64::try_from(ts).ok()?, 0).single()?;
    let date = format_ru_date_short_from_utc(dt);
    let diff_secs = (dt - now).num_seconds();
    if diff_secs < 0 {
        Some(format!("{date} · истёк"))
    } else {
        let days = (diff_secs + 43_199) / 86_400;
        if days > 0 {
            Some(format!("{date} · {days} дн."))
        } else {
            Some(date)
        }
    }
}

fn format_days_remaining(iso: &str, now: DateTime<Utc>) -> Option<(i64, String)> {
    let target = DateTime::parse_from_rfc3339(iso).ok()?.with_timezone(&Utc);
    let diff_secs = (target - now).num_seconds();
    if diff_secs < 0 {
        return Some((-1, "Истекла".into()));
    }
    let days = (diff_secs + 43_199) / 86_400;
    let label = if days == 0 {
        "Истекает сегодня".into()
    } else {
        format!(
            "Осталось {}",
            plural_ru(days as usize, "день", "дня", "дней")
        )
    };
    Some((days, label))
}

fn format_price(amount: f64, currency: &str) -> Option<String> {
    if !amount.is_finite() || amount <= 0.0 {
        return None;
    }
    let rounded_cents = (amount * 100.0).round();
    let num = if rounded_cents.is_finite() && rounded_cents > 0.0 && rounded_cents % 100.0 == 0.0 {
        format!("{:.0}", rounded_cents / 100.0)
    } else {
        format!("{amount:.2}")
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
        n => Some(format!(
            "на {}",
            plural_ru(n as usize, "день", "дня", "дней")
        )),
    }
}

pub(crate) fn humanize_plus_option(slug: &str) -> String {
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
        other => other.to_owned(),
    }
}

pub(crate) fn avatar_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "Я".into())
}

fn humanize_auth_method(raw: &str) -> &str {
    match raw.trim() {
        "" => "Яндекс ID",
        "Magic QR (Passport)" => "QR / код (Яндекс ID)",
        "OAuth (автообновление)" => "Яндекс ID (OAuth)",
        "OAuth-токен" => "Токен Яндекс Музыки",
        other => other,
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Primary,
    Secondary,
    Muted,
    Mint,
    Accent,
    Danger,
}

impl Tone {
    fn color(self, p: &ThemePalette, is_classic: bool) -> Vec4f {
        match self {
            Self::Primary => {
                if is_classic {
                    p.text_primary
                } else {
                    p.ivory
                }
            }
            Self::Secondary => p.text_secondary,
            Self::Muted => p.text_muted,
            Self::Mint => p.mint,
            Self::Accent => p.accent_primary,
            Self::Danger => p.danger_fg,
        }
    }
}

#[derive(Clone, Copy)]
struct ProfileTones {
    plus_pill: Tone,
    sub_badge: Tone,
    sub_tiles: [Tone; 4],
    sess_tiles: [Tone; 4],
}

impl ProfileTones {
    const DEFAULT: Self = Self {
        plus_pill: Tone::Accent,
        sub_badge: Tone::Mint,
        sub_tiles: [Tone::Primary; 4],
        sess_tiles: [Tone::Primary; 4],
    };
}

static PROFILE_TONES: parking_lot::Mutex<ProfileTones> =
    parking_lot::Mutex::new(ProfileTones::DEFAULT);

struct SubProjection {
    badge_text: String,
    badge_tone: Tone,
    plus_pill: String,
    headline: String,
    subtext: String,
    tiles: [(&'static str, String, Tone); 4],
}

fn project_subscription(summary: SubscriptionSummary, now: DateTime<Utc>) -> SubProjection {
    match summary {
        SubscriptionSummary::AutoRenewable {
            expires,
            finished,
            price_amount,
            price_currency,
            duration_days,
            vendor,
            is_family: family,
        } => {
            let date_str = expires.as_deref().and_then(format_ru_date);
            let rem = expires.as_deref().and_then(|d| format_days_remaining(d, now));
            let is_expired = rem.as_ref().is_some_and(|(d, _)| *d < 0);
            let headline = if is_expired {
                date_str
                    .as_deref()
                    .map(|d| format!("Завершилась {d}"))
                    .unwrap_or_else(|| "Срок подписки истёк".into())
            } else if let Some(ref d) = date_str {
                if finished {
                    format!("Закончится {d}")
                } else {
                    format!("Продлится {d}")
                }
            } else {
                "Подписка Яндекс Плюс активна".into()
            };
            let (badge_text, badge_tone) = match rem {
                Some((d, txt)) if d < 0 => (txt, Tone::Danger),
                Some((d, txt)) if d <= 7 => (txt, Tone::Accent),
                Some((_, txt)) => (txt, Tone::Mint),
                None => ("Активна".into(), Tone::Mint),
            };
            let plan_type = if family {
                "Семейная (организатор)".into()
            } else {
                "Индивидуальная".into()
            };
            let third_tile = if let Some(price) = price_amount
                .and_then(|a| format_price(a, price_currency.as_deref().unwrap_or("")))
            {
                let per = duration_days
                    .and_then(format_duration_days)
                    .map(|p| format!(" {p}"))
                    .unwrap_or_default();
                ("Стоимость", format!("{price}{per}"), Tone::Primary)
            } else if let Some(v) = vendor.filter(|s| !s.trim().is_empty()) {
                ("Оплата через", vendor_label(&v), Tone::Primary)
            } else {
                (
                    "Следующее списание",
                    date_str.unwrap_or_else(|| "По тарифу".into()),
                    Tone::Primary,
                )
            };
            SubProjection {
                badge_text,
                badge_tone,
                plus_pill: if family {
                    "Яндекс Плюс · Семейный".into()
                } else {
                    "Яндекс Плюс".into()
                },
                headline,
                subtext: if is_expired {
                    "Срок действия подписки истёк.".into()
                } else if finished {
                    "Автопродление отключено — после этой даты подписка завершится.".into()
                } else {
                    "Подписка активна и продлевается автоматически.".into()
                },
                tiles: [
                    ("Тип подписки", plan_type, Tone::Primary),
                    (
                        "Автопродление",
                        if finished {
                            "Отключено".into()
                        } else {
                            "Включено".into()
                        },
                        if finished {
                            Tone::Secondary
                        } else {
                            Tone::Mint
                        },
                    ),
                    third_tile,
                    (
                        "Музыка и Lossless",
                        if is_expired {
                            "Ограничены".into()
                        } else {
                            "Доступны полностью".into()
                        },
                        if is_expired { Tone::Danger } else { Tone::Mint },
                    ),
                ],
            }
        }
        SubscriptionSummary::FamilyMember {
            access_confirmed_until,
        } => {
            let confirmed = access_confirmed_until
                .as_deref()
                .and_then(format_ru_date)
                .unwrap_or_else(|| "Подтверждён".into());
            SubProjection {
                badge_text: "Активна".into(),
                badge_tone: Tone::Mint,
                plus_pill: "Яндекс Плюс · Семейный".into(),
                headline: "Семейная подписка активна".into(),
                subtext: "Вы в семейной группе Яндекс Плюса — дата списания видна владельцу группы (доступ подтверждается каждые 7 дней).".into(),
                tiles: [
                    ("Тип подписки", "Семейная (участник)".into(), Tone::Primary),
                    ("Управление и оплата", "Владелец группы".into(), Tone::Secondary),
                    ("Проверка доступа до", confirmed, Tone::Mint),
                    ("Музыка и Lossless", "Доступны полностью".into(), Tone::Mint),
                ],
            }
        }
        SubscriptionSummary::NonAutoRenewable {
            end,
            remainder_days,
        } => {
            let date_str = end.as_deref().and_then(format_ru_date);
            let rem = end.as_deref().and_then(|d| format_days_remaining(d, now));
            let is_expired = rem.as_ref().is_some_and(|(d, _)| *d < 0);
            let headline = if is_expired {
                date_str
                    .as_deref()
                    .map(|d| format!("Завершилась {d}"))
                    .unwrap_or_else(|| "Срок подписки истёк".into())
            } else if let Some(ref d) = date_str {
                format!("Закончится {d}")
            } else if let Some(days) = remainder_days {
                format!(
                    "Осталось {}",
                    plural_ru(days as usize, "день", "дня", "дней")
                )
            } else {
                "Подписка активна".into()
            };
            let (badge_text, badge_tone) = match rem {
                Some((d, txt)) if d < 0 => (txt, Tone::Danger),
                Some((d, txt)) if d <= 7 => (txt, Tone::Accent),
                Some((_, txt)) => (txt, Tone::Mint),
                None => remainder_days.map_or(("Активна".into(), Tone::Mint), |days| {
                    let tone = if days <= 7 { Tone::Accent } else { Tone::Mint };
                    (
                        format!(
                            "Осталось {}",
                            plural_ru(days as usize, "день", "дня", "дней")
                        ),
                        tone,
                    )
                }),
            };
            SubProjection {
                badge_text,
                badge_tone,
                plus_pill: "Яндекс Плюс".into(),
                headline,
                subtext: if is_expired {
                    "Срок действия подписки истёк.".into()
                } else {
                    "Предоплаченная подписка без автоматического списания.".into()
                },
                tiles: [
                    ("Тип подписки", "Предоплаченный Плюс".into(), Tone::Primary),
                    ("Автопродление", "Отключено".into(), Tone::Secondary),
                    (
                        "Действует до",
                        date_str.unwrap_or_else(|| "По сроку".into()),
                        if is_expired { Tone::Danger } else { Tone::Mint },
                    ),
                    (
                        "Музыка и Lossless",
                        if is_expired {
                            "Ограничены".into()
                        } else {
                            "Доступны".into()
                        },
                        if is_expired { Tone::Danger } else { Tone::Mint },
                    ),
                ],
            }
        }
        SubscriptionSummary::ActiveUnknownExpiry => SubProjection {
            badge_text: "Активна".into(),
            badge_tone: Tone::Mint,
            plus_pill: "Яндекс Плюс".into(),
            headline: "Яндекс Плюс активен".into(),
            subtext: "Сервер не вернул дату окончания — подробности доступны в кабинете Плюса."
                .into(),
            tiles: [
                ("Статус", "Активна".into(), Tone::Mint),
                ("Тип подписки", "Яндекс Плюс".into(), Tone::Primary),
                ("Управление", "plus.yandex.ru".into(), Tone::Secondary),
                ("Музыка и Lossless", "Доступны".into(), Tone::Mint),
            ],
        },
        SubscriptionSummary::Inactive {
            can_start_trial,
            had_any_subscription,
        } => SubProjection {
            badge_text: "Не активна".into(),
            badge_tone: Tone::Secondary,
            plus_pill: "Без Плюса".into(),
            headline: "Яндекс Плюс не подключён".into(),
            subtext: "Без Плюса ограничены полный каталог, Lossless FLAC и часть функций Яндекс Музыки.".into(),
            tiles: [
                ("Статус", "Не подключён".into(), Tone::Secondary),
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
                        Tone::Accent
                    } else {
                        Tone::Secondary
                    },
                ),
                ("Lossless FLAC", "Требуется Плюс".into(), Tone::Secondary),
                ("Офлайн-загрузки", "Требуется Плюс".into(), Tone::Secondary),
            ],
        },
    }
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ProfileInfoTile = RoundedView{
        width: Fill height: 64
        padding: Inset{left: 12 right: 12 top: 8 bottom: 8}
        flow: Down spacing: 3 align: Align{y: 0.5}
        draw_bg.color: #x08080a
        draw_bg.border_radius: 6.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #xffffff0f

        kicker := Label{
            width: Fill padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #x8a8680
            draw_text.text_style: theme.font_regular{font_size: 8.25}
        }
        val := Label{
            width: Fill padding: 0
            max_lines: 2 text_overflow: Ellipsis
            text: "—"
            draw_text.color: #xf3efe8
            draw_text.text_style: theme.font_bold{font_size: 9.5}
        }
    }

    mod.widgets.ProfileStatTile = RoundedView{
        width: Fill height: 76
        flow: Overlay
        cursor: MouseCursor.Hand
        draw_bg.color: #x111114
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #xffffff12

        body := View{
            width: Fill height: Fill
            padding: Inset{left: 12 right: 12 top: 10 bottom: 10}
            flow: Down spacing: 2
            top_row := View{
                width: Fill height: Fit
                flow: Right align: Align{y: 0.5}
                num := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: "0"
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 15.75}
                }
                arrow := Label{
                    width: Fit padding: 0
                    text: "›"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            lbl := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x9c9891
                draw_text.text_style: theme.font_regular{font_size: 8.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 }
    }

    mod.widgets.ProfilePage = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0
        draw_bg.color: #x08080a

        ScreenBar{
            padding: Inset{left: 8 right: 12}
            btn_profile_back := HeaderIcon{
                IconBack{}
                press_pad.a11y_name: "Назад из профиля"
            }
            prof_header_title := ScreenTitle{
                text: "Профиль"
                draw_text.text_style: theme.font_bold{font_size: 15.0}
            }
            btn_profile_refresh := TabItem{
                width: Fit height: 48
                content := View{
                    width: Fit height: Fill
                    padding: Inset{left: 10 right: 6}
                    align: Center
                    label := Label{
                        padding: 0
                        text: "Обновить"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.5}
                    }
                }
                press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Обновить статус профиля" }
            }
        }

        ScrollYView{
            width: Fill height: Fill
            flow: Down

            View{
                width: Fill height: Fit
                padding: Inset{left: 16 right: 16 top: 8 bottom: 28}
                flow: Down spacing: 12

                // 1. Account Hero Card
                prof_hero_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 14}
                    flow: Down spacing: 14
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff12

                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 14
                        align: Align{y: 0.5}

                        prof_avatar_wrap := RoundedView{
                            width: 64 height: 64
                            flow: Overlay align: Center padding: 0
                            draw_bg.color: #x18181c
                            draw_bg.border_radius: 16.0
                            draw_bg.border_size: 1.5
                            draw_bg.border_color: #xff6b2c

                            prof_avatar_initial := Label{
                                padding: 0
                                text: "Я"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 18.0}
                            }
                            prof_avatar_img := Image{
                                visible: false
                                width: Fill height: Fill
                                fit: ImageFit.CropToFill
                                draw_bg.border_radius: 16.0
                            }
                        }

                        View{
                            width: Fill height: Fit
                            flow: Down spacing: 3

                            prof_kicker := Label{
                                width: Fill padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "ПРОФИЛЬ ЯНДЕКС"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_code{font_size: 8.25}
                            }
                            prof_name := Label{
                                width: Fill padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "Мой профиль"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 16.5}
                            }
                            prof_plus_pill := Label{
                                width: Fill padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "Яндекс Плюс"
                                draw_text.color: #xff6b2c
                                draw_text.text_style: theme.font_bold{font_size: 9.25}
                            }
                            prof_meta := Label{
                                width: Fill padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: ""
                                draw_text.color: #x9c9891
                                draw_text.text_style: theme.font_regular{font_size: 8.5}
                            }
                        }
                    }

                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 8
                        btn_prof_plus := IvoryBtn{
                            width: Fill height: 48
                            content.label.text: "Управление Плюсом ↗"
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                            press_pad.a11y_name: "Управление подпиской Яндекс Плюс"
                        }
                        btn_prof_stats := MatteBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 14 right: 14}
                            content.label.text: "Итоги"
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                            press_pad.a11y_name: "Открыть статистику"
                        }
                    }

                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 8
                        btn_prof_copy_link := MatteBtn{
                            width: Fill height: 48
                            content.label.text: "Скопировать ссылку"
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                            press_pad.a11y_name: "Скопировать ссылку на профиль"
                        }
                        btn_prof_logout := DestructiveBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 16 right: 16}
                            content.label.text: "Выйти"
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                            press_pad.a11y_name: "Выйти из аккаунта"
                        }
                    }
                }

                // 2. Yandex Plus & Subscription Card
                prof_plus_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 14 bottom: 16}
                    flow: Down spacing: 10
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff12

                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 8 align: Align{y: 0.5}
                        prof_plus_section_title := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "Яндекс Плюс и подписка"
                            draw_text.color: #xf3efe8
                            draw_text.text_style: theme.font_bold{font_size: 11.25}
                        }
                        prof_sub_badge := Label{
                            width: Fit padding: 0
                            max_lines: 1
                            text: "Активна"
                            draw_text.color: #x38d9a9
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }

                    prof_sub_headline := Label{
                        width: Fill padding: 0
                        max_lines: 2 text_overflow: Ellipsis
                        text: "Загрузка статуса подписки…"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }

                    prof_sub_desc := Label{
                        width: Fill padding: 0
                        max_lines: 4 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 9.0}
                    }

                    View{
                        width: Fill height: Fit flow: Right spacing: 8
                        prof_sub_tile_0 := mod.widgets.ProfileInfoTile{}
                        prof_sub_tile_1 := mod.widgets.ProfileInfoTile{}
                    }
                    View{
                        width: Fill height: Fit flow: Right spacing: 8
                        prof_sub_tile_2 := mod.widgets.ProfileInfoTile{}
                        prof_sub_tile_3 := mod.widgets.ProfileInfoTile{}
                    }

                    prof_options_wrap := View{
                        visible: false
                        width: Fill height: Fit
                        padding: Inset{top: 4}
                        flow: Down spacing: 4
                        prof_options_kicker := Label{
                            width: Fill padding: 0
                            text: "ПОДКЛЮЧЁННЫЕ ОПЦИИ ПЛЮСА"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        prof_options_list := Label{
                            width: Fill padding: 0
                            max_lines: 3 text_overflow: Ellipsis
                            text: ""
                            draw_text.color: #xf3efe8
                            draw_text.text_style: theme.font_regular{font_size: 9.25}
                        }
                    }
                }

                // 3. Clickable Library Counters
                View{
                    width: Fill height: Fit flow: Right spacing: 8
                    btn_prof_likes := mod.widgets.ProfileStatTile{
                        body.lbl.text: "Любимые"
                        press_pad.a11y_name: "Открыть любимые треки"
                    }
                    btn_prof_playlists := mod.widgets.ProfileStatTile{
                        body.lbl.text: "Плейлисты"
                        press_pad.a11y_name: "Открыть плейлисты"
                    }
                    btn_prof_albums := mod.widgets.ProfileStatTile{
                        body.lbl.text: "Альбомы"
                        press_pad.a11y_name: "Открыть альбомы"
                    }
                }

                View{
                    width: Fill height: Fit flow: Right spacing: 8
                    btn_prof_artists := mod.widgets.ProfileStatTile{
                        body.lbl.text: "Исполнители"
                        press_pad.a11y_name: "Открыть исполнителей"
                    }
                    btn_prof_offline := mod.widgets.ProfileStatTile{
                        body.lbl.text: "Офлайн-треки"
                        press_pad.a11y_name: "Открыть офлайн-треки"
                    }
                }

                // 4. Session & Account Info Card
                prof_sess_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 14 bottom: 16}
                    flow: Down spacing: 10
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff12

                    prof_sess_title := Label{
                        width: Fill padding: 0
                        text: "Сессия и аккаунт"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                    }

                    View{
                        width: Fill height: Fit flow: Right spacing: 8
                        prof_sess_tile_0 := mod.widgets.ProfileInfoTile{}
                        prof_sess_tile_1 := mod.widgets.ProfileInfoTile{}
                    }
                    View{
                        width: Fill height: Fit flow: Right spacing: 8
                        prof_sess_tile_2 := mod.widgets.ProfileInfoTile{}
                        prof_sess_tile_3 := mod.widgets.ProfileInfoTile{}
                    }
                }
            }
        }
    }
}

fn set_tile(
    ui: &WidgetRef,
    cx: &mut Cx,
    id: &[LiveId],
    kicker: &str,
    value: &str,
    val_color: Vec4f,
) {
    let tile = ui.widget(cx, id);
    tile.label(cx, ids!(kicker)).set_text(cx, kicker);
    let v = tile.label(cx, ids!(val));
    v.set_text(cx, value);
    v.set_text_color(cx, val_color);
}

fn apply_avatar_image(ui: &WidgetRef, cx: &mut Cx, avatar_path: Option<&std::path::Path>) {
    let img = ui.image(cx, ids!(prof_avatar_img));
    let loaded = avatar_path.is_some_and(|path| img.load_image_file_in_background(cx, path).is_ok());
    ui.label(cx, ids!(prof_avatar_initial))
        .set_visible(cx, !loaded);
    ui.widget(cx, ids!(prof_avatar_img))
        .set_visible(cx, loaded);
    if !loaded {
        img.set_texture(cx, None);
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let is_classic = state.interface == crate::state::MobileInterface::Classic;
    let p = state.palette;
    let primary_fg = if is_classic { p.text_primary } else { p.ivory };

    let (
        mode,
        acc_opt,
        auth_method_raw,
        token_expires_at,
        yt_settings,
        likes_n,
        playlists_n,
        albums_n,
        artists_n,
        offline_n,
        quality,
    ) = if let Some(core) = core {
        let st = core.state.read();
        (
            st.settings.effective_provider_mode(),
            st.account.clone(),
            st.auth_method.clone(),
            st.token_expires_at,
            st.settings.yt_music.clone(),
            st.liked_tracks.len(),
            st.playlists.len(),
            st.liked_albums.len(),
            st.liked_artists.len(),
            st.offline_tracks.len(),
            st.settings.quality,
        )
    } else if state.provider_mode.is_youtube_only() {
        (
            state.provider_mode,
            None,
            String::new(),
            None,
            noctune_cache::YouTubeMusicSettings::default(),
            0,
            0,
            0,
            0,
            0,
            AudioQuality::Lossless,
        )
    } else {
        return;
    };

    ui.label(cx, ids!(btn_prof_likes.body.top_row.num))
        .set_text(cx, &likes_n.to_string());
    ui.label(cx, ids!(btn_prof_playlists.body.top_row.num))
        .set_text(cx, &playlists_n.to_string());
    ui.label(cx, ids!(btn_prof_albums.body.top_row.num))
        .set_text(cx, &albums_n.to_string());
    ui.label(cx, ids!(btn_prof_artists.body.top_row.num))
        .set_text(cx, &artists_n.to_string());
    ui.label(cx, ids!(btn_prof_offline.body.top_row.num))
        .set_text(cx, &offline_n.to_string());

    if mode.is_youtube_only() {
        let yt_authed = !yt_settings.cookie_header.trim().is_empty()
            || !yt_settings.oauth_token.trim().is_empty();
        let name = if yt_authed && !yt_settings.account_name.trim().is_empty() {
            yt_settings.account_name.trim().to_owned()
        } else if yt_authed {
            "Аккаунт YouTube Music".to_owned()
        } else {
            "YouTube Music · Гость".to_owned()
        };
        ui.label(cx, ids!(prof_kicker))
            .set_text(cx, "YOUTUBE MUSIC");
        ui.label(cx, ids!(prof_name)).set_text(cx, &name);
        let initial = if yt_authed {
            avatar_initial(&name)
        } else {
            "YT".to_owned()
        };
        ui.label(cx, ids!(prof_avatar_initial))
            .set_text(cx, &initial);
        let avatar_path = if yt_authed && !yt_settings.account_avatar_url.trim().is_empty() {
            visible_cover(yt_settings.account_avatar_url.trim())
        } else {
            None
        };
        apply_avatar_image(ui, cx, avatar_path.as_deref());

        let (pill_txt, pill_tone) = if yt_authed && yt_settings.account_is_premium {
            ("YouTube Music Premium", Tone::Mint)
        } else if yt_authed {
            ("Аккаунт YouTube Music", Tone::Accent)
        } else {
            ("Гостевой режим", Tone::Muted)
        };
        ui.label(cx, ids!(prof_plus_pill)).set_text(cx, pill_txt);
        ui.label(cx, ids!(prof_plus_pill))
            .set_text_color(cx, pill_tone.color(&p, is_classic));

        let handle = yt_settings.account_handle.trim();
        let meta = if yt_authed && !handle.is_empty() {
            handle.to_owned()
        } else if yt_authed {
            "Сессия подключена · без Яндекс Музыки".to_owned()
        } else {
            "Режим без аккаунта Яндекс Музыки".to_owned()
        };
        ui.label(cx, ids!(prof_meta)).set_text(cx, &meta);

        ui.label(cx, ids!(btn_prof_plus.label)).set_text(
            cx,
            if yt_authed {
                "Аккаунт YT"
            } else {
                "Войти в YT"
            },
        );
        ui.label(cx, ids!(btn_prof_copy_link.label))
            .set_text(cx, "Режим сервисов");
        ui.view(cx, ids!(btn_prof_logout))
            .set_visible(cx, yt_authed);
        ui.label(cx, ids!(btn_prof_logout.label))
            .set_text(cx, "Выйти из YT");

        ui.view(cx, ids!(prof_plus_card)).set_visible(cx, false);
        ui.view(cx, ids!(prof_options_wrap)).set_visible(cx, false);

        set_tile(
            ui,
            cx,
            ids!(prof_sess_tile_0),
            "Режим сервисов",
            mode.short_label_ru(),
            p.accent_primary,
        );
        let sess_status_tone = if yt_authed {
            Tone::Mint
        } else {
            Tone::Secondary
        };
        set_tile(
            ui,
            cx,
            ids!(prof_sess_tile_1),
            "Статус аккаунта",
            if !yt_authed {
                "Гость"
            } else if yt_settings.account_is_premium {
                "Premium"
            } else {
                "Авторизован"
            },
            sess_status_tone.color(&p, is_classic),
        );
        set_tile(
            ui,
            cx,
            ids!(prof_sess_tile_2),
            "Транспорт YT",
            &state.yt_status_text,
            primary_fg,
        );
        let proxy_val = if !yt_settings.proxy_url.trim().is_empty() {
            let masked = noctune_ytmusic::mask_proxy_display(&yt_settings.proxy_url);
            if masked.is_empty() {
                "Настроен".to_owned()
            } else {
                crate::uncensor_ui::truncate_chars(&masked, 22)
            }
        } else if yt_settings.use_lan_gateway {
            "LAN-шлюз".to_owned()
        } else {
            "Прямое".to_owned()
        };
        set_tile(
            ui,
            cx,
            ids!(prof_sess_tile_3),
            "Прокси",
            &proxy_val,
            p.text_secondary,
        );
        *PROFILE_TONES.lock() = ProfileTones {
            plus_pill: pill_tone,
            sub_badge: Tone::Muted,
            sub_tiles: [Tone::Secondary; 4],
            sess_tiles: [Tone::Accent, sess_status_tone, Tone::Primary, Tone::Secondary],
        };
        return;
    }

    let has_ym_acc = acc_opt.is_some();
    ui.view(cx, ids!(prof_plus_card))
        .set_visible(cx, has_ym_acc);
    ui.label(cx, ids!(btn_prof_plus.label)).set_text(
        cx,
        if has_ym_acc {
            "Управление Плюсом ↗"
        } else {
            "Войти через Яндекс"
        },
    );
    ui.label(cx, ids!(btn_prof_copy_link.label))
        .set_text(cx, "Скопировать ссылку");
    ui.view(cx, ids!(btn_prof_logout))
        .set_visible(cx, has_ym_acc);
    ui.label(cx, ids!(btn_prof_logout.label))
        .set_text(cx, "Выйти");

    let now = Utc::now();
    let quality_lbl = match quality {
        AudioQuality::Lossless => "Lossless (FLAC)",
        AudioQuality::High => "Высокое (320 кбит/с)",
        AudioQuality::Standard => "Стандартное (192 кбит/с)",
    };

    if let Some(ref acc) = acc_opt {
        let auth_method = humanize_auth_method(&auth_method_raw);
        let token_exp = token_expires_at
            .and_then(|ts| format_unix_date_with_days(ts, now))
            .unwrap_or_else(|| "Бессрочный / авто".into());
        let name = acc.best_display_name();
        ui.label(cx, ids!(prof_name)).set_text(cx, &name);
        ui.label(cx, ids!(prof_avatar_initial))
            .set_text(cx, &avatar_initial(&name));

        let region = acc
            .account
            .region_code
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|r| format!("ПРОФИЛЬ ЯНДЕКС · {}", r.to_uppercase()))
            .unwrap_or_else(|| "ПРОФИЛЬ ЯНДЕКС".into());
        ui.label(cx, ids!(prof_kicker)).set_text(cx, &region);

        let email = acc
            .default_email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let login = acc.account.login.trim();
                (!login.is_empty()).then_some(login)
            })
            .unwrap_or("");
        let meta = if email.is_empty() {
            format!("UID {}", acc.account.uid)
        } else {
            format!("{email} · UID {}", acc.account.uid)
        };
        ui.label(cx, ids!(prof_meta)).set_text(cx, &meta);

        let avatar_path = acc.avatar_url().as_deref().and_then(visible_cover);
        apply_avatar_image(ui, cx, avatar_path.as_deref());

        let proj = project_subscription(acc.subscription_summary(), now);
        let plus_pill_tone = if acc.has_active_plus() {
            Tone::Accent
        } else {
            Tone::Muted
        };
        ui.label(cx, ids!(prof_plus_pill))
            .set_text(cx, &proj.plus_pill);
        ui.label(cx, ids!(prof_plus_pill))
            .set_text_color(cx, plus_pill_tone.color(&p, is_classic));
        ui.label(cx, ids!(prof_sub_badge))
            .set_text(cx, &proj.badge_text);
        ui.label(cx, ids!(prof_sub_badge))
            .set_text_color(cx, proj.badge_tone.color(&p, is_classic));
        ui.label(cx, ids!(prof_sub_headline))
            .set_text(cx, &proj.headline);
        ui.label(cx, ids!(prof_sub_desc))
            .set_text(cx, &proj.subtext);

        let sub_tile_ids = [
            ids!(prof_sub_tile_0) as &[LiveId],
            ids!(prof_sub_tile_1),
            ids!(prof_sub_tile_2),
            ids!(prof_sub_tile_3),
        ];
        for (id, (k, v, tone)) in sub_tile_ids.into_iter().zip(proj.tiles.iter()) {
            set_tile(ui, cx, id, k, v, tone.color(&p, is_classic));
        }

        let mut opts: Vec<String> = acc
            .has_options
            .iter()
            .map(|s| humanize_plus_option(s))
            .filter(|s| !s.is_empty())
            .collect();
        opts.sort();
        opts.dedup();
        ui.view(cx, ids!(prof_options_wrap))
            .set_visible(cx, !opts.is_empty());
        if !opts.is_empty() {
            ui.label(cx, ids!(prof_options_list))
                .set_text(cx, &opts.join("  ·  "));
        }

        let available = acc.account.service_available.unwrap_or(true);
        let avail_tone = if available { Tone::Mint } else { Tone::Danger };
        set_tile(ui, cx, ids!(prof_sess_tile_0), "Способ входа", auth_method, primary_fg);
        set_tile(
            ui,
            cx,
            ids!(prof_sess_tile_1),
            "Доступ к сервису",
            if available {
                "Доступен"
            } else {
                "Ограничен"
            },
            avail_tone.color(&p, is_classic),
        );
        set_tile(ui, cx, ids!(prof_sess_tile_2), "Качество звука", quality_lbl, primary_fg);
        set_tile(ui, cx, ids!(prof_sess_tile_3), "Токен до", &token_exp, p.text_secondary);
        *PROFILE_TONES.lock() = ProfileTones {
            plus_pill: plus_pill_tone,
            sub_badge: proj.badge_tone,
            sub_tiles: [
                proj.tiles[0].2,
                proj.tiles[1].2,
                proj.tiles[2].2,
                proj.tiles[3].2,
            ],
            sess_tiles: [Tone::Primary, avail_tone, Tone::Primary, Tone::Secondary],
        };
    } else {
        ui.label(cx, ids!(prof_name)).set_text(cx, "Не выполнен вход");
        ui.label(cx, ids!(prof_avatar_initial)).set_text(cx, "Я");
        apply_avatar_image(ui, cx, None);
        ui.label(cx, ids!(prof_kicker))
            .set_text(cx, "ПРОФИЛЬ ЯНДЕКС");
        ui.label(cx, ids!(prof_plus_pill)).set_text(cx, "Гость");
        ui.label(cx, ids!(prof_plus_pill))
            .set_text_color(cx, p.text_muted);
        ui.label(cx, ids!(prof_meta)).set_text(cx, "");
        ui.label(cx, ids!(prof_sub_badge)).set_text(cx, "—");
        ui.label(cx, ids!(prof_sub_badge))
            .set_text_color(cx, p.text_muted);
        ui.label(cx, ids!(prof_sub_headline))
            .set_text(cx, "Войдите через Яндекс ID");
        ui.label(cx, ids!(prof_sub_desc))
            .set_text(cx, "После входа здесь отобразится статус Плюса, срок подписки и ваши опции.");
        ui.view(cx, ids!(prof_options_wrap)).set_visible(cx, false);
        set_tile(ui, cx, ids!(prof_sess_tile_0), "Способ входа", "—", p.text_secondary);
        set_tile(ui, cx, ids!(prof_sess_tile_1), "Доступ к сервису", "—", p.text_secondary);
        set_tile(ui, cx, ids!(prof_sess_tile_2), "Качество звука", quality_lbl, primary_fg);
        set_tile(ui, cx, ids!(prof_sess_tile_3), "Токен до", "—", p.text_secondary);
        *PROFILE_TONES.lock() = ProfileTones {
            plus_pill: Tone::Muted,
            sub_badge: Tone::Muted,
            sub_tiles: [Tone::Secondary; 4],
            sess_tiles: [Tone::Secondary, Tone::Secondary, Tone::Primary, Tone::Secondary],
        };
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    let is_classic = crate::screens::is_classic(ui, cx);
    let primary_fg = if is_classic {
        palette.text_primary
    } else {
        palette.ivory
    };
    let cta_bg = if is_classic {
        palette.accent_primary
    } else {
        palette.cta_bg
    };
    let cta_fg = if is_classic {
        palette.on_accent
    } else {
        palette.cta_fg
    };

    tint(cx, ui.widget(cx, ids!(page_profile)), palette.bg_outer);
    ui.label(cx, ids!(prof_header_title))
        .set_text_color(cx, primary_fg);
    ui.label(cx, ids!(btn_profile_refresh.content.label))
        .set_text_color(cx, palette.accent_primary);

    for card in [
        ids!(prof_hero_card) as &[LiveId],
        ids!(prof_plus_card),
        ids!(prof_sess_card),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, card),
            palette.bg_card,
            if is_classic {
                palette.border_subtle
            } else {
                palette.hairline_hi
            },
        );
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(prof_avatar_wrap)),
        palette.bg_hover,
        palette.accent_primary,
    );
    ui.label(cx, ids!(prof_avatar_initial))
        .set_text_color(cx, primary_fg);
    let tones = *PROFILE_TONES.lock();
    ui.label(cx, ids!(prof_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(prof_name)).set_text_color(cx, primary_fg);
    ui.label(cx, ids!(prof_plus_pill))
        .set_text_color(cx, tones.plus_pill.color(palette, is_classic));
    ui.label(cx, ids!(prof_meta))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(cx, ui.widget(cx, ids!(btn_prof_plus)), cta_bg, Vec4f::default());
    ui.label(cx, ids!(btn_prof_plus.label))
        .set_text_color(cx, cta_fg);

    for btn in [ids!(btn_prof_stats) as &[LiveId], ids!(btn_prof_copy_link)] {
        tint_with_border(
            cx,
            ui.widget(cx, btn),
            palette.bg_hover,
            palette.hairline_hi,
        );
        ui.label(cx, &[btn[0], id!(label)])
            .set_text_color(cx, primary_fg);
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_prof_logout)),
        palette.danger_bg,
        palette.danger_fg,
    );
    ui.label(cx, ids!(btn_prof_logout.label))
        .set_text_color(cx, palette.danger_fg);

    ui.label(cx, ids!(prof_plus_section_title))
        .set_text_color(cx, primary_fg);
    ui.label(cx, ids!(prof_sub_badge))
        .set_text_color(cx, tones.sub_badge.color(palette, is_classic));
    ui.label(cx, ids!(prof_sub_headline))
        .set_text_color(cx, primary_fg);
    ui.label(cx, ids!(prof_sub_desc))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(prof_options_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(prof_options_list))
        .set_text_color(cx, primary_fg);
    ui.label(cx, ids!(prof_sess_title))
        .set_text_color(cx, primary_fg);

    let sub_tile_ids: [&[LiveId]; 4] = [
        ids!(prof_sub_tile_0),
        ids!(prof_sub_tile_1),
        ids!(prof_sub_tile_2),
        ids!(prof_sub_tile_3),
    ];
    let sess_tile_ids: [&[LiveId]; 4] = [
        ids!(prof_sess_tile_0),
        ids!(prof_sess_tile_1),
        ids!(prof_sess_tile_2),
        ids!(prof_sess_tile_3),
    ];
    for (tile, tone) in sub_tile_ids
        .into_iter()
        .zip(tones.sub_tiles)
        .chain(sess_tile_ids.into_iter().zip(tones.sess_tiles))
    {
        tint_with_border(
            cx,
            ui.widget(cx, tile),
            palette.bg_outer,
            palette.hairline,
        );
        let w = ui.widget(cx, tile);
        w.label(cx, ids!(kicker))
            .set_text_color(cx, palette.text_muted);
        w.label(cx, ids!(val))
            .set_text_color(cx, tone.color(palette, is_classic));
    }

    for stat in [
        ids!(btn_prof_likes) as &[LiveId],
        ids!(btn_prof_playlists),
        ids!(btn_prof_albums),
        ids!(btn_prof_artists),
        ids!(btn_prof_offline),
    ] {
        let w = ui.widget(cx, stat);
        tint_with_border(
            cx,
            w.clone(),
            palette.bg_card,
            if is_classic {
                palette.border_subtle
            } else {
                palette.hairline_hi
            },
        );
        w.label(cx, ids!(body.top_row.num))
            .set_text_color(cx, primary_fg);
        w.label(cx, ids!(body.top_row.arrow))
            .set_text_color(cx, palette.text_muted);
        w.label(cx, ids!(body.lbl))
            .set_text_color(cx, palette.text_secondary);
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &MobileState,
    core: Option<&PlayerCore>,
) -> Vec<UiAction> {
    let is_yt_only = state.provider_mode.is_youtube_only()
        || core.is_some_and(|c| c.is_youtube_only());
    if tapped(ui.widget(cx, ids!(btn_profile_back)), actions, cx) {
        return vec![UiAction::GoBack];
    }
    if tapped(ui.widget(cx, ids!(btn_profile_refresh)), actions, cx) {
        return vec![UiAction::RefreshAccountProfile];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_plus)), actions, cx) {
        if is_yt_only {
            return vec![UiAction::YtOpenAuthSheet];
        }
        let Some(core) = core else {
            return vec![UiAction::ShowToast("Приложение ещё запускается…".into())];
        };
        if core.state.read().account.is_none() {
            return vec![UiAction::ShowAuthOverlay {
                visible: true,
                dismissible: true,
            }];
        }
        return vec![UiAction::OpenExternalUrl("https://plus.yandex.ru/my".into())];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_stats)), actions, cx) {
        return vec![UiAction::Navigate(NavRoute::Stats)];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_copy_link)), actions, cx) {
        if is_yt_only {
            return vec![UiAction::OpenProviderModePicker];
        }
        let login = core
            .and_then(|c| c.state.read().account.as_ref().map(|a| a.account.login.clone()))
            .unwrap_or_default();
        if login.is_empty() {
            return vec![UiAction::ShowToast("Логин профиля ещё не загружен".into())];
        }
        return vec![
            UiAction::CopyToClipboard(format!("https://music.yandex.ru/users/{login}")),
            UiAction::ShowToast("Ссылка на профиль скопирована".into()),
        ];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_logout)), actions, cx) {
        if is_yt_only {
            return vec![UiAction::OpenChoices {
                title: "Выйти из YouTube Music?".into(),
                hint: "Приложение останется в режиме Только YouTube Music как гость.".into(),
                options: vec![crate::state::ChoiceEntry::new(
                    crate::state::ChoiceValue::YtAuthClear,
                    "Выйти из аккаунта YouTube",
                    false,
                )],
            }];
        }
        return vec![UiAction::OpenChoices {
            title: "Выйти из аккаунта?".into(),
            hint: "Нужно будет снова войти через Яндекс.".into(),
            options: vec![crate::state::ChoiceEntry::new(
                crate::state::ChoiceValue::Logout,
                "Выйти",
                false,
            )],
        }];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_likes)), actions, cx) {
        return vec![UiAction::OpenLibraryTab {
            tab: LibrarySubTab::Likes,
            artists_mode: false,
        }];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_playlists)), actions, cx) {
        return vec![UiAction::OpenLibraryTab {
            tab: LibrarySubTab::Playlists,
            artists_mode: false,
        }];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_albums)), actions, cx) {
        return vec![UiAction::OpenLibraryTab {
            tab: LibrarySubTab::Albums,
            artists_mode: false,
        }];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_artists)), actions, cx) {
        return vec![UiAction::OpenLibraryTab {
            tab: LibrarySubTab::Albums,
            artists_mode: true,
        }];
    }
    if tapped(ui.widget(cx, ids!(btn_prof_offline)), actions, cx) {
        return vec![UiAction::OpenLibraryTab {
            tab: LibrarySubTab::Offline,
            artists_mode: false,
        }];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_member_subscription_projects_clear_labels() {
        let now = Utc.with_ymd_and_hms(2026, 12, 19, 12, 0, 0).unwrap();
        let proj = project_subscription(
            SubscriptionSummary::FamilyMember {
                access_confirmed_until: Some("2026-12-25T12:00:00+00:00".into()),
            },
            now,
        );
        assert_eq!(proj.headline, "Семейная подписка активна");
        assert_eq!(proj.badge_text, "Активна");
        assert_eq!(proj.tiles[0].1, "Семейная (участник)");
        assert!(proj.tiles[2].1.contains("25 декабря 2026"));
    }

    #[test]
    fn plus_options_humanize_known_and_custom_slugs() {
        assert_eq!(humanize_plus_option("bookmate"), "Яндекс Книги (Букмейт)");
        assert_eq!(humanize_plus_option("lumen"), "Опция Плюса (Lumen)");
        assert_eq!(humanize_plus_option("custom"), "Custom");
    }

    #[test]
    fn format_price_rounds_whole_units_and_handles_edge_cases() {
        assert_eq!(format_price(199.998, "rub").as_deref(), Some("200 ₽"));
        assert_eq!(format_price(199.004, "RUB").as_deref(), Some("199 ₽"));
        assert_eq!(format_price(199.5, "RUB").as_deref(), Some("199.50 ₽"));
        assert_eq!(format_price(0.001, "RUB").as_deref(), Some("0.00 ₽"));
        assert_eq!(format_price(0.0, "RUB"), None);
        assert_eq!(format_price(-10.0, "RUB"), None);
        assert_eq!(format_price(f64::NAN, "RUB"), None);
        assert_eq!(format_price(f64::INFINITY, "RUB"), None);
    }

    #[test]
    fn humanize_auth_method_maps_core_values() {
        assert_eq!(humanize_auth_method(""), "Яндекс ID");
        assert_eq!(
            humanize_auth_method("Magic QR (Passport)"),
            "QR / код (Яндекс ID)"
        );
        assert_eq!(
            humanize_auth_method("OAuth (автообновление)"),
            "Яндекс ID (OAuth)"
        );
        assert_eq!(
            humanize_auth_method("OAuth-токен"),
            "Токен Яндекс Музыки"
        );
        assert_eq!(humanize_auth_method("Custom"), "Custom");
    }
}
