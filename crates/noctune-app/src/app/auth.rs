use super::*;
use gpui::{canvas, fill, size, Bounds, ClipboardItem};
use noctune_api::{
    encode_qr_matrix, oauth_authorize_url, parse_token_input, DeviceCodeResponse,
};
use noctune_core::{DeviceLoginPoll, MagicQrLoginPoll};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum AuthTab {
    #[default]
    Qr,
    DeviceCode,
    Token,
}

pub(super) struct MagicQrUiState {
    pub qr: Option<(usize, Vec<bool>)>,
    pub expires_at: Instant,
}

pub(super) struct DeviceAuthState {
    pub code: DeviceCodeResponse,
    pub expires_at: Instant,
    pub code_copied: bool,
}

fn format_user_code(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    let chars: Vec<char> = upper.chars().collect();
    if chars.len() == 8 {
        let left: String = chars[..4].iter().collect();
        let right: String = chars[4..].iter().collect();
        format!("{left} · {right}")
    } else {
        upper
    }
}

pub(super) fn render_qr_canvas(side: usize, modules: Arc<Vec<bool>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            if side == 0 || modules.len() < side * side {
                return;
            }
            let avail_w = f32::from(bounds.size.width);
            let avail_h = f32::from(bounds.size.height);
            let cell = (avail_w.min(avail_h) / side as f32).floor().max(1.0);
            let total = cell * side as f32;
            let origin_x = f32::from(bounds.origin.x) + ((avail_w - total) * 0.5).floor();
            let origin_y = f32::from(bounds.origin.y) + ((avail_h - total) * 0.5).floor();
            let ink = rgb(0x0b0b0f);

            for y in 0..side {
                let row = y * side;
                let mut x = 0;
                while x < side {
                    if !modules[row + x] {
                        x += 1;
                        continue;
                    }
                    let start_x = x;
                    while x < side && modules[row + x] {
                        x += 1;
                    }
                    let run = (x - start_x) as f32;
                    let rect = Bounds::new(
                        point(
                            px(origin_x + start_x as f32 * cell),
                            px(origin_y + y as f32 * cell),
                        ),
                        size(px(run * cell), px(cell)),
                    );
                    window.paint_quad(fill(rect, ink));
                }
            }
        },
    )
    .size_full()
}

impl NoctuneApp {
    pub(super) fn cancel_auth_flows(&mut self) {
        self.auth_epoch = self.auth_epoch.wrapping_add(1);
        self.auth_qr = None;
        self.auth_device = None;
        self.auth_flow_loading = false;
        self.auth_busy = false;
    }

