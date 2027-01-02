use super::*;

#[derive(Default)]
struct Reveal {
    progress: f32,
    last_tick: Option<Instant>,
}

impl Reveal {
    fn step(&mut self, open: bool, now: Instant) -> bool {
        let dt = self.last_tick.map_or(0.0, |prev| {
            now.saturating_duration_since(prev).as_secs_f32()
        });
        let duration = if open { 0.36 } else { 0.24 };
        let active = theme::advance(&mut self.progress, open, dt, duration);
        self.last_tick = active.then_some(now);
        active
    }

    fn rect(&self, origin: Bounds<Pixels>, destination: Bounds<Pixels>) -> Bounds<Pixels> {
        let t = theme::smoothstep(self.progress);
        let mix = |start: Pixels, end: Pixels| start + (end - start) * t;
        Bounds {
            origin: point(
                mix(origin.left(), destination.left()),
                mix(origin.top(), destination.top()),
            ),
            size: size(
                px(f32::from(mix(origin.size.width, destination.size.width)).max(0.0)),
                px(f32::from(mix(origin.size.height, destination.size.height)).max(0.0)),
            ),
        }
    }
}

impl News {
    pub(super) fn animate(&mut self, now: Instant) -> bool {
        self.reveal.step(self.open, now)
    }
}

#[derive(Default)]
pub(super) struct News {
    bell: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    reveal: Reveal,
    pub(super) open: bool,
    selected: String,
    pub(super) releases: Vec<Release>,
    stable_rollback: Option<updater::StableRollbackTarget>,
    loaded_with_prereleases: Option<bool>,
    history_loaded: bool,
    loading: bool,
    failed: bool,
}

pub(super) struct Release {
    tag: String,
    date: String,
    prerelease: bool,
    rows: Vec<Note>,
}

#[derive(Debug, PartialEq)]
enum Note {
    Heading(String),
    Paragraph(String),
    Item(String, String),
}

fn parse_notes(body: &str) -> Vec<Note> {
    body.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "---")
        .filter_map(|s| {
            let heading = s.starts_with('#');
            let bullet = s.starts_with("- ") || s.starts_with("* ") || s.starts_with("• ");
            let raw = s.trim_start_matches('#').trim();
            let raw = if bullet {
                raw.split_once(' ')?.1.trim()
            } else {
                raw
            };
            let clean = |v: &str| {
                let mut text = v.trim().replace("**", "").replace('`', "");
                while let Some(mid) = text.find("](http") {
                    let Some(start) = text[..mid].rfind('[') else {
                        break;
                    };
                    let Some(end) = text[mid..].find(')') else {
                        break;
                    };
                    text.replace_range(mid..=mid + end, "");
                    text.remove(start);
                }
                text
            };
            if heading {
                let title = clean(raw);
                if title.starts_with("Что нового в Noctune") || title.starts_with("Noctune v")
                {
                    return None;
                }
                return Some(Note::Heading(title));
            }
            if bullet {
                if let Some((title, rest)) = raw.strip_prefix("**").and_then(|v| v.split_once("**"))
                {
                    return Some(Note::Item(
                        clean(title.trim_end_matches(':')),
                        clean(rest.trim_start_matches(':')),
                    ));
                }
                return Some(Note::Item(String::new(), clean(raw)));
            }
            Some(Note::Paragraph(clean(raw)))
        })
        .collect()
}

fn release_date(iso: &str) -> String {
    const MONTHS: [&str; 12] = [
        "янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
    ];
    use chrono::Datelike;
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|d| {
            let local = d.with_timezone(&chrono::Local);
            format!(
                "{} {} {}",
                local.day(),
                MONTHS[local.month0() as usize],
                local.year()
            )
        })
        .unwrap_or_default()
}

