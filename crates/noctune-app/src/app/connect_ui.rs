use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::{bar_slider, macos_toggle, soft_card_shadow};
use gpui::{
    canvas, div, prelude::*, px, rgb, rgba, Context, FontWeight, MouseButton, Pixels, SharedString,
};
use noctune_cache::CloudSyncBackend;
use noctune_core::{ConnectDeviceUi, ConnectRelayMode, DeviceKind, PlaybackTarget};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) const CONNECT_POPOVER_WIDTH: f32 = 340.0;

/// Base right-cluster button count in `LayoutMode::Classic`:
/// Lyrics (`pb_lyr`) + Queue (`pb_q`) + Fullscreen (`pb_fs`) + Devices (`pb_devices`) + Mute (`pb_mute`).
pub(super) const CLASSIC_BASE_BUTTON_COUNT: f32 = 5.0;

pub(super) fn classic_base_controls_width(vol_w: f32, gap_px: f32) -> f32 {
    CLASSIC_BASE_BUTTON_COUNT * 28.0 + CLASSIC_BASE_BUTTON_COUNT * gap_px + vol_w
}

/// Compute screen coordinates `(left_x, top_y)` for `ConnectPopover`, opening upward when
/// triggered from the bottom half of the window (e.g. Classic `player_bar`) and clamping safely
/// inside the visible viewport across all 3 layout modes.
#[cfg(test)]
pub(super) fn compute_connect_popover_bounds(
    click_x: f32,
    click_y: f32,
    pop_w: f32,
    pop_h: f32,
    viewport_w: f32,
    viewport_h: f32,
    top_inset: f32,
) -> (f32, f32) {
    let min_x = 10.0;
    let max_x = (viewport_w - pop_w - 14.0).max(min_x);
    let left_x = (click_x - pop_w + 32.0).clamp(min_x, max_x);

    let min_y = top_inset + 8.0;
    let max_y = (viewport_h - pop_h - 14.0).max(min_y);
    let raw_y = if click_y > viewport_h * 0.5 {
        click_y - pop_h - 14.0
    } else {
        click_y + 12.0
    };
    let top_y = raw_y.clamp(min_y, max_y);
    (left_x, top_y)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum PopoverVerticalAnchor {
    Top(f32),
    Bottom(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ConnectPopoverPlacement {
    pub left_x: f32,
    pub vertical: PopoverVerticalAnchor,
    pub max_h: f32,
}

/// Minimum bottom clearance (logical px) so bottom-anchored `ConnectPopover` never overlaps
/// the active player bar / floating dock even if clicked on the bottom half of the Devices button.
pub(super) fn connect_popover_bottom_clearance(
    fullscreen: bool,
    mode: noctune_cache::LayoutMode,
    ui_scale: f32,
) -> f32 {
    let s = |v: f32| v * ui_scale;
    if fullscreen && mode == noctune_cache::LayoutMode::LiquidGlass {
        // `fullscreen.rs` wraps `render_player_bar("fs", true)` (`80px * s`) inside `.pb_4()` (`16px * s`).
        s(96.0) + 10.0
    } else if fullscreen || mode == noctune_cache::LayoutMode::Classic {
        s(80.0) + 10.0
    } else if mode == noctune_cache::LayoutMode::LiquidGlass {
        s(74.0) + 16.0 + 10.0
    } else {
        14.0
    }
}

/// Anchors `ConnectPopover` directly to its trigger button using bottom-edge CSS anchoring
/// when opened from the lower half of the viewport (so short device lists sit flush above the
/// bottom bar/dock with a crisp gap instead of floating 200+ px up in empty space) and top-edge
/// anchoring otherwise.
pub(super) fn compute_connect_popover_placement(
    click_x: f32,
    click_y: f32,
    pop_w: f32,
    viewport_w: f32,
    viewport_h: f32,
    top_inset: f32,
    bottom_chrome_clearance: f32,
) -> ConnectPopoverPlacement {
    let min_x = 10.0;
    let max_x = (viewport_w - pop_w - 14.0).max(min_x);
    let left_x = (click_x - pop_w + 32.0).clamp(min_x, max_x);

    if click_y > viewport_h * 0.5 {
        let max_bottom = (viewport_h - top_inset - 140.0).max(14.0);
        let raw_bottom = (viewport_h - click_y + 28.0).max(bottom_chrome_clearance);
        let bottom_y = raw_bottom.clamp(14.0, max_bottom);
        let max_h = (viewport_h - bottom_y - top_inset - 12.0).max(160.0);
        ConnectPopoverPlacement {
            left_x,
            vertical: PopoverVerticalAnchor::Bottom(bottom_y),
            max_h,
        }
    } else {
        let min_y = top_inset + 8.0;
        let max_y = (viewport_h - 140.0).max(min_y);
        let top_y = (click_y + 18.0).clamp(min_y, max_y);
        let max_h = (viewport_h - top_y - 14.0).max(160.0);
        ConnectPopoverPlacement {
            left_x,
            vertical: PopoverVerticalAnchor::Top(top_y),
            max_h,
        }
    }
}

pub(super) fn format_spake2_countdown(expires_at_ms: Option<i64>, now_ms: i64) -> Option<String> {
    let exp = expires_at_ms?;
    let rem_ms = exp.saturating_sub(now_ms);
    if rem_ms <= 0 {
        return None;
    }
    let rem_secs = ((rem_ms + 999) / 1000).clamp(0, 180);
    Some(format!("{:02}:{:02}", rem_secs / 60, rem_secs % 60))
}

pub(super) fn format_spake2_code_pretty(code: &str) -> String {
    let clean: String = code
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.len() == 8 {
        format!("{}-{}", &clean[..4], &clean[4..])
    } else if clean.is_empty() {
        String::new()
    } else {
        clean
    }
}

pub(super) fn connect_device_status_label(
    is_active: bool,
    is_sleeping: bool,
    online: bool,
) -> &'static str {
    if is_active {
        "Играет сейчас"
    } else if !online {
        "Не в сети"
    } else if is_sleeping {
        "Спит"
    } else {
        "В сети"
    }
}

pub(super) fn connect_active_volume_state(
    is_remote: bool,
    active_vol: f32,
    active_muted: bool,
    local_vol: f32,
    local_muted: bool,
) -> (f32, bool, u32) {
    let (raw_vol, muted) = if is_remote {
        (active_vol.clamp(0.0, 1.0), active_muted)
    } else {
        (local_vol.clamp(0.0, 1.0), local_muted)
    };
    let effective = if muted { 0.0 } else { raw_vol };
    let pct = (effective * 100.0).round() as u32;
    (effective, muted, pct)
}

pub(super) fn should_show_connect_setup_cta(
    enabled: bool,
    trusted_count: usize,
    online_other_count: usize,
) -> bool {
    !enabled || (trusted_count <= 1 && online_other_count == 0)
}

pub(super) fn remote_banner_caption(device_name: &str) -> String {
    let name = device_name.trim();
    if name.is_empty() {
        "Играет на другом устройстве".to_string()
    } else {
        format!("Играет на {name}")
    }
}

pub(super) fn short_device_fingerprint(key_fingerprint: &str, device_id: &str) -> String {
    let fp = key_fingerprint.trim();
    if !fp.is_empty() {
        return fp.to_string();
    }
    let clean: String = device_id
        .trim()
        .chars()
        .take(16)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.len() == 16 {
        format!(
            "{}-{}-{}-{}",
            &clean[0..4],
            &clean[4..8],
            &clean[8..12],
            &clean[12..16]
        )
    } else if clean.is_empty() {
        "—".to_string()
    } else {
        clean
    }
}

pub(super) fn device_kind_short_label(kind: DeviceKind) -> &'static str {
    kind.label_ru()
}

pub(super) fn device_kind_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Speaker => Icon::Speaker,
        DeviceKind::Desktop
        | DeviceKind::Android
        | DeviceKind::Ios
        | DeviceKind::Web
        | DeviceKind::Unknown => Icon::Devices,
    }
}

