use super::*;
use gpui::{canvas, fill, size, Bounds, ClipboardItem};
use ym_api::{
    discover_external_token, encode_qr_matrix, oauth_authorize_url, parse_token_input,
    DeviceCodeResponse,
};
use ym_core::DeviceLoginPoll;

pub(super) struct DeviceAuthState {
    pub code: DeviceCodeResponse,
    pub qr: Option<(usize, Vec<bool>)>,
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

fn render_qr_canvas(side: usize, modules: Arc<Vec<bool>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            if side == 0 || modules.len() < side * side {
                return;
            }
            let avail_w = f32::from(bounds.size.width);
            let avail_h = f32::from(bounds.size.height);
            let cell = (avail_w.min(avail_h) / side as f32).floor().max(2.0);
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
                    // Coalesce adjacent dark modules on the same row into one quad for fewer draws.
                    let start_x = x;
                    while x < side && modules[row + x] {
                        x += 1;
                    }
                    let run = (x - start_x) as f32;
                    let rect = Bounds::new(
                        point(px(origin_x + start_x as f32 * cell), px(origin_y + y as f32 * cell)),
                        size(px(run * cell), px(cell)),
                    );
                    window.paint_quad(fill(rect, ink));
                }
            }
        },
    )
    .size_full()
}

impl YmApp {
    pub(super) fn cancel_device_auth(&mut self) {
        self.auth_epoch = self.auth_epoch.wrapping_add(1);
        self.auth_device = None;
        self.auth_device_loading = false;
    }