impl NoctuneApp {
    pub(super) fn load_news(&mut self, tag: String, cx: &mut Context<Self>) {
        self.news.selected = tag;
        self.news.open = true;
        let show_prereleases = self.ui.settings.beta_updates_enabled;
        if self.news.loading
            || (self.news.history_loaded
                && !self.news.failed
                && self.news.loaded_with_prereleases == Some(show_prereleases))
        {
            return;
        }
        self.news.loading = true;
        self.news.failed = false;
        self.news.stable_rollback = None;
        let task = self.rt.spawn(async move {
            updater::release_history().await.map(|records| {
                let rollback = updater::stable_rollback_target(&records);
                let items = records
                    .into_iter()
                    .filter(|r| show_prereleases || !r.prerelease)
                    .map(|r| Release {
                        tag: r.tag_name,
                        date: release_date(&r.published_at),
                        prerelease: r.prerelease,
                        rows: parse_notes(&r.body),
                    })
                    .collect::<Vec<_>>();
                (items, rollback)
            })
        });
        cx.spawn(async move |this, cx| {
            let releases = task.await.ok().and_then(Result::ok);
            let _ = this.update(cx, |this, cx| {
                this.news.loading = false;
                if let Some((items, rollback)) = releases {
                    this.news.releases = items;
                    this.news.stable_rollback = rollback;
                    this.news.history_loaded = true;
                    this.news.loaded_with_prereleases = Some(show_prereleases);
                } else {
                    this.news.failed = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn close_news(&mut self) {
        self.news.open = false;
        let selected_update = self
            .available_update
            .as_ref()
            .or_else(|| {
                self.ui
                    .settings
                    .beta_updates_enabled
                    .then_some(self.available_prerelease.as_ref())
                    .flatten()
            });
        if let Some(info) = selected_update.filter(|info| self.news.selected == info.tag) {
            self.update_banner_dismissed_ver = Some(info.version.clone());
        }
    }

    pub(super) fn release_bell(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let bell = self.news.bell.clone();
        let available_update = self.available_update.as_ref().or_else(|| {
            self.ui
                .settings
                .beta_updates_enabled
                .then_some(self.available_prerelease.as_ref())
                .flatten()
        });
        let unread = available_update.map_or_else(
            || self.ui.settings.last_seen_release != updater::CURRENT_VERSION,
            |info| self.update_banner_dismissed_ver.as_ref() != Some(&info.version),
        );
        div()
            .id("release_bell")
            .size(self.spx(32.))
            .rounded_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if self.news.open {
                theme::bg_chip_hover()
            } else {
                theme::bg_chip()
            })
            .hover(|s| s.bg(theme::bg_chip_hover()))
            .child(
                canvas(move |bounds, _, _| bell.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(icon(Icon::Bell, 17., theme::text_primary()))
            .when(unread, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .right(px(3.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(theme::accent_gold()),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| {
                if this.news.open {
                    this.close_news();
                } else {
                    let available_update = this.available_update.clone().or_else(|| {
                        this.ui
                            .settings
                            .beta_updates_enabled
                            .then(|| this.available_prerelease.clone())
                            .flatten()
                    });
                    let tag = if let Some(info) = available_update {
                        this.update_banner_dismissed_ver = Some(info.version.clone());
                        info.tag.clone()
                    } else {
                        this.core.acknowledge_release(updater::CURRENT_VERSION);
                        this.ui.settings.last_seen_release = updater::CURRENT_VERSION.into();
                        format!("v{}", updater::CURRENT_VERSION)
                    };
                    this.load_news(tag, cx);
                }
                cx.notify();
            }))
    }

    fn release_reader(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut reader = div()
            .id(SharedString::from(format!("notes-{}", self.news.selected)))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_5()
            .py_3()
            .flex()
            .flex_col()
            .gap_3();
        let entry = self
            .news
            .releases
            .iter()
            .find(|r| r.tag == self.news.selected);
        if let Some(entry) = entry.filter(|r| !r.rows.is_empty()) {
            for row in &entry.rows {
                let element = match row {
                    Note::Heading(title) => div()
                        .pt_2()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::accent_gold())
                        .child(title.clone()),
                    Note::Paragraph(text) => div()
                        .text_sm()
                        .text_color(theme::text_primary())
                        .child(text.clone()),
                    Note::Item(title, body) => div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .mt(px(7.))
                                .size(px(5.))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(theme::accent_gold()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .text_sm()
                                .when(!title.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title.clone()),
                                    )
                                })
                                .when(!body.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_color(theme::text_secondary())
                                            .child(body.clone()),
                                    )
                                }),
                        ),
                };
                reader = reader.child(element.flex_shrink_0());
            }
        } else if self.news.loading {
            reader = reader.child("Загружаю историю релизов…");
        } else {
            reader = reader
                .child(if self.news.failed {
                    "Не удалось получить историю с GitHub."
                } else {
                    "У этой версии нет описания."
                })
                .when(self.news.failed, |d| {
                    d.child(self.action_chip(
                        "retry_news",
                        "Повторить",
                        cx.listener(|this, _, _, cx| {
                            this.load_news(this.news.selected.clone(), cx);
                            cx.notify();
                        }),
                    ))
                });
        }
        reader
    }

    pub(super) fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.fullscreen || (!self.news.open && self.news.reveal.progress <= 0.) {
            return None;
        }
        let selected = &self.news.selected;
        let rollback_info = match &self.news.stable_rollback {
            Some(updater::StableRollbackTarget::Available(info)) => Some(info.clone()),
            _ => None,
        };
        let info_install = self.available_update.clone().or_else(|| {
            self.ui
                .settings
                .beta_updates_enabled
                .then(|| self.available_prerelease.clone())
                .flatten()
        }).filter(|info| {
            info.tag == *selected
                && rollback_info.as_ref().is_none_or(|stable| stable.tag != info.tag)
        });
        let details_release_url = update_release_url(selected);
        let current = format!("v{}", updater::CURRENT_VERSION);
        let prog = if info_install.is_some() || rollback_info.is_some() {
            self.update_progress
        } else {
            None
        };
        let vw = if self.viewport_w.is_finite() {
            self.viewport_w.max(0.0)
        } else {
            820.0
        };
        let vh = if self.viewport_h.is_finite() {
            self.viewport_h.max(0.0)
        } else {
            600.0
        };
        let width = (vw - 48.).clamp(280., 820.);
        let height = (vh - 78.).clamp(180., 600.);
        let destination = Bounds {
            origin: point(
                px(((vw - width) * 0.5).max(0.0)),
                px(((vh - height) * 0.5).max(0.0)),
            ),
            size: size(px(width), px(height)),
        };
        let origin = self.news.bell.get().unwrap_or_else(|| Bounds {
            origin: point(px((vw - 76.).max(0.0)), px(self.top_inset() + 8.)),
            size: size(px(32.), px(32.)),
        });
        let frame = self.news.reveal.rect(origin, destination);
        let progress = theme::smoothstep(self.news.reveal.progress);
        let content = theme::smoothstep(((progress - 0.32) / 0.68).clamp(0., 1.));
        let radius = (0.5 * f32::from(origin.size.width) * (1. - progress) + 22. * progress).max(0.);
        let glass = self.is_liquid_glass();
        let accent = theme::accent_gold();
        let versions_w = (width * 0.24).clamp(115., 172.).min(width * 0.45);
        let mut versions = div()
            .id("release_history")
            .w(px(versions_w))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(theme::with_alpha(
                theme::bg_outer(),
                if glass { 0.10 } else { 0.28 },
            ))
            .overflow_y_scroll()
            .child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("История версий"),
            );
        for release in &self.news.releases {
            let tag = release.tag.clone();
            let active = tag == *selected;
            versions = versions.child(
                div()
                    .id(SharedString::from(format!("archive-{tag}")))
                    .rounded(px(11.))
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme::with_alpha(accent, 0.15)).text_color(accent)
                    })
                    .when(!active, |d| d.hover(|s| s.bg(theme::bg_chip_hover())))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(tag.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "{} · {}",
                                release.date,
                                if release.prerelease { "Бета" } else { "Стабильная" },
                            )),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.news.selected.clone_from(&tag);
                        cx.notify();
                    })),
            );
        }
        let badge = if selected == &current {
            "Установлена"
        } else if rollback_info.as_ref().is_some_and(|info| info.tag == *selected) {
            "Стабильная · Доступен откат"
        } else if info_install.is_some() {
            "Доступно обновление"
        } else {
            "Архив"
        };
        let details = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_5()
                    .py_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .bg(linear_gradient(
                        110.,
                        linear_color_stop(theme::with_alpha(accent, 0.17), 0.),
                        linear_color_stop(theme::with_alpha(accent, 0.01), 1.),
                    ))
                    .child(
                        div()
                            .size(px(42.))
                            .flex_shrink_0()
                            .rounded(px(14.))
                            .bg(theme::with_alpha(accent, 0.14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Sparkles, 23., accent)),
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
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Что нового"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("Noctune {selected}  ·  {badge}")),
                            ),
                    )
                    .child(
                        div()
                            .id("close_news")
                            .cursor_pointer()
                            .p_2()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .child(icon(Icon::Close, 16., theme::text_secondary()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_news();
                                cx.notify();
                            })),
                    ),
            )
            .child(self.release_reader(cx))
            .when_some(prog, |d, p| {
                d.child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded_full()
                        .bg(rgba(0xffffff1a))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(p.clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(theme::accent_gold()),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex_shrink_0()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("update_banner_details")
                            .px_2p5()
                            .py_1()
                            .rounded(px(7.))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_news();
                                cx.open_url(&details_release_url);
                                cx.notify();
                            }))
                            .child("Релиз на GitHub"),
                    )
                    .when_some(
                        match &self.news.stable_rollback {
                            Some(updater::StableRollbackTarget::PendingPlatformAsset { version }) => {
                                Some(format!("Нет сборки v{version} для этой ОС и архитектуры"))
                            }
                            Some(updater::StableRollbackTarget::NotAvailable) => {
                                Some("Стабильная версия пока недоступна".into())
                            }
                            _ => None,
                        },
                        |d, status| d.child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(status),
                        ),
                    )
                    .when_some(
                        rollback_info.filter(|_| self.update_progress.is_none()),
                        |d, info| {
                            let label = format!(
                                "Вернуться на стабильную v{} и перезапустить",
                                info.version,
                            );
                            d.child(
                                div()
                                    .id("release_history_rollback")
                                    .px_3()
                                    .py_1()
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .bg(theme::accent_gold())
                                    .text_color(theme::text_on_accent())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.update_progress.is_some()
                                            || this.update_checking
                                            || this.prerelease_checking
                                            || this.news.loading
                                        {
                                            return;
                                        }
                                        this.news.selected.clone_from(&info.tag);
                                        this.update_progress = Some(0.0);
                                        this.prerelease_installing = false;
                                        this.update_status_msg = Some(format!(
                                            "Возвращаюсь на стабильную v{}…",
                                            info.version,
                                        ));
                                        let core = this.core.clone();
                                        let target = info.clone();
                                        this.rt.spawn(async move {
                                            core.install_update(target).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(label),
                            )
                        },
                    )
                    .when_some(
                        info_install.filter(|_| prog.is_none()),
                        |d, info_install| {
                            d.child(
                                div()
                                    .id("update_banner_install")
                                    .px_3()
                                    .py_1()
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .bg(theme::accent_gold())
                                    .text_color(theme::text_on_accent())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.update_progress.is_some()
                                            || this.update_checking
                                            || this.prerelease_checking
                                        {
                                            return;
                                        }
                                        this.update_progress = Some(0.0);
                                        this.prerelease_installing = false;
                                        this.update_status_msg = Some(format!(
                                            "Скачиваю {}...",
                                            info_install.asset_name
                                        ));
                                        let c = this.core.clone();
                                        let info = info_install.clone();
                                        this.rt.spawn(async move {
                                            c.install_update(info).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child("Обновить Noctune"),
                            )
                        },
                    ),
            );

        let card = div()
            .id("news_panel")
            .w(px(width))
            .h(px(height))
            .rounded(px(22.))
            .overflow_hidden()
            .occlude()
            .flex()
            .text_color(theme::text_primary())
            .when(!glass, |d| {
                d.bg(theme::bg_popover())
                    .border_1()
                    .border_color(theme::hairline())
            })
            .child(versions)
            .child(details);
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .id("news_backdrop")
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .bg(theme::with_alpha(
                            rgb(0x000000).into(),
                            if glass {
                                0.18 * progress
                            } else {
                                0.5 * progress
                            },
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_news();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_news();
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(frame.left())
                        .top(frame.top())
                        .w(frame.size.width)
                        .h(frame.size.height)
                        .rounded(px(radius))
                        .overflow_hidden()
                        .when(!glass && progress > 0., |d| d.shadow(soft_card_shadow()))
                        // Keep the lens on the moving frame, not the full-size text canvas.
                        .when(glass, |d| {
                            d.child(
                                noctune_glass::glass_surface()
                                    .id("release_glass")
                                    .profile(self.lg_view_glass_profile())
                                    .dark_mode(self.glass_dark_mode())
                                    .corner_radius(px(radius))
                                    .elevated(true)
                                    .absolute()
                                    .inset_0()
                                    .size_full(),
                            )
                        })
                        .when(progress < 1., |d| {
                            d.when(!glass, |d| {
                                d.bg(theme::with_alpha(theme::bg_popover(), 1. - content))
                            })
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(1. - theme::smoothstep((progress * 2.5).min(1.)))
                                    .child(icon(Icon::Bell, 17., accent)),
                            )
                        })
                        // Keep the text at its final width so lines never reflow as the mask opens.
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .right_0()
                                .w(px(width))
                                .h(px(height))
                                .opacity(content)
                                .child(card),
                        )
                        .when(progress < 1., |d| {
                            d.child(div().absolute().inset_0().occlude())
                        }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reveal_tracks_the_bell_and_reverses_without_jumping() {
        let start = Instant::now();
        let mut reveal = Reveal::default();
        let bell = Bounds {
            origin: point(px(930.), px(48.)),
            size: size(px(32.), px(32.)),
        };
        let panel = Bounds {
            origin: point(px(100.), px(90.)),
            size: size(px(820.), px(600.)),
        };
        assert!(reveal.step(true, start));
        assert_eq!(reveal.rect(bell, panel), bell);
        let middle = start + Duration::from_millis(180);
        assert!(reveal.step(true, middle));
        let half = reveal.rect(bell, panel);
        assert!(half.left() < bell.left() && half.left() > panel.left());
        assert!(reveal.step(false, middle));
        assert_eq!(reveal.rect(bell, panel), half);
        assert!(!reveal.step(false, start + Duration::from_millis(350)));
        assert_eq!(reveal.rect(bell, panel), bell);
        assert!(reveal.step(true, start + Duration::from_secs(8)));
        assert!(!reveal.step(true, start + Duration::from_secs(9)));
        assert_eq!(reveal.rect(bell, panel), panel);
    }

    #[test]
    fn release_sections_and_bullets() {
        assert_eq!(
            parse_notes(
                "## Что нового в Noctune v0.9.0\n### Звук\n\n- **Новый EQ:** [шесть](https://example.com) полос\n---"
            ),
            vec![
                Note::Heading("Звук".into()),
                Note::Item("Новый EQ".into(), "шесть полос".into())
            ]
        );
    }
    #[test]
    fn long_notes_are_not_cut_off() {
        let body = "ё".repeat(900);
        assert_eq!(parse_notes(&body), vec![Note::Paragraph(body)]);
    }
}