pub(super) fn is_cloud_sync_available(
    sync_backend: CloudSyncBackend,
    cloud_configured: bool,
) -> bool {
    sync_backend != CloudSyncBackend::Disabled || cloud_configured
}

impl NoctuneApp {
    pub(super) fn toggle_connect_popover(
        &mut self,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.connect_popover.is_some() {
            self.connect_popover = None;
        } else {
            self.close_all_popovers();
            self.connect_popover = Some(ConnectPopover {
                x: f32::from(pos.x),
                y: f32::from(pos.y),
            });
        }
        cx.notify();
    }

    pub(super) fn open_connect_settings(&mut self, cx: &mut Context<Self>) {
        self.close_all_popovers();
        self.fullscreen = false;
        self.settings_tab = SettingsTab::ConnectSync;
        self.settings_overlay = None;
        self.settings_connect_y
            .store(f32::NAN.to_bits(), Ordering::Relaxed);
        self.navigate(Page::Settings, cx);
        self.scroll_settings_to_connect_frames = 12;
        cx.notify();
    }

    pub(super) fn sync_connect_inputs_from_snapshot(&mut self) {
        let c = &self.ui.connect;
        if self.active_field != ActiveField::ConnectDeviceName
            && !c.self_device_name.is_empty()
            && self.connect_device_name_input.is_empty()
        {
            self.connect_device_name_input = c.self_device_name.clone();
        }
        if self.active_field != ActiveField::ConnectRelayUrl
            && !c.private_relay_url.is_empty()
            && self.connect_relay_url_input.is_empty()
        {
            self.connect_relay_url_input = c.private_relay_url.clone();
        }
    }

    pub(super) fn submit_connect_device_name(&mut self, cx: &mut Context<Self>) {
        let name = self.connect_device_name_input.trim().to_string();
        self.active_field = ActiveField::None;
        if name.is_empty() {
            self.show_toast("Введи имя устройства");
            cx.notify();
            return;
        }
        self.connect_device_name_input = name.clone();
        let mut cfg = self.core.connect_config();
        cfg.device_name = name;
        self.core.connect_set_config(cfg);
        self.show_toast("Имя устройства сохранено");
        cx.notify();
    }

    pub(super) fn submit_connect_relay_url(&mut self, cx: &mut Context<Self>) {
        let url = self.connect_relay_url_input.trim().to_string();
        self.active_field = ActiveField::None;
        self.connect_relay_url_input = url.clone();
        let mut cfg = self.core.connect_config();
        cfg.set_private_relay_url(&url);
        self.core.connect_set_config(cfg);
        self.show_toast("Адрес сервера Connect сохранён");
        cx.notify();
    }

    pub(super) fn submit_connect_spake_code(&mut self, cx: &mut Context<Self>) {
        let code = self.connect_spake_code_input.trim().to_string();
        if code.is_empty() {
            self.show_toast("Введи 8-значный код сопряжения");
            cx.notify();
            return;
        }
        self.active_field = ActiveField::None;
        self.core.connect_join_spake2_code(code);
        self.show_toast("Подключаюсь по коду…");
        cx.notify();
    }

    pub(super) fn submit_connect_pair_uri(&mut self, cx: &mut Context<Self>) {
        let uri = self.connect_pair_uri_input.trim().to_string();
        if uri.is_empty() {
            self.show_toast("Вставь ссылку noctune-connect://v2/...");
            cx.notify();
            return;
        }
        self.active_field = ActiveField::None;
        self.core.connect_pair_qr_uri(uri);
        self.show_toast("Подключаю устройство по ссылке…");
        cx.notify();
    }