    pub(super) fn set_auth_provider_mode(
        &mut self,
        mode: noctune_core::MusicProviderMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.auth_provider_mode == mode {
            return;
        }
        self.auth_provider_mode = mode;
        self.auth_error = None;
        self.yt_auth_error = None;
        self.yt_auth_status_msg = None;
        if mode.is_youtube_only() {
            self.cancel_auth_flows();
            let show_manual = self.yt_auth_show_manual || self.yt_detected_browsers.is_empty();
            self.active_field = if show_manual && !self.is_yt_authenticated() {
                ActiveField::YtCookieImport
            } else {
                ActiveField::None
            };
            if self.active_field != ActiveField::None {
                self.focus_handle.focus(window, cx);
            }
            cx.notify();
            return;
        }
        self.ui.settings.set_provider_mode(mode);
        self.core.mutate_settings(|s| s.set_provider_mode(mode));
        self.active_field = if self.auth_tab == AuthTab::Token {
            ActiveField::AuthToken
        } else {
            ActiveField::None
        };
        if self.active_field != ActiveField::None {
            self.focus_handle.focus(window, cx);
        }
        if self.auth_qr.is_none() && self.auth_device.is_none() && !self.auth_flow_loading {
            self.start_active_auth_flow(true, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn set_auth_tab(
        &mut self,
        tab: AuthTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.auth_tab == tab {
            return;
        }
        self.auth_tab = tab;
        self.auth_error = None;
        self.auth_busy = false;
        if self.auth_provider_mode.is_youtube_only() {
            cx.notify();
            return;
        }
        self.active_field = if tab == AuthTab::Token {
            ActiveField::AuthToken
        } else {
            ActiveField::None
        };
        if self.active_field != ActiveField::None {
            self.focus_handle.focus(window, cx);
        }
        match tab {
            AuthTab::Qr => self.start_magic_qr_auth(true, cx),
            AuthTab::DeviceCode => self.start_device_auth(true, cx),
            AuthTab::Token => {
                self.cancel_auth_flows();
                cx.notify();
            }
        }
    }

    pub(super) fn start_active_auth_flow(&mut self, clear_error: bool, cx: &mut Context<Self>) {
        if self.auth_provider_mode.is_youtube_only() {
            self.cancel_auth_flows();
            if clear_error {
                self.auth_error = None;
            }
            cx.notify();
            return;
        }
        match self.auth_tab {
            AuthTab::Qr => self.start_magic_qr_auth(clear_error, cx),
            AuthTab::DeviceCode => self.start_device_auth(clear_error, cx),
            AuthTab::Token => {
                self.cancel_auth_flows();
                if clear_error {
                    self.auth_error = None;
                }
                cx.notify();
            }
        }
    }

    fn spawn_countdown_ticker(&self, epoch: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.auth_epoch != epoch
                            || !this.auth_required
                            || (this.auth_qr.is_none() && this.auth_device.is_none())
                        {
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn start_magic_qr_auth(&mut self, clear_error: bool, cx: &mut Context<Self>) {
        if self.auth_provider_mode.is_youtube_only() {
            self.cancel_auth_flows();
            cx.notify();
            return;
        }
        self.cancel_auth_flows();
        let epoch = self.auth_epoch;
        self.auth_flow_loading = true;
        if clear_error {
            self.auth_error = None;
        }

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { core.start_magic_qr_login().await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.auth_epoch != epoch || !this.auth_required || this.auth_tab != AuthTab::Qr {
                    return;
                }
                this.auth_flow_loading = false;
                match res {
                    Ok(Ok(session)) => {
                        let qr = encode_qr_matrix(&session.qr_link);
                        let has_qr = qr.is_some();
                        let expires_at = Instant::now() + Duration::from_secs(180);
                        this.auth_qr = Some(MagicQrUiState { qr, expires_at });
                        if has_qr {
                            this.spawn_countdown_ticker(epoch, cx);
                            this.spawn_magic_qr_poller(epoch, session, expires_at, cx);
                        }
                    }
                    Ok(Err(e)) => {
                        this.auth_error = Some(format!("Не удалось получить QR: {e}"));
                    }
                    Err(e) => {
                        this.auth_error = Some(format!("Ошибка запроса QR: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn spawn_magic_qr_poller(
        &self,
        epoch: u64,
        mut session: noctune_api::MagicQrSession,
        expires_at: Instant,
        cx: &mut Context<Self>,
    ) {
        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;

                let still_active = this
                    .update(cx, |this, _| {
                        this.auth_epoch == epoch
                            && this.auth_required
                            && this.auth_tab == AuthTab::Qr
                            && this.auth_qr.is_some()
                    })
                    .unwrap_or(false);
                if !still_active {
                    break;
                }

                if Instant::now() >= expires_at {
                    let _ = this.update(cx, |this, cx| {
                        if this.auth_epoch == epoch {
                            this.auth_qr = None;
                            this.auth_error =
                                Some("QR-код устарел — нажми «Обновить QR»".into());
                            cx.notify();
                        }
                    });
                    break;
                }

                let c = core.clone();
                let (poll, updated_session) = match rt
                    .spawn(async move {
                        let res = c.poll_magic_qr_login(&mut session).await;
                        (res, session)
                    })
                    .await
                {
                    Ok(pair) => pair,
                    Err(e) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_qr = None;
                                this.auth_error = Some(format!("Ошибка проверки QR: {e}"));
                                cx.notify();
                            }
                        });
                        break;
                    }
                };
                session = updated_session;

                match poll {
                    MagicQrLoginPoll::Pending => {}
                    MagicQrLoginPoll::Authorized(_) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.cancel_auth_flows();
                                this.auth_required = false;
                                this.auth_busy = false;
                                this.auth_error = None;
                                this.show_toast("Вход выполнен по QR Яндекс ID");
                                cx.notify();
                            }
                        });
                        break;
                    }
                    MagicQrLoginPoll::Expired => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_qr = None;
                                this.auth_error =
                                    Some("QR-код устарел — нажми «Обновить QR»".into());
                                cx.notify();
                            }
                        });
                        break;
                    }
                    MagicQrLoginPoll::Denied => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_qr = None;
                                this.auth_error = Some("Вход отклонён на телефоне".into());
                                cx.notify();
                            }
                        });
                        break;
                    }
                    MagicQrLoginPoll::Error(msg) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_qr = None;
                                this.auth_error = Some(msg);
                                cx.notify();
                            }
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn start_device_auth(&mut self, clear_error: bool, cx: &mut Context<Self>) {
        if self.auth_provider_mode.is_youtube_only() {
            self.cancel_auth_flows();
            cx.notify();
            return;
        }
        self.cancel_auth_flows();
        let epoch = self.auth_epoch;
        self.auth_flow_loading = true;
        if clear_error {
            self.auth_error = None;
        }

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { core.start_device_login().await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.auth_epoch != epoch
                    || !this.auth_required
                    || this.auth_tab != AuthTab::DeviceCode
                {
                    return;
                }
                this.auth_flow_loading = false;
                match res {
                    Ok(Ok(code)) => {
                        let expires_at = Instant::now() + Duration::from_secs(code.expires_in_secs);
                        this.auth_device = Some(DeviceAuthState {
                            code,
                            expires_at,
                            code_copied: false,
                        });
                        this.spawn_countdown_ticker(epoch, cx);
                        this.spawn_device_auth_poller(epoch, cx);
                    }
                    Ok(Err(e)) => {
                        this.auth_error = Some(format!("Не удалось получить код: {e}"));
                    }
                    Err(e) => {
                        this.auth_error = Some(format!("Ошибка запроса кода: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn spawn_device_auth_poller(&self, epoch: u64, cx: &mut Context<Self>) {
        let Some(ref dev) = self.auth_device else {
            return;
        };
        let device_code = dev.code.device_code.clone();
        let mut interval_secs = dev.code.interval_secs.max(2);
        let expires_at = dev.expires_at;
        let core = self.core.clone();
        let rt = self.rt.clone();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(interval_secs))
                    .await;

                let still_active = this
                    .update(cx, |this, _| {
                        this.auth_epoch == epoch
                            && this.auth_required
                            && this.auth_tab == AuthTab::DeviceCode
                            && this.auth_device.is_some()
                    })
                    .unwrap_or(false);
                if !still_active {
                    break;
                }

                if Instant::now() >= expires_at {
                    let _ = this.update(cx, |this, cx| {
                        if this.auth_epoch == epoch {
                            this.auth_device = None;
                            this.auth_error =
                                Some("Срок действия кода истёк — нажми «Новый код»".into());
                            cx.notify();
                        }
                    });
                    break;
                }

                let c = core.clone();
                let dc = device_code.clone();
                let poll = match rt
                    .spawn(async move { c.poll_device_login(&dc).await })
                    .await
                {
                    Ok(poll) => poll,
                    Err(e) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_device = None;
                                this.auth_error = Some(format!("Ошибка проверки кода: {e}"));
                                cx.notify();
                            }
                        });
                        break;
                    }
                };

                match poll {
                    DeviceLoginPoll::Pending => {}
                    DeviceLoginPoll::SlowDown => {
                        interval_secs = (interval_secs + 5).min(30);
                    }
                    DeviceLoginPoll::Authorized(_) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.cancel_auth_flows();
                                this.auth_required = false;
                                this.auth_busy = false;
                                this.auth_error = None;
                                this.show_toast("Вход выполнен через Яндекс ID");
                                cx.notify();
                            }
                        });
                        break;
                    }
                    DeviceLoginPoll::Expired => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_device = None;
                                this.auth_error =
                                    Some("Срок действия кода истёк — нажми «Новый код»".into());
                                cx.notify();
                            }
                        });
                        break;
                    }
                    DeviceLoginPoll::Denied => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_device = None;
                                this.auth_error = Some("Вход отклонён в Яндекс ID".into());
                                cx.notify();
                            }
                        });
                        break;
                    }
                    DeviceLoginPoll::Error(msg) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.auth_device = None;
                                this.auth_error = Some(msg);
                                cx.notify();
                            }
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn render_auth_tab_pill(
        &self,
        id: &'static str,
        label: &'static str,
        tab: AuthTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.auth_tab == tab;
        div()
            .id(id)
            .flex_1()
            .h_full()
            .rounded_full()
            .bg(if active {
                theme::accent_gold()
            } else {
                rgba(0x00000000).into()
            })
            .text_xs()
            .font_weight(if active {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active {
                theme::text_on_accent()
            } else {
                theme::text_secondary()
            })
            .hover(move |s| {
                if active {
                    s
                } else {
                    s.text_color(theme::white())
                }
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |this, _, window, cx| this.set_auth_tab(tab, window, cx)))
            .child(label)
    }

    fn render_auth_provider_mode_pill(
        &self,
        id: &'static str,
        mode: noctune_core::MusicProviderMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.auth_provider_mode == mode;
        let active_bg = if mode.is_youtube_only() {
            theme::danger_red()
        } else {
            theme::accent_gold()
        };
        let active_fg = if mode.is_youtube_only() {
            theme::white()
        } else {
            theme::text_on_accent()
        };
        div()
            .id(id)
            .flex_1()
            .h_full()
            .rounded_full()
            .bg(if active {
                active_bg
            } else {
                rgba(0x00000000).into()
            })
            .text_xs()
            .font_weight(if active {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active {
                active_fg
            } else {
                theme::text_secondary()
            })
            .hover(move |s| {
                if active {
                    s
                } else {
                    s.text_color(theme::white())
                }
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_auth_provider_mode(mode, window, cx)
            }))
            .child(mode.short_label_ru())
    }

    pub(super) fn render_auth(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.auth_provider_mode;
        let provider_segmented = div()
            .w_full()
            .h(px(36.))
            .p(px(3.))
            .rounded_full()
            .bg(theme::bg_outer())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .items_center()
            .gap(px(3.))
            .child(self.render_auth_provider_mode_pill(
                "auth_mode_hybrid",
                noctune_core::MusicProviderMode::Hybrid,
                cx,
            ))
            .child(self.render_auth_provider_mode_pill(
                "auth_mode_ym",
                noctune_core::MusicProviderMode::YandexOnly,
                cx,
            ))
            .child(self.render_auth_provider_mode_pill(
                "auth_mode_yt",
                noctune_core::MusicProviderMode::YoutubeOnly,
                cx,
            ));

        let subtitle = match mode {
            noctune_core::MusicProviderMode::Hybrid => "Вход в Яндекс Музыку и YouTube Music",
            noctune_core::MusicProviderMode::YandexOnly => "Вход в Яндекс Музыку",
            noctune_core::MusicProviderMode::YoutubeOnly => "Вход в YouTube Music (без Яндекса)",
        };

        let card_w = self.s(396.0).min((self.viewport_w - 32.0).max(300.0));
        let mut card = div()
            .w(px(card_w))
            .flex_shrink_0()
            .p(px(28.))
            .rounded(px(20.))
            .bg(theme::bg_island())
            .border_1()
            .border_color(theme::hairline())
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child("Noctune"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(subtitle),
                    ),
            )
            .child(provider_segmented);

        if mode.is_youtube_only() {
            let yt = &self.ui.settings.yt_music;
            let yt_authed = self.is_yt_authenticated();
            let browsers = self.yt_detected_browsers.clone();
            let show_manual = self.yt_auth_show_manual || browsers.is_empty();
            let cookie_masked = if self.yt_cookie_buf.is_empty() {
                String::new()
            } else {
                let char_len = self.yt_cookie_buf.chars().count();
                format!("{} ({char_len} симв.)", "•".repeat(char_len.min(20)))
            };

            if yt_authed {
                let yt_name = if !yt.account_name.trim().is_empty() {
                    yt.account_name.trim().to_string()
                } else {
                    "Аккаунт YouTube Music".to_string()
                };
                let yt_handle = yt.account_handle.trim().to_string();
                let yt_avatar = (!yt.account_avatar_url.trim().is_empty())
                    .then(|| yt.account_avatar_url.trim().to_string());
                let badge = if yt.account_is_premium {
                    "YouTube Premium"
                } else {
                    "Авторизован"
                };

                card = card
                    .child(
                        div()
                            .w_full()
                            .p_3p5()
                            .rounded(px(14.))
                            .bg(theme::bg_outer())
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(if let Some(url) = yt_avatar {
                                self.cover_img(Some(url), 42.0, 21.0).into_any_element()
                            } else {
                                let ch = yt_name
                                    .chars()
                                    .next()
                                    .unwrap_or('Y')
                                    .to_uppercase()
                                    .to_string();
                                div()
                                    .size(px(42.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(theme::danger_red())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(ch)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child(yt_name.clone()),
                                    )
                                    .when(!yt_handle.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(yt_handle),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if yt.account_is_premium {
                                                theme::accent_gold()
                                            } else {
                                                theme::badge_green()
                                            })
                                            .child(badge),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("auth_yt_continue_authed")
                            .w_full()
                            .h(px(42.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_provider_mode(
                                    noctune_core::MusicProviderMode::YoutubeOnly,
                                    cx,
                                );
                            }))
                            .child(format!("Открыть как {yt_name}")),
                    )
                    .child(
                        div()
                            .id("auth_yt_switch_logout")
                            .w_full()
                            .h(px(36.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_yt_cookies(cx);
                            }))
                            .child("Сменить аккаунт / Выйти"),
                    );
            } else {
                card = card.child(
                    div()
                        .w_full()
                        .text_center()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child("Работает полностью без аккаунта Яндекса: войди для своих лайков, плейлистов и 256 кбит/с Premium — или открой сразу в гостевом режиме."),
                );

                // Prominent 1-click guest entry into full YouTube Music mode
                card = card.child(
                    div()
                        .id("auth_yt_open_guest")
                        .w_full()
                        .h(px(44.))
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.82))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_on_accent())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_provider_mode(
                                noctune_core::MusicProviderMode::YoutubeOnly,
                                cx,
                            );
                        }))
                        .child("Открыть YouTube Music (без входа)"),
                );

                if !browsers.is_empty() {
                    let mut browser_chips = div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap_1p5();
                    for b in browsers {
                        let kind = b.kind;
                        let chip_id =
                            SharedString::from(format!("auth_yt_browser_{kind:?}"));
                        let chip_lbl = if b.profile_count > 1 {
                            format!("{} ({})", b.label, b.profile_count)
                        } else {
                            b.label
                        };
                        browser_chips = browser_chips.child(
                            div()
                                .id(chip_id)
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .when(!self.yt_auth_busy, |d| {
                                    d.hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer()
                                })
                                .when(self.yt_auth_busy, |d| d.opacity(0.55))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.yt_login_from_browser(Some(kind), cx);
                                }))
                                .child(chip_lbl),
                        );
                    }

                    card = card.child(
                        div()
                            .w_full()
                            .p_3p5()
                            .rounded(px(14.))
                            .bg(theme::bg_outer())
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(
                                div()
                                    .w_full()
                                    .text_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child("Быстрый вход из браузера"),
                            )
                            .child(
                                div()
                                    .id("auth_yt_browser_auto")
                                    .w_full()
                                    .h(px(38.))
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .when(!self.yt_auth_busy, |d| {
                                        d.hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer()
                                    })
                                    .when(self.yt_auth_busy, |d| d.opacity(0.6))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.yt_login_from_browser(None, cx);
                                    }))
                                    .child(if self.yt_auth_busy {
                                        "Ищу сессию YouTube в браузере…"
                                    } else {
                                        "Войти из браузера (1 клик)"
                                    }),
                            )
                            .child(browser_chips)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .id("auth_yt_open_web")
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .hover(|s| s.text_color(theme::white()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let _ = open::that("https://music.youtube.com");
                                                this.show_toast(
                                                    "Войди на music.youtube.com, затем нажми «Войти из браузера»",
                                                );
                                                cx.notify();
                                            }))
                                            .child("Открыть music.youtube.com"),
                                    )
                                    .child(
                                        div()
                                            .id("auth_yt_toggle_manual")
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .hover(|s| s.text_color(theme::white()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.yt_auth_show_manual =
                                                    !this.yt_auth_show_manual;
                                                if this.yt_auth_show_manual {
                                                    this.active_field =
                                                        ActiveField::YtCookieImport;
                                                    this.focus_handle.focus(window, cx);
                                                } else if this.active_field
                                                    == ActiveField::YtCookieImport
                                                {
                                                    this.active_field = ActiveField::None;
                                                }
                                                cx.notify();
                                            }))
                                            .child(if self.yt_auth_show_manual {
                                                "Скрыть ручной ввод"
                                            } else {
                                                "Вручную (cURL / Код)"
                                            }),
                                    ),
                            ),
                    );
                }

                if show_manual {
                    card = card.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(self.render_input_box(
                                "auth_yt_cookie_in",
                                ActiveField::YtCookieImport,
                                &cookie_masked,
                                "Copy as cURL, cookies.txt или noctune-ytauth://...",
                                cx,
                            ))
                            .child(
                                div()
                                    .id("auth_yt_cookie_submit")
                                    .w_full()
                                    .h(px(36.))
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .when(!self.yt_auth_busy, |d| {
                                        d.hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer()
                                    })
                                    .when(self.yt_auth_busy, |d| d.opacity(0.6))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.yt_auth_busy {
                                            return;
                                        }
                                        let val = this.yt_cookie_buf.clone();
                                        if val.trim().is_empty() {
                                            this.yt_auth_status_msg = None;
                                            this.yt_auth_error = Some(
                                                "Вставь cURL, cookies.txt или ссылку noctune-ytauth://..."
                                                    .into(),
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        this.save_yt_cookies(val, cx);
                                    }))
                                    .child(if self.yt_auth_busy {
                                        "Проверяю вход…"
                                    } else {
                                        "Войти с данными YouTube Music"
                                    }),
                            ),
                    );
                }
            }

            if let Some(ref msg) = self.yt_auth_status_msg {
                card = card.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(theme::with_alpha(theme::badge_green(), 0.14))
                        .text_xs()
                        .text_color(theme::badge_green())
                        .child(msg.clone()),
                );
            }
            if let Some(ref err) = self.yt_auth_error {
                card = card.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(rgba(0xff4d6d18))
                        .text_xs()
                        .text_color(theme::danger_red())
                        .child(err.clone()),
                );
            }

            // Subtle E2E cloud sync pairing button (transfers YT auth from another PC!)
            card = card.child(
                div()
                    .w_full()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .child(
                        div()
                            .id("auth_yt_sync_pairing")
                            .w_full()
                            .h(px(36.))
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let raw = cx.read_from_clipboard().and_then(|c| c.text());
                                if let Some(text) = raw
                                    && !text.trim().is_empty()
                                {
                                    this.apply_pasted_sync_pairing(&text, cx);
                                } else {
                                    this.show_toast(
                                        "Буфер обмена пуст — скопируй код синхронизации (noctune://sync?…)",
                                    );
                                    cx.notify();
                                }
                            }))
                            .child("Подключить по коду синхронизации"),
                    ),
            );

            return div()
                .id("auth_scroll")
                .size_full()
                .overflow_y_scroll()
                .bg(theme::bg_outer())
                .child(
                    div()
                        .w_full()
                        .min_h_full()
                        .px_4()
                        .py_6()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .child(card),
                );
        }

        let segmented = div()
            .w_full()
            .h(px(36.))
            .p(px(3.))
            .rounded_full()
            .bg(theme::bg_outer())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .items_center()
            .gap(px(3.))
            .child(self.render_auth_tab_pill("auth_tab_qr", "QR-код", AuthTab::Qr, cx))
            .child(self.render_auth_tab_pill(
                "auth_tab_code",
                "Через код",
                AuthTab::DeviceCode,
                cx,
            ))
            .child(self.render_auth_tab_pill("auth_tab_tok", "Токен", AuthTab::Token, cx));

        card = card.child(segmented);

        // Active tab body
        match self.auth_tab {
            AuthTab::Qr => {
                if let Some(ref qr_state) = self.auth_qr {
                    if let Some((side, ref modules)) = qr_state.qr {
                        let rem = qr_state
                            .expires_at
                            .saturating_duration_since(Instant::now())
                            .as_secs();
                        let countdown = format!("{:02}:{:02}", rem / 60, rem % 60);

                        let qr_box = div()
                            .w(px(224.))
                            .h(px(224.))
                            .p(px(14.))
                            .rounded(px(16.))
                            .bg(rgb(0xffffff))
                            .child(render_qr_canvas(side, Arc::new(modules.clone())));

                        card = card
                            .child(qr_box)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .child("Наведи камеру телефона"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child("Откроется приложение Яндекс — нажми «Войти»"),
                                    )
                                    .child(
                                        div()
                                            .id("auth_qr_to_code_hint")
                                            .w_full()
                                            .pt_0p5()
                                            .text_center()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .hover(|s| s.text_color(theme::text_secondary()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.set_auth_tab(AuthTab::DeviceCode, window, cx);
                                            }))
                                            .child("Нужно мобильное приложение Яндекс · нет под рукой? Перейди на «Код»"),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child(format!("Ожидание • {countdown}")),
                                    )
                                    .child(
                                        div()
                                            .id("auth_refresh_qr")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::accent_gold())
                                            .hover(|s| s.text_color(theme::accent_gold_hover()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_magic_qr_auth(true, cx);
                                            }))
                                            .child("Обновить QR"),
                                    ),
                            );
                    } else {
                        card = card
                            .child(
                                div()
                                    .w_full()
                                    .p_4()
                                    .rounded(px(14.))
                                    .bg(theme::bg_outer())
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .text_center()
                                            .child("QR-код недоступен"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .text_center()
                                            .child("Не удалось сгенерировать матрицу QR — попробуй обновить или войди через код в браузере."),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("auth_qr_fallback_code")
                                            .flex_1()
                                            .h(px(40.))
                                            .rounded_full()
                                            .bg(theme::accent_gold())
                                            .hover(|s| s.bg(theme::accent_gold_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_on_accent())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.set_auth_tab(AuthTab::DeviceCode, window, cx);
                                            }))
                                            .child("Через код"),
                                    )
                                    .child(
                                        div()
                                            .id("auth_refresh_qr_err")
                                            .px_4()
                                            .h(px(40.))
                                            .rounded_full()
                                            .bg(theme::bg_chip())
                                            .hover(|s| s.bg(theme::bg_chip_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_magic_qr_auth(true, cx);
                                            }))
                                            .child("Обновить QR"),
                                    ),
                            );
                    }
                } else if self.auth_flow_loading || self.auth_busy {
                    card = card.child(
                        div()
                            .w(px(224.))
                            .h(px(224.))
                            .rounded(px(16.))
                            .bg(theme::bg_outer())
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(if self.auth_busy {
                                "Проверяю сессию..."
                            } else {
                                "Генерирую QR-код..."
                            }),
                    );
                } else {
                    card = card.child(
                        div()
                            .id("auth_retry_qr")
                            .w_full()
                            .h(px(42.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_magic_qr_auth(true, cx);
                            }))
                            .child("Получить QR-код"),
                    );
                }
            }

            AuthTab::DeviceCode => {
                if let Some(ref dev) = self.auth_device {
                    let rem = dev
                        .expires_at
                        .saturating_duration_since(Instant::now())
                        .as_secs();
                    let countdown = format!("{:02}:{:02}", rem / 60, rem % 60);
                    let pretty_code = format_user_code(&dev.code.user_code);
                    let raw_copy = dev.code.user_code.clone();
                    let raw_open = dev.code.user_code.clone();
                    let complete_url = dev.code.verification_url_complete();
                    let verify_url = if complete_url.trim().is_empty() {
                        dev.code.verification_url.clone()
                    } else {
                        complete_url
                    };
                    let copied = dev.code_copied;

                    card = card
                        .child(
                            div()
                                .w_full()
                                .text_center()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child("Введи этот код на ya.ru/device в браузере"),
                        )
                        .child(
                            div()
                                .id("auth_copy_code")
                                .w_full()
                                .h(px(60.))
                                .px_4()
                                .rounded(px(12.))
                                .bg(theme::bg_outer())
                                .border_1()
                                .border_color(if copied {
                                    theme::accent_gold()
                                } else {
                                    theme::hairline()
                                })
                                .hover(|s| s.border_color(theme::accent_gold()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        raw_copy.clone(),
                                    ));
                                    if let Some(ref mut d) = this.auth_device {
                                        d.code_copied = true;
                                    }
                                    this.show_toast("Код скопирован в буфер");
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(pretty_code),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if copied {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(if copied { "✓ Скопирован" } else { "Копировать" }),
                                ),
                        )
                        .child(
                            div()
                                .id("auth_open_device")
                                .w_full()
                                .h(px(42.))
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_on_accent())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        raw_open.clone(),
                                    ));
                                    if let Some(ref mut d) = this.auth_device {
                                        d.code_copied = true;
                                    }
                                    let paste_key = if cfg!(target_os = "macos") {
                                        "⌘V"
                                    } else {
                                        "Ctrl+V"
                                    };
                                    match open::that(&verify_url) {
                                        Ok(()) => {
                                            this.show_toast(format!(
                                                "Код скопирован — подтверди вход в браузере (или вставь {paste_key} на ya.ru/device)"
                                            ));
                                        }
                                        Err(e) => {
                                            this.show_toast(format!(
                                                "Не удалось открыть браузер ({e}) — код скопирован, вставь {paste_key} на ya.ru/device"
                                            ));
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child("Открыть ya.ru/device"),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(format!("Ожидание • {countdown}")),
                                )
                                .child(
                                    div()
                                        .id("auth_refresh_code")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::accent_gold())
                                        .hover(|s| s.text_color(theme::accent_gold_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_device_auth(true, cx);
                                        }))
                                        .child("Новый код"),
                                ),
                        );
                } else if self.auth_flow_loading || self.auth_busy {
                    card = card.child(
                        div()
                            .w_full()
                            .h(px(96.))
                            .rounded(px(12.))
                            .bg(theme::bg_outer())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(if self.auth_busy {
                                "Проверяю сессию..."
                            } else {
                                "Запрашиваю код у Яндекс ID..."
                            }),
                    );
                } else {
                    card = card.child(
                        div()
                            .id("auth_retry_device")
                            .w_full()
                            .h(px(42.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_device_auth(true, cx);
                            }))
                            .child("Получить код"),
                    );
                }
            }

            AuthTab::Token => {
                card = card
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(self.render_input_box(
                                "auth_tok_in",
                                ActiveField::AuthToken,
                                &self.token_input,
                                "Токен y0_... или URL с #access_token=",
                                cx,
                            ))
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("После входа в браузере скопируй адрес страницы (с #access_token=...) и нажми «Из буфера»"),
                            ),
                    )
                    .child(
                        div()
                            .id("auth_submit")
                            .w_full()
                            .h(px(42.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .when(!self.auth_busy, |d| {
                                d.hover(|s| s.bg(theme::accent_gold_hover())).cursor_pointer()
                            })
                            .when(self.auth_busy, |d| d.opacity(0.6))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .on_click(cx.listener(|this, _, _, cx| this.submit_token(cx)))
                            .child(if self.auth_busy { "Вход..." } else { "Войти" }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("auth_paste_clip")
                                    .flex_1()
                                    .h(px(36.))
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .when(!self.auth_busy, |d| {
                                        d.hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer()
                                    })
                                    .when(self.auth_busy, |d| d.opacity(0.55))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.auth_busy {
                                            return;
                                        }
                                        let raw = cx
                                            .read_from_clipboard()
                                            .and_then(|c| c.text());
                                        let safe_candidate = raw
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|t| {
                                                let stripped = t
                                                    .strip_prefix("OAuth ")
                                                    .or_else(|| t.strip_prefix("Bearer "))
                                                    .unwrap_or(t)
                                                    .trim();
                                                t.contains("access_token=")
                                                    || stripped.starts_with("y0_")
                                            });
                                        if let Some(text) = safe_candidate
                                            && let Some(tok) = parse_token_input(text)
                                        {
                                            this.token_input = tok;
                                            this.submit_token(cx);
                                        } else {
                                            this.auth_error = Some(
                                                "В буфере не найден токен y0_... или access_token="
                                                    .into(),
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child("Из буфера"),
                            )
                            .child(
                                div()
                                    .id("auth_open_br")
                                    .flex_1()
                                    .h(px(36.))
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        match open::that(oauth_authorize_url()) {
                                            Ok(()) => this.show_toast("Открыл OAuth в браузере"),
                                            Err(e) => this.show_toast(format!(
                                                "Не удалось открыть браузер: {e}"
                                            )),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Открыть OAuth"),
                            ),
                    );
            }
        }

        if let Some(ref e) = self.auth_error {
            card = card.child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .bg(rgba(0xff4d6d18))
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(e.clone()),
            );
        }

        // Single clean bottom action: auto-import from installed official Yandex Music app
        card = card.child(
            div()
                .w_full()
                .pt_2()
                .border_t_1()
                .border_color(theme::hairline())
                .child(
                    div()
                        .id("auth_auto")
                        .w_full()
                        .h(px(36.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .when(!self.auth_busy, |d| {
                            d.hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer()
                        })
                        .when(self.auth_busy, |d| d.opacity(0.55))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.auth_busy {
                                return;
                            }
                            this.cancel_auth_flows();
                            this.auth_busy = true;
                            this.auth_error = None;
                            let epoch = this.auth_epoch;
                            let probe = cx
                                .background_executor()
                                .spawn(async move { noctune_api::discover_external_token() });
                            cx.spawn(async move |this, cx| {
                                let found = probe.await;
                                let _ = this.update(cx, |this, cx| {
                                    if !this.auth_required {
                                        this.auth_busy = false;
                                        return;
                                    }
                                    if this.auth_epoch != epoch {
                                        return;
                                    }
                                    this.auth_busy = false;
                                    if let Some(tok) =
                                        found.as_deref().and_then(parse_token_input)
                                    {
                                        this.token_input = tok;
                                        this.submit_token(cx);
                                    } else {
                                        this.auth_error = Some(
                                            "Сессия официального приложения на ПК не найдена".into(),
                                        );
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            cx.notify();
                        }))
                        .child(if self.auth_busy {
                            "Ищу сессию…"
                        } else {
                            "Автоимпорт из Я.Музыки на ПК"
                        }),
                ),
        );

        div()
            .id("auth_scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(theme::bg_outer())
            .child(
                div()
                    .w_full()
                    .min_h_full()
                    .px_4()
                    .py_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(card),
            )
    }
}