    pub(super) fn start_device_auth(&mut self, clear_error: bool, cx: &mut Context<Self>) {
        self.auth_epoch = self.auth_epoch.wrapping_add(1);
        let epoch = self.auth_epoch;
        self.auth_device = None;
        self.auth_device_loading = true;
        if clear_error {
            self.auth_error = None;
        }

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { core.start_device_login().await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.auth_epoch != epoch || !this.auth_required {
                    return;
                }
                this.auth_device_loading = false;
                match res {
                    Ok(Ok(code)) => {
                        let url = code.verification_url_complete();
                        let qr = encode_qr_matrix(&url);
                        let expires_at = Instant::now() + Duration::from_secs(code.expires_in_secs);
                        this.auth_device = Some(DeviceAuthState {
                            code,
                            qr,
                            expires_at,
                            code_copied: false,
                        });
                        this.spawn_device_auth_poller(epoch, cx);
                    }
                    Ok(Err(e)) => {
                        this.auth_error = Some(format!("Не удалось получить код Яндекс ID: {e}"));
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

    fn spawn_device_auth_poller(&mut self, epoch: u64, cx: &mut Context<Self>) {
        let Some(ref dev) = self.auth_device else {
            return;
        };
        let device_code = dev.code.device_code.clone();
        let mut interval_secs = dev.code.interval_secs.max(2);
        let expires_at = dev.expires_at;
        let core = self.core.clone();
        let rt = self.rt.clone();

        // 1-second UI countdown ticker while device code is displayed.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.auth_epoch != epoch || !this.auth_required || this.auth_device.is_none() {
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

        // OAuth Device Flow poller.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(interval_secs))
                    .await;

                let still_active = this
                    .update(cx, |this, _| {
                        this.auth_epoch == epoch && this.auth_required && this.auth_device.is_some()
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
                                Some("Срок действия кода истёк — нажми «Обновить код»".into());
                            cx.notify();
                        }
                    });
                    break;
                }

                let c = core.clone();
                let dc = device_code.clone();
                let poll = rt
                    .spawn(async move { c.poll_device_login(&dc).await })
                    .await
                    .unwrap_or(DeviceLoginPoll::Pending);

                match poll {
                    DeviceLoginPoll::Pending => {}
                    DeviceLoginPoll::SlowDown => {
                        interval_secs = (interval_secs + 5).min(30);
                    }
                    DeviceLoginPoll::Authorized(_) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.auth_epoch == epoch {
                                this.cancel_device_auth();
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
                                this.auth_error = Some(
                                    "Срок действия кода истёк — нажми «Обновить код»".into(),
                                );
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

    pub(super) fn render_auth(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut card = div()
            .w(px(520.))
            .p_7()
            .rounded(px(16.))
            .bg(theme::bg_island())
            .border_1()
            .border_color(theme::hairline())
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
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
                                    .child("Вход в Яндекс Музыку • без WebView и копирования токена"),
                            ),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent_gold())
                            .child("Яндекс ID"),
                    ),
            );

        // Primary Device Flow block (QR + prefilled 1-click browser + copyable code)
        if let Some(ref dev) = self.auth_device {
            let rem_secs = dev
                .expires_at
                .saturating_duration_since(Instant::now())
                .as_secs();
            let countdown = format!("{:02}:{:02}", rem_secs / 60, rem_secs % 60);
            let pretty_code = format_user_code(&dev.code.user_code);
            let raw_code_open = dev.code.user_code.clone();
            let raw_code_copy = dev.code.user_code.clone();
            let verify_url = dev.code.verification_url_complete();
            let copied = dev.code_copied;

            let qr_box = if let Some((side, ref modules)) = dev.qr {
                div()
                    .w(px(156.))
                    .h(px(156.))
                    .flex_shrink_0()
                    .p(px(10.))
                    .rounded(px(12.))
                    .bg(rgb(0xffffff))
                    .child(render_qr_canvas(side, Arc::new(modules.clone())))
            } else {
                div()
                    .w(px(156.))
                    .h(px(156.))
                    .flex_shrink_0()
                    .rounded(px(12.))
                    .bg(theme::bg_card())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("QR недоступен")
            };

            card = card.child(
                div()
                    .p_4()
                    .rounded(px(12.))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .gap_4()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1p5()
                            .child(qr_box)
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(theme::text_muted())
                                    .child("Сканируй телефоном"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("Открой Яндекс ID по кнопке ниже — код подставится сам, останется нажать «Войти»:"),
                            )
                            .child(
                                div()
                                    .id("auth_copy_code")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(10.))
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
                                            raw_code_copy.clone(),
                                        ));
                                        if let Some(ref mut d) = this.auth_device {
                                            d.code_copied = true;
                                        }
                                        this.show_toast("Код входа скопирован");
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child(pretty_code),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if copied {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .child(if copied { "✓" } else { "Копировать" }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("auth_open_device")
                                    .h(px(40.))
                                    .px_3()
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
                                            raw_code_open.clone(),
                                        ));
                                        if let Some(ref mut d) = this.auth_device {
                                            d.code_copied = true;
                                        }
                                        let _ = open::that(&verify_url);
                                        this.show_toast(
                                            "Открыл ya.ru/device — код уже подставлен и скопирован",
                                        );
                                        cx.notify();
                                    }))
                                    .child("Войти через Яндекс ID"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(11.))
                                    .text_color(theme::text_muted())
                                    .child(format!("Жду подтверждения • {countdown}"))
                                    .child("ya.ru/device"),
                            ),
                    ),
            );
        } else if self.auth_device_loading || self.auth_busy {
            card = card.child(
                div()
                    .p_6()
                    .rounded(px(12.))
                    .bg(theme::bg_card())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(theme::text_secondary())
                    .child(if self.auth_busy {
                        "Проверяю сессию Яндекс Музыки..."
                    } else {
                        "Запрашиваю код входа у Яндекс ID..."
                    }),
            );
        } else {
            card = card.child(
                div()
                    .id("auth_retry_device")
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
                    .on_click(cx.listener(|this, _, _, cx| this.start_device_auth(true, cx)))
                    .child("Получить код входа Яндекс ID"),
            );
        }

        // Secondary actions bar: refresh code, auto-import from PC, toggle manual token fallback
        card = card.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(self.action_chip(
                    "auth_refresh_code",
                    "Обновить код",
                    cx.listener(|this, _, _, cx| this.start_device_auth(true, cx)),
                ))
                .child(self.action_chip(
                    "auth_auto",
                    "Автоимпорт с ПК",
                    cx.listener(|this, _, _, cx| {
                        if let Some(tok) = discover_external_token() {
                            this.token_input = tok;
                            this.submit_token(cx);
                        } else {
                            this.auth_error = Some(
                                "Сессия официального приложения Яндекс Музыки на ПК не найдена"
                                    .into(),
                            );
                            cx.notify();
                        }
                    }),
                ))
                .child(self.action_chip(
                    "auth_toggle_token",
                    if self.auth_token_fallback_open {
                        "Скрыть вход по токену ▴"
                    } else {
                        "Войти по токену ▾"
                    },
                    cx.listener(|this, _, _, cx| {
                        this.auth_token_fallback_open = !this.auth_token_fallback_open;
                        this.active_field = if this.auth_token_fallback_open {
                            ActiveField::AuthToken
                        } else {
                            ActiveField::None
                        };
                        cx.notify();
                    }),
                )),
        );

        // Collapsible manual OAuth token / URL fallback (power-user escape hatch)
        if self.auth_token_fallback_open {
            card = card.child(
                div()
                    .p_3p5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(self.render_input_box(
                        "auth_tok_in",
                        ActiveField::AuthToken,
                        &self.token_input,
                        "Вставь токен y0_... или URL с #access_token= (Ctrl+V, Enter)...",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.action_chip(
                                "auth_submit",
                                if self.auth_busy { "Вход..." } else { "Войти" },
                                cx.listener(|this, _, _, cx| this.submit_token(cx)),
                            ))
                            .child(self.action_chip(
                                "auth_paste_clip",
                                "Вставить из буфера",
                                cx.listener(|this, _, _, cx| {
                                    if let Some(text) =
                                        cx.read_from_clipboard().and_then(|c| c.text())
                                        && let Some(tok) = parse_token_input(&text)
                                    {
                                        this.token_input = tok;
                                        this.submit_token(cx);
                                    } else {
                                        this.auth_error = Some(
                                            "В буфере обмена не найден токен y0_... или ссылка с access_token="
                                                .into(),
                                        );
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(self.action_chip(
                                "auth_open_br",
                                "Классический OAuth",
                                cx.listener(|this, _, _, cx| {
                                    let _ = open::that(oauth_authorize_url());
                                    this.show_toast("Открыл классический OAuth в браузере");
                                    cx.notify();
                                }),
                            )),
                    ),
            );
        }

        if let Some(ref e) = self.auth_error {
            card = card.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(rgba(0xff4d6d18))
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(e.clone()),
            );
        }

        div()
            .size_full()
            .bg(theme::bg_outer())
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(card)
    }
}