    pub(super) fn render_devices_button(
        &self,
        id: SharedString,
        sz: f32,
        ic_sz: f32,
        radius: f32,
        with_chip_bg: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = &self.ui.connect;
        let is_remote = c.target.is_remote();
        let is_open = self.connect_popover.is_some();
        let is_connected = c.enabled && c.connected;

        let ic_col = if is_remote || is_open {
            theme::accent_gold()
        } else if is_connected {
            theme::white()
        } else {
            theme::text_secondary()
        };

        let bg = if is_remote || is_open {
            theme::with_alpha(theme::accent_gold(), 0.16)
        } else if with_chip_bg {
            theme::bg_chip()
        } else {
            rgba(0x00000000).into()
        };
        let hover_bg = if is_remote || is_open {
            theme::with_alpha(theme::accent_gold(), 0.26)
        } else if with_chip_bg {
            theme::bg_chip_hover()
        } else {
            theme::bg_row_hover()
        };
        let dot_col = if is_remote {
            Some(theme::accent_gold())
        } else if is_connected {
            Some(theme::badge_green())
        } else {
            None
        };

        div()
            .id(id)
            .relative()
            .size(px(sz))
            .flex_shrink_0()
            .rounded(px(radius))
            .bg(bg)
            .when(with_chip_bg || is_remote || is_open, |d| {
                d.border_1().border_color(if is_remote || is_open {
                    theme::with_alpha(theme::accent_gold(), 0.38)
                } else {
                    theme::hairline()
                })
            })
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.72))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.toggle_connect_popover(ev.position, cx);
                }),
            )
            .child(icon(Icon::Devices, ic_sz, ic_col))
            .when_some(dot_col, |d, col| {
                d.child(
                    div()
                        .absolute()
                        .top(px(3.0))
                        .right(px(3.0))
                        .size(px(5.5))
                        .rounded_full()
                        .bg(col),
                )
            })
    }

    pub(super) fn render_remote_banner(
        &self,
        id_prefix: &'static str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let PlaybackTarget::Remote {
            ref device_name, ..
        } = self.ui.connect.target
        else {
            return None;
        };
        let accent = theme::accent_gold();
        let caption = remote_banner_caption(device_name);
        let eid = |suffix: &str| SharedString::from(format!("{id_prefix}_{suffix}"));

        Some(
            div()
                .w_full()
                .flex_shrink_0()
                .px(if compact { px(8.0) } else { px(16.0) })
                .py(if compact { px(5.0) } else { px(5.5) })
                .bg(theme::with_alpha(accent, 0.16))
                .when(!(compact && self.is_liquid_glass()), |d| {
                    d.border_t_1()
                        .border_b_1()
                        .border_color(theme::with_alpha(accent, 0.36))
                })
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .id(eid("remote_banner_info"))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle_connect_popover(ev.position, cx);
                            }),
                        )
                        .child(icon(Icon::Devices, 13.5, accent))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .child(caption),
                        ),
                )
                .child(
                    div()
                        .id(eid("remote_takeover"))
                        .flex_shrink_0()
                        .px_2p5()
                        .py_0p5()
                        .rounded_full()
                        .bg(accent)
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.78))
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_on_accent())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.core.connect_listen_here();
                            this.show_toast("Переключаю воспроизведение на это устройство…");
                            cx.notify();
                        }))
                        .child("Слушать здесь"),
                ),
        )
    }

    pub(super) fn render_connect_popover(
        &self,
        pop: &ConnectPopover,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = &self.ui.connect;
        let accent = theme::accent_gold();
        let is_remote = c.target.is_remote();
        let pop_w = self.s(CONNECT_POPOVER_WIDTH).min((self.viewport_w - 20.0).max(260.0));
        let bottom_chrome_clearance =
            connect_popover_bottom_clearance(self.fullscreen, self.layout_mode(), self.ui_scale);
        let placement = compute_connect_popover_placement(
            pop.x,
            pop.y,
            pop_w,
            self.viewport_w,
            self.viewport_h,
            self.top_inset(),
            bottom_chrome_clearance,
        );

        let (active_vol, active_muted, vol_pct) = connect_active_volume_state(
            is_remote,
            c.active_device_volume,
            c.active_device_muted,
            self.vol_visual,
            self.ui.muted,
        );
        let vol_ic = if active_muted || vol_pct == 0 {
            Icon::VolMute
        } else if vol_pct < 40 {
            Icon::VolLow
        } else {
            Icon::VolHigh
        };

        let active_name = match &c.target {
            PlaybackTarget::Remote { device_name, .. } => {
                if device_name.trim().is_empty() {
                    "Удалённое устройство".to_string()
                } else {
                    device_name.clone()
                }
            }
            PlaybackTarget::Local => {
                if c.self_device_name.trim().is_empty() {
                    "Это устройство".to_string()
                } else {
                    format!("{} · Это устройство", c.self_device_name)
                }
            }
        };

        let active_status = if let Some(ref tr) = self.ui.current_track {
            let state_word = if self.ui.is_playing {
                "Играет"
            } else {
                "На паузе"
            };
            format!("{state_word} · {}", tr.display_title())
        } else if self.ui.is_playing {
            "Играет".to_string()
        } else {
            "На паузе".to_string()
        };

        let other_devices: Vec<&ConnectDeviceUi> = c
            .devices
            .iter()
            .filter(|d| !d.is_self && !d.is_active)
            .collect();
        let show_setup_cta =
            should_show_connect_setup_cta(c.enabled, c.trusted_devices.len(), other_devices.len());

        let header_badge_col = if is_remote {
            accent
        } else if c.enabled && c.connected {
            theme::badge_green()
        } else {
            theme::text_muted()
        };

        let is_lg = self.is_liquid_glass();
        let mut card = div()
            .id("connect_pop_card")
            .when(!is_lg, |d| {
                let d = d
                    .absolute()
                    .left(px(placement.left_x))
                    .w(px(pop_w))
                    .max_h(px(placement.max_h))
                    .rounded(px(12.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff22))
                    .shadow(soft_card_shadow());
                match placement.vertical {
                    PopoverVerticalAnchor::Top(top_y) => d.top(px(top_y)),
                    PopoverVerticalAnchor::Bottom(bottom_y) => d.bottom(px(bottom_y)),
                }
            })
            .when(is_lg, |d| d.w_full())
            .p_3p5()
            .flex()
            .flex_col()
            .gap_3()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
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
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Devices, self.s(16.0), accent))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Устройства"),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(theme::with_alpha(header_badge_col, 0.16))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(header_badge_col)
                                    .truncate()
                                    .child(if is_remote {
                                        "Remote"
                                    } else if c.enabled && c.connected {
                                        "В сети"
                                    } else if c.enabled {
                                        "Подключение…"
                                    } else {
                                        "Выключено"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("connect_pop_settings")
                            .p_1p5()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .active(|s| s.opacity(0.75))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_connect_settings(cx);
                            }))
                            .child(icon(Icon::Settings, self.s(14.0), theme::text_secondary())),
                    ),
            )
            .child(
                // Active Player Card + live interactive volume slider
                div()
                    .p_3()
                    .rounded(px(10.))
                    .bg(theme::with_alpha(
                        if is_remote { accent } else { theme::badge_green() },
                        0.10,
                    ))
                    .border_1()
                    .border_color(theme::with_alpha(
                        if is_remote { accent } else { theme::badge_green() },
                        0.32,
                    ))
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child(active_name),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.0))
                                            .text_color(theme::text_secondary())
                                            .child(active_status),
                                    ),
                            )
                            .when(is_remote, |d| {
                                d.child(
                                    div()
                                        .id("connect_pop_takeover")
                                        .flex_shrink_0()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .bg(accent)
                                        .hover(|s| s.bg(theme::accent_gold_hover()))
                                        .active(|s| s.opacity(0.75))
                                        .cursor_pointer()
                                        .whitespace_nowrap()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.core.connect_listen_here();
                                            this.connect_popover = None;
                                            this.show_toast("Переношу воспроизведение сюда…");
                                            cx.notify();
                                        }))
                                        .child("Слушать здесь"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("connect_pop_mute")
                                    .size(px(24.))
                                    .flex_shrink_0()
                                    .rounded(px(6.))
                                    .hover(|s| s.bg(rgba(0xffffff1a)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next_muted = !active_muted;
                                        this.core.connect_set_active_muted(next_muted);
                                        if this.ui.connect.target.is_remote() {
                                            this.ui.connect.active_device_muted = next_muted;
                                        } else {
                                            this.ui.muted = next_muted;
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(vol_ic, 14.5, theme::white())),
                            )
                            .child(
                                div().flex_1().min_w_0().flex().items_center().child(bar_slider(
                                    "connect_pop_vol",
                                    active_vol,
                                    16.0,
                                    theme::white(),
                                    rgba(0xffffff26).into(),
                                    None,
                                    cx.listener(|this, &ratio: &f32, _, cx| {
                                        let v = ratio.clamp(0.0, 1.0);
                                        this.core.connect_set_active_volume(v);
                                        if this.ui.connect.target.is_remote() {
                                            this.ui.connect.active_device_volume = v;
                                            if v > 0.0 {
                                                this.ui.connect.active_device_muted = false;
                                            }
                                        } else {
                                            this.ui.volume = v;
                                            this.vol_visual = v;
                                            if v > 0.0 {
                                                this.ui.muted = false;
                                            }
                                        }
                                        cx.notify();
                                    }),
                                )),
                            )
                            .child(
                                div()
                                    .w(px(34.))
                                    .flex_shrink_0()
                                    .text_right()
                                    .text_size(px(11.0))
                                    .text_color(theme::text_muted())
                                    .child(format!("{vol_pct}%")),
                            ),
                    ),
            );

        if let Some(ref err) = c.last_error {
            card = card.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(theme::with_alpha(theme::danger_red(), 0.14))
                    .border_1()
                    .border_color(theme::with_alpha(theme::danger_red(), 0.36))
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(err.clone()),
            );
        }

        if is_remote || !other_devices.is_empty() {
            let mut list = div()
                .id("connect_pop_devices_scroll")
                .max_h(self.spx(210.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1p5();

            if is_remote {
                let local_name = if c.self_device_name.trim().is_empty() {
                    "Это устройство".to_string()
                } else {
                    c.self_device_name.clone()
                };
                let self_kind = c
                    .devices
                    .iter()
                    .find(|d| d.is_self)
                    .map(|d| d.device_kind)
                    .unwrap_or(DeviceKind::Desktop);
                let self_sub = format!(
                    "{} · Это устройство",
                    device_kind_short_label(self_kind)
                );
                list = list.child(
                    div()
                        .id("connect_pop_self_transfer")
                        .p_2()
                        .rounded(px(8.))
                        .bg(if is_lg {
                            rgba(0xffffff0e).into()
                        } else {
                            theme::bg_card()
                        })
                        .border_1()
                        .border_color(theme::hairline())
                        .hover(move |s| {
                            s.bg(if is_lg {
                                rgba(0xffffff1a).into()
                            } else {
                                theme::bg_card_hover()
                            })
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.core.connect_listen_here();
                            this.connect_popover = None;
                            this.show_toast("Переношу воспроизведение на это устройство…");
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .size(px(28.))
                                .rounded(px(7.))
                                .bg(if is_lg {
                                    rgba(0xffffff14).into()
                                } else {
                                    theme::bg_chip()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    device_kind_icon(self_kind),
                                    self.s(15.0),
                                    theme::white(),
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(local_name),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(theme::text_muted())
                                        .child(self_sub),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(if is_lg {
                                    rgba(0xffffff14).into()
                                } else {
                                    theme::bg_chip()
                                })
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .child("Перенести сюда"),
                        ),
                );
            }

            for (idx, dev) in other_devices.into_iter().enumerate() {
                let dev_id = dev.device_id.clone();
                let dev_name = dev.device_name.clone();
                let dev_kind = dev.device_kind;
                let status_str =
                    connect_device_status_label(dev.is_active, dev.is_sleeping, dev.online);
                let sub = format!("{} · {}", device_kind_short_label(dev_kind), status_str);
                let btn_label = format!("Играть на {}", dev.device_name);
                let reachable = dev.online;
                let dev_ic_col = if dev.is_sleeping {
                    accent
                } else if reachable {
                    theme::white()
                } else {
                    theme::text_muted()
                };

                list = list.child(
                    div()
                        .id(SharedString::from(format!("connect_pop_dev_{idx}")))
                        .p_2()
                        .rounded(px(8.))
                        .bg(if is_lg {
                            rgba(0xffffff0e).into()
                        } else {
                            theme::bg_card()
                        })
                        .border_1()
                        .border_color(theme::hairline())
                        .when(reachable, |d| {
                            d.hover(move |s| {
                                s.bg(if is_lg {
                                    rgba(0xffffff1a).into()
                                } else {
                                    theme::bg_card_hover()
                                })
                            })
                            .cursor_pointer()
                        })
                        .when(!reachable, |d| d.opacity(0.55))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(reachable, |d| {
                            let target_id = dev_id.clone();
                            let target_name = dev_name.clone();
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.core.connect_transfer_to(target_id.clone());
                                this.connect_popover = None;
                                this.show_toast(format!(
                                    "Переношу воспроизведение на «{target_name}»…"
                                ));
                                cx.notify();
                            }))
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .size(px(28.))
                                .rounded(px(7.))
                                .bg(theme::bg_chip())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    device_kind_icon(dev_kind),
                                    self.s(15.0),
                                    dev_ic_col,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(dev_name),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .text_color(if dev.is_sleeping {
                                            accent
                                        } else if dev.online {
                                            theme::badge_green()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(sub),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(136.))
                                .truncate()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if reachable {
                                    theme::white()
                                } else {
                                    theme::text_muted()
                                })
                                .child(if reachable { btn_label } else { "Офлайн".into() }),
                        ),
                );
            }

            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_muted())
                            .child("Доступные устройства"),
                    )
                    .child(list),
            );
        }

        if show_setup_cta {
            let msg = if !c.enabled {
                "Включи Noctune Connect, чтобы мгновенно переносить музыку и управлять воспроизведением между ПК и телефоном."
            } else {
                "Пока нет других подключённых устройств. Отсканируй QR с телефона или введи 8-значный код в настройках."
            };
            card = card.child(
                div()
                    .p_3()
                    .rounded(px(9.))
                    .bg(if is_lg {
                        rgba(0x0000002c).into()
                    } else {
                        theme::bg_recessed()
                    })
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(msg),
                    )
                    .child(
                        div()
                            .id("connect_pop_open_settings")
                            .w_full()
                            .py_1p5()
                            .px_3()
                            .rounded_full()
                            .bg(accent)
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .active(|s| s.opacity(0.78))
                            .cursor_pointer()
                            .text_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_connect_settings(cx);
                            }))
                            .child("Настройки → Устройства (Noctune Connect)"),
                    ),
            );
        } else if !is_remote && !c.devices.iter().any(|d| !d.is_self && !d.is_active) {
            card = card.child(
                div()
                    .p_2p5()
                    .rounded(px(8.))
                    .bg(if is_lg {
                        rgba(0x0000002c).into()
                    } else {
                        theme::bg_recessed()
                    })
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Другие доверенные устройства сейчас не в сети"),
                    )
                    .child(self.action_chip(
                        "connect_pop_manage_offline",
                        "Настройки",
                        cx.listener(|this, _, _, cx| {
                            this.open_connect_settings(cx);
                        }),
                    )),
            );
        }

        div()
            .id("connect_pop_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.connect_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.connect_popover = None;
                    cx.notify();
                }),
            )
            .child(match placement.vertical {
                PopoverVerticalAnchor::Top(top_y) => self.wrap_glass_overlay_at(
                    "lg_connect_pop_glass",
                    18.0,
                    placement.left_x,
                    top_y,
                    pop_w,
                    Some(placement.max_h),
                    card,
                ),
                PopoverVerticalAnchor::Bottom(bottom_y) => self.wrap_glass_overlay_bottom(
                    "lg_connect_pop_glass",
                    18.0,
                    (placement.left_x, bottom_y, pop_w, Some(placement.max_h)),
                    card,
                ),
            })
    }

    pub(super) fn render_connect_settings_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &self.ui.connect;
        let accent = theme::accent_gold();
        let connect_y = self.settings_connect_y.clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let spake_countdown = format_spake2_countdown(c.spake2_expires_at_ms, now_ms);
        let spake_pretty = c
            .spake2_code
            .as_deref()
            .map(format_spake2_code_pretty)
            .filter(|s| !s.is_empty());

        let pairing_qr_uri = c.pairing_qr_uri.as_deref();
        let connect_qr = if self.connect_show_qr {
            pairing_qr_uri.and_then(noctune_api::auth::encode_qr_matrix)
        } else {
            None
        };

        let relay_modes: [(&'static str, ConnectRelayMode); 3] = [
            ("connect_mode_official", ConnectRelayMode::Official),
            (
                "connect_mode_community",
                ConnectRelayMode::OfficialAndCommunity,
            ),
            ("connect_mode_private", ConnectRelayMode::Private),
        ];

        let cloud_sync_avail =
            is_cloud_sync_available(self.sync_backend, self.ui.cloud_sync.configured);

        let status_color = if c.last_error.is_some() {
            theme::danger_red()
        } else if c.enabled && c.connected {
            theme::badge_green()
        } else {
            theme::text_secondary()
        };

        let is_lg = self.is_liquid_glass();
        let card = div()
            .id("settings_connect_section")
            .relative()
            .p_5()
            .rounded(px(14.))
            .bg(if is_lg {
                theme::with_alpha(theme::bg_card(), 0.72)
            } else {
                theme::bg_card()
            })
            .border_1()
            .border_color(if is_lg {
                rgba(0xffffff1a).into()
            } else {
                theme::hairline()
            })
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                canvas(
                    move |bounds, _, _| {
                        connect_y.store(f32::from(bounds.origin.y).to_bits(), Ordering::Relaxed);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size(px(1.0)),
            )
            .child(
                div()
                    .id("set_connect_toggle")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.connect.enabled;
                        this.ui.connect.enabled = next;
                        let mut cfg = this.core.connect_config();
                        cfg.enabled = next;
                        this.core.connect_set_config(cfg);
                        cx.notify();
                    }))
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
                                    .child("Устройства (Noctune Connect)"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(status_color)
                                    .child(if let Some(ref err) = c.last_error {
                                        format!("{} · {err}", c.status_text)
                                    } else if let Some(ref room) = c.room_id {
                                        format!(
                                            "{} · Комната {}",
                                            c.status_text,
                                            room.chars().take(12).collect::<String>()
                                        )
                                    } else {
                                        c.status_text.clone()
                                    }),
                            ),
                    )
                    .child(macos_toggle("set_connect_tog", c.enabled)),
            )
            .child(
                // Device name input + Save
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("Имя этого устройства"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(200.)).child(self.render_input_box(
                                    "connect_dev_name_in",
                                    ActiveField::ConnectDeviceName,
                                    &self.connect_device_name_input,
                                    "Например: Рабочий ПК",
                                    cx,
                                )),
                            )
                            .child(self.action_chip(
                                "connect_save_name",
                                "Сохранить имя",
                                cx.listener(|this, _, _, cx| {
                                    this.submit_connect_device_name(cx);
                                }),
                            )),
                    ),
            )
            .child(
                // Relay mode selector
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("Сервер (Relay)"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .children(relay_modes.into_iter().map(|(id, mode)| {
                                let active = c.relay_mode == mode;
                                div()
                                    .id(id)
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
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
                                    .hover(move |s| {
                                        if active {
                                            s.bg(theme::white())
                                        } else {
                                            s.bg(theme::bg_chip_hover())
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui.connect.relay_mode = mode;
                                        let mut cfg = this.core.connect_config();
                                        cfg.relay_mode = mode;
                                        this.core.connect_set_config(cfg);
                                        cx.notify();
                                    }))
                                    .child(mode.label())
                            })),
                    ),
            )
            .child(
                // Relay URL input
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(if c.relay_mode == ConnectRelayMode::Private {
                                "Адрес своего сервера (wss:// или https://)"
                            } else {
                                "Резервный адрес своего сервера (для режима «Свой сервер»)"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(220.)).child(self.render_input_box(
                                    "connect_relay_url_in",
                                    ActiveField::ConnectRelayUrl,
                                    &self.connect_relay_url_input,
                                    "https://relay.example.com",
                                    cx,
                                )),
                            )
                            .child(self.action_chip(
                                "connect_save_relay_url",
                                "Сохранить URL",
                                cx.listener(|this, _, _, cx| {
                                    this.submit_connect_relay_url(cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(if c.relay_mode == ConnectRelayMode::Private {
                                if c.private_relay_url.trim().is_empty() {
                                    "Укажи URL своего noctune-relay для подключения.".to_string()
                                } else {
                                    format!("Активный сервер: {}", c.private_relay_url.trim())
                                }
                            } else {
                                format!("Координатор по умолчанию: {}", c.coordinator_url)
                            }),
                    ),
            )
            .child(
                // Pairing controls
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .child("Сопряжение устройств"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("connect_open_pair_overlay_btn")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(accent)
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .active(|s| s.opacity(0.78))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_on_accent())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_connect_pair_overlay(cx);
                                    }))
                                    .child(icon(Icon::Devices, 13.0, theme::text_on_accent()))
                                    .child("Подключить устройство"),
                            )
                            .child(self.action_chip(
                                "connect_toggle_qr",
                                if self.connect_show_qr {
                                    "Скрыть QR"
                                } else {
                                    "Показать QR для телефона"
                                },
                                cx.listener(|this, _, _, cx| {
                                    this.connect_show_qr = !this.connect_show_qr;
                                    if this.connect_show_qr {
                                        this.core.connect_refresh_qr();
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_chip(
                                "connect_create_spake_btn",
                                "Создать 8-значный код",
                                cx.listener(|this, _, _, cx| {
                                    this.core.connect_create_spake2_code();
                                    this.show_toast("Создаю одноразовый 8-значный код…");
                                    cx.notify();
                                }),
                            ))
                            .when(cloud_sync_avail, |d| {
                                d.child(self.action_chip(
                                    "connect_sync_derive_btn",
                                    "Синхронизировать с Cloud Sync",
                                    cx.listener(|this, _, _, cx| {
                                        this.core.connect_derive_from_sync();
                                        this.show_toast(
                                            "Связываю Noctune Connect с ключом Cloud Sync…",
                                        );
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                    .when_some(spake_pretty, |d, code_str| {
                        let copy_code = code_str.clone();
                        let ttl_lbl = spake_countdown
                            .map(|t| format!("Действует ещё {t}"))
                            .unwrap_or_else(|| "Код истёк — создай новый".into());
                        d.child(
                            div()
                                .p_3()
                                .rounded(px(9.))
                                .bg(theme::bg_recessed())
                                .border_1()
                                .border_color(theme::with_alpha(accent, 0.36))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(FontWeight::EXTRA_BOLD)
                                                .text_color(accent)
                                                .child(code_str),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(format!(
                                                    "{ttl_lbl} · Введи на другом устройстве (1 попытка)"
                                                )),
                                        ),
                                )
                                .child(self.action_chip(
                                    "connect_copy_spake_code",
                                    "Копировать код",
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_code.clone(),
                                        ));
                                        this.show_toast("8-значный код скопирован");
                                        cx.notify();
                                    }),
                                )),
                        )
                    })
                    .when(self.connect_show_qr, |d| {
                        let qr_uri_opt = c.pairing_qr_uri.clone();
                        if let Some((side, modules)) = connect_qr {
                            let uri_copy = qr_uri_opt.unwrap_or_default();
                            d.child(
                                div()
                                    .p_3()
                                    .rounded(px(10.))
                                    .bg(theme::bg_recessed())
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_4()
                                    .child(
                                        div()
                                            .w(px(184.))
                                            .h(px(184.))
                                            .p(px(10.))
                                            .rounded(px(10.))
                                            .bg(rgb(0xffffff))
                                            .flex_shrink_0()
                                            .child(super::auth::render_qr_canvas(
                                                side,
                                                Arc::new(modules),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(180.))
                                            .flex()
                                            .flex_col()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .child("QR-код для подключения телефона"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child("Открой на телефоне Noctune → Настройки → Устройства → «Сканировать QR»."),
                                            )
                                            .child(self.action_chip(
                                                "connect_copy_qr_uri",
                                                "Копировать ссылку",
                                                cx.listener(move |this, _, _, cx| {
                                                    if !uri_copy.is_empty() {
                                                        cx.write_to_clipboard(
                                                            gpui::ClipboardItem::new_string(
                                                                uri_copy.clone(),
                                                            ),
                                                        );
                                                        this.show_toast("Ссылка сопряжения скопирована");
                                                        cx.notify();
                                                    }
                                                }),
                                            )),
                                    ),
                            )
                        } else {
                            d.child(
                                div()
                                    .p_3()
                                    .rounded(px(9.))
                                    .bg(theme::bg_recessed())
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(if c.enabled {
                                        "Генерирую QR-код для сопряжения…"
                                    } else {
                                        "Включи Noctune Connect выше, чтобы сгенерировать QR-код комнаты."
                                    }),
                            )
                        }
                    })
                    .child(
                        // Join by 8-char code
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(180.)).child(self.render_input_box(
                                    "connect_spake_join_in",
                                    ActiveField::ConnectSpakeCode,
                                    &self.connect_spake_code_input,
                                    "8-значный код (XXXX-XXXX)",
                                    cx,
                                )),
                            )
                            .child(self.action_chip(
                                "connect_spake_join_btn",
                                "Подключиться",
                                cx.listener(|this, _, _, cx| {
                                    this.submit_connect_spake_code(cx);
                                }),
                            )),
                    )
                    .child(
                        // Join by URI
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(220.)).child(self.render_input_box(
                                    "connect_pair_uri_in",
                                    ActiveField::ConnectPairUri,
                                    &self.connect_pair_uri_input,
                                    "noctune-connect://v2/pair?...",
                                    cx,
                                )),
                            )
                            .child(self.action_chip(
                                "connect_pair_uri_btn",
                                "Подключить по ссылке",
                                cx.listener(|this, _, _, cx| {
                                    this.submit_connect_pair_uri(cx);
                                }),
                            )),
                    ),
            );

        // Trusted devices list
        let mut trusted_list = div().flex().flex_col().gap_1p5();
        if c.trusted_devices.is_empty() {
            trusted_list = trusted_list.child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(theme::bg_recessed())
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Доверенных устройств пока нет — включи Connect или привяжи устройство выше."),
            );
        } else {
            for (idx, td) in c.trusted_devices.iter().enumerate() {
                let dev_id = td.device_id.clone();
                let dev_name = td.device_name.clone();
                let dev_kind = td.device_kind;
                let fp = short_device_fingerprint(&td.key_fingerprint, &td.device_id);
                let kind_lbl = device_kind_short_label(dev_kind);
                let is_online = c
                    .devices
                    .iter()
                    .any(|d| d.device_id == td.device_id && d.online);
                let td_ic_col = if td.is_self || is_online {
                    theme::white()
                } else {
                    theme::text_secondary()
                };

                trusted_list = trusted_list.child(
                    div()
                        .id(SharedString::from(format!("connect_trusted_{idx}")))
                        .p_2p5()
                        .rounded(px(8.))
                        .bg(theme::bg_recessed())
                        .border_1()
                        .border_color(theme::hairline())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.))
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(28.))
                                        .rounded(px(7.))
                                        .bg(theme::bg_chip())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(
                                            device_kind_icon(dev_kind),
                                            self.s(15.0),
                                            td_ic_col,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_xs()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(theme::white())
                                                        .child(dev_name.clone()),
                                                )
                                                .when(td.is_self, |d| {
                                                    d.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px_1p5()
                                                            .py(px(1.))
                                                            .rounded_full()
                                                            .bg(theme::with_alpha(
                                                                theme::badge_green(),
                                                                0.16,
                                                            ))
                                                            .text_size(px(10.0))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme::badge_green())
                                                            .child("Это устройство"),
                                                    )
                                                })
                                                .when(!td.is_self && is_online, |d| {
                                                    d.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .size(px(6.))
                                                            .rounded_full()
                                                            .bg(theme::badge_green()),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .text_color(theme::text_muted())
                                                .child(format!("{kind_lbl} · Ключ {fp}")),
                                        ),
                                ),
                        )
                        .when(!td.is_self, |d| {
                            let revoke_id = dev_id.clone();
                            let revoke_name = dev_name.clone();
                            d.child(
                                div()
                                    .id(SharedString::from(format!("connect_revoke_{idx}")))
                                    .flex_shrink_0()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(rgba(0xff4d4f18))
                                    .hover(|s| s.bg(rgba(0xff4d4f2c)))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::danger_red())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.core.connect_revoke_device(revoke_id.clone());
                                        this.show_toast(format!(
                                            "Отзываю доступ устройства «{revoke_name}»…"
                                        ));
                                        cx.notify();
                                    }))
                                    .child("Отозвать доступ"),
                            )
                        }),
                );
            }
        }

        card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme::hairline())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::white())
                        .child("Доверенные устройства"),
                )
                .child(trusted_list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classic_devices_button_fits(side_budget: f32, vol_w: f32, gap_px: f32) -> bool {
        classic_base_controls_width(vol_w, gap_px) <= side_budget
    }

    #[test]
    fn classic_devices_button_fits_at_all_desktop_widths_and_stays_prioritized() {
        // Even at compact side budget (e.g. narrow 800px window), Devices button stays in base budget.
        let vol_w = 54.0;
        let gap_px = 3.0;
        let base_w = classic_base_controls_width(vol_w, gap_px);
        assert_eq!(base_w, 5.0 * 28.0 + 5.0 * 3.0 + 54.0);
        assert!(classic_devices_button_fits(220.0, vol_w, gap_px));
        assert!(classic_devices_button_fits(209.0, vol_w, gap_px));
        assert!(!classic_devices_button_fits(180.0, vol_w, gap_px));
    }

    #[test]
    fn connect_popover_bounds_open_upward_from_bottom_and_clamp_in_right_panel() {
        // Classic layout: click near bottom-right player bar (1200, 860) in 1280x900 viewport
        let (lx, ty) = compute_connect_popover_bounds(
            1200.0, 860.0, 340.0, 420.0, 1280.0, 900.0, 0.0,
        );
        assert!(lx + 340.0 <= 1280.0 - 14.0 + 0.01);
        assert!(ty < 860.0);
        assert!(ty >= 8.0);

        // RightPlayer / MobileHub layout: click in right panel upper half (1150, 140)
        let (lx2, ty2) = compute_connect_popover_bounds(
            1150.0, 140.0, 340.0, 420.0, 1280.0, 900.0, 32.0,
        );
        assert!(lx2 + 340.0 <= 1280.0 - 14.0 + 0.01);
        assert!(ty2 >= 40.0);
        assert!(ty2 + 420.0 <= 900.0 - 14.0 + 0.01);

        // Very narrow viewport clamping
        let (lx3, ty3) = compute_connect_popover_bounds(
            20.0, 500.0, 340.0, 420.0, 360.0, 480.0, 0.0,
        );
        assert_eq!(lx3, 10.0);
        assert_eq!(ty3, 46.0);
    }

    #[test]
    fn connect_popover_placement_anchors_bottom_near_bottom_bar_and_top_near_top() {
        // Clicking the Devices button inside an 80px Classic bar (y=850..890 in 900px viewport)
        // must anchor the popover's bottom edge cleanly above the bar (90px) even if the user
        // clicks the bottom half of the button, instead of overlapping the bar or floating mid-screen.
        let p_bot =
            compute_connect_popover_placement(1100.0, 850.0, 340.0, 1280.0, 900.0, 0.0, 90.0);
        assert_eq!(p_bot.vertical, PopoverVerticalAnchor::Bottom(90.0));
        assert!(p_bot.max_h > 600.0);
        assert!(p_bot.left_x >= 10.0 && p_bot.left_x + 340.0 <= 1280.0);

        // Clicking inside a Liquid Glass floating dock (clearance 100px) clears the dock cleanly.
        let lg_clear = connect_popover_bottom_clearance(
            false,
            noctune_cache::LayoutMode::LiquidGlass,
            1.0,
        );
        assert_eq!(lg_clear, 100.0);
        let p_lg =
            compute_connect_popover_placement(1100.0, 847.0, 340.0, 1280.0, 900.0, 0.0, lg_clear);
        assert_eq!(p_lg.vertical, PopoverVerticalAnchor::Bottom(100.0));

        // Fullscreen + Liquid Glass wraps `80px * s` bar inside `.pb_4()` (`16px * s`), so
        // clearance must be `96px * s + 10px` at both 1.0x and 1.5x (zero overlap with capsule).
        let fs_lg_1x = connect_popover_bottom_clearance(
            true,
            noctune_cache::LayoutMode::LiquidGlass,
            1.0,
        );
        assert_eq!(fs_lg_1x, 106.0);
        let p_fs_lg_1x =
            compute_connect_popover_placement(1100.0, 844.0, 340.0, 1280.0, 900.0, 0.0, fs_lg_1x);
        assert_eq!(p_fs_lg_1x.vertical, PopoverVerticalAnchor::Bottom(106.0));

        let fs_lg_15x = connect_popover_bottom_clearance(
            true,
            noctune_cache::LayoutMode::LiquidGlass,
            1.5,
        );
        assert_eq!(fs_lg_15x, 154.0);
        let p_fs_lg_15x =
            compute_connect_popover_placement(1100.0, 820.0, 340.0, 1280.0, 900.0, 0.0, fs_lg_15x);
        assert_eq!(p_fs_lg_15x.vertical, PopoverVerticalAnchor::Bottom(154.0));

        // Clicking higher in the lower half (e.g. mini-player) tracks the trigger directly.
        let p_mid =
            compute_connect_popover_placement(1100.0, 620.0, 340.0, 1280.0, 900.0, 0.0, 14.0);
        assert_eq!(p_mid.vertical, PopoverVerticalAnchor::Bottom(308.0));

        // Clicking a button in the top half opens downward from top anchor.
        let p_top =
            compute_connect_popover_placement(1100.0, 120.0, 340.0, 1280.0, 900.0, 28.0, 90.0);
        assert_eq!(p_top.vertical, PopoverVerticalAnchor::Top(138.0));
        assert!(p_top.max_h > 600.0);
    }

    #[test]
    fn spake2_countdown_and_pretty_code_formatting() {
        assert_eq!(
            format_spake2_countdown(Some(180_000), 0),
            Some("03:00".to_string())
        );
        assert_eq!(
            format_spake2_countdown(Some(65_100), 1_000),
            Some("01:05".to_string())
        );
        assert_eq!(format_spake2_countdown(Some(1_000), 2_000), None);
        assert_eq!(format_spake2_countdown(None, 0), None);

        assert_eq!(format_spake2_code_pretty("ab23cd45"), "AB23-CD45");
        assert_eq!(format_spake2_code_pretty(" ab23-cd45 "), "AB23-CD45");
        assert_eq!(format_spake2_code_pretty(""), "");
    }

    #[test]
    fn remote_and_local_active_volume_routing_and_status_labels() {
        // Remote mode reads active_device_volume / active_device_muted instead of local volume
        assert_eq!(
            connect_active_volume_state(true, 0.42, false, 0.90, true),
            (0.42, false, 42)
        );
        assert_eq!(
            connect_active_volume_state(true, 0.75, true, 0.90, false),
            (0.0, true, 0)
        );
        // Local mode reads local_vol / local_muted
        assert_eq!(
            connect_active_volume_state(false, 0.25, true, 0.68, false),
            (0.68, false, 68)
        );

        assert_eq!(connect_device_status_label(true, false, true), "Играет сейчас");
        assert_eq!(connect_device_status_label(false, true, true), "Спит");
        assert_eq!(connect_device_status_label(false, false, true), "В сети");
        assert_eq!(connect_device_status_label(false, false, false), "Не в сети");
    }

    #[test]
    fn setup_cta_remote_banner_and_trusted_device_helpers() {
        assert!(should_show_connect_setup_cta(false, 2, 1));
        assert!(should_show_connect_setup_cta(true, 1, 0));
        assert!(!should_show_connect_setup_cta(true, 2, 0));
        assert!(!should_show_connect_setup_cta(true, 1, 1));

        assert_eq!(remote_banner_caption("Pixel 9"), "Играет на Pixel 9");
        assert_eq!(remote_banner_caption("   "), "Играет на другом устройстве");

        assert_eq!(
            short_device_fingerprint("ABCD-1234-EF56-7890", "0123456789abcdef"),
            "ABCD-1234-EF56-7890"
        );
        assert_eq!(
            short_device_fingerprint("", "0123456789abcdef0000"),
            "0123-4567-89AB-CDEF"
        );
        assert_eq!(device_kind_short_label(DeviceKind::Desktop), "ПК");
        assert_eq!(device_kind_short_label(DeviceKind::Android), "Android");
        assert_eq!(device_kind_short_label(DeviceKind::Speaker), "Колонка");
        assert!(matches!(device_kind_icon(DeviceKind::Speaker), Icon::Speaker));
        assert!(matches!(device_kind_icon(DeviceKind::Desktop), Icon::Devices));
        assert!(matches!(device_kind_icon(DeviceKind::Android), Icon::Devices));
        assert!(matches!(device_kind_icon(DeviceKind::Ios), Icon::Devices));
        assert!(matches!(device_kind_icon(DeviceKind::Web), Icon::Devices));
        assert!(matches!(device_kind_icon(DeviceKind::Unknown), Icon::Devices));
        assert!(is_cloud_sync_available(CloudSyncBackend::Nostr, false));
        assert!(is_cloud_sync_available(CloudSyncBackend::Disabled, true));
        assert!(!is_cloud_sync_available(CloudSyncBackend::Disabled, false));
    }
}
