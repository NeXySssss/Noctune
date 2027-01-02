use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::{bar_slider, cover_glow_shadow, eq_bars};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, relative, rgb, rgba, Context,
    FontWeight, Hsla, MouseButton, SharedString, Window, WindowBackgroundAppearance,
};
use noctune_cache::{LayoutMode, RepeatMode};

struct HubSqBtn {
    id: &'static str,
    ic: Icon,
    ic_col: Hsla,
    sz: f32,
    ic_sz: f32,
    radius: f32,
    bg: Hsla,
    hover_bg: Hsla,
    border: Option<Hsla>,
}

impl NoctuneApp {
    fn sq_btn(&self, s: HubSqBtn) -> gpui::Stateful<gpui::Div> {
        let mut d = div()
            .id(s.id)
            .size(self.spx(s.sz))
            .flex_shrink_0()
            .rounded(self.spx(s.radius))
            .bg(s.bg)
            .hover(move |st| st.bg(s.hover_bg))
            .active(|st| st.opacity(0.72))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center();
        if let Some(bc) = s.border {
            d = d.border_1().border_color(bc);
        }
        d.child(icon(s.ic, self.s(s.ic_sz), s.ic_col))
    }

    pub(super) fn seek_progress(&self) -> f32 {
        let dur = self.ui.duration_secs;
        if dur.is_finite() && dur > 0.0 && self.live_pos_secs.is_finite() {
            (self.live_pos_secs / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    pub(super) fn request_seek_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        if !ratio.is_finite()
            || self.ui.current_track.is_none()
            || !self.ui.duration_secs.is_finite()
            || self.ui.duration_secs <= 0.0
        {
            return;
        }
        if self.ui.jam.role == noctune_core::jam::JamRole::Guest {
            self.show_toast("Воспроизведением управляет хост Jam · перемотка недоступна");
            cx.notify();
            return;
        }
        let target = (ratio.clamp(0.0, 1.0) as f64) * self.ui.duration_secs;
        self.ui.position_secs = target;
        self.live_pos_secs = target;
        self.lyrics_user_cooldown = 0.0;
        let c = self.core.clone();
        self.rt.spawn(async move { c.seek_secs(target).await });
        cx.notify();
    }

    pub(super) fn adjust_volume_on_scroll(
        &mut self,
        ev: &gpui::ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        let dy = match ev.delta {
            gpui::ScrollDelta::Lines(d) => d.y,
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 36.0,
        };
        if !dy.is_finite() || dy.abs() <= 0.01 {
            return;
        }
        cx.stop_propagation();
        let cur_v = if self.ui.connect.target.is_remote() {
            self.ui.connect.active_device_volume
        } else {
            self.ui.volume
        };
        let cur_v = if cur_v.is_finite() {
            cur_v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let step = if cur_v <= 0.12 { 0.01 } else { 0.03 };
        let next = (cur_v + dy.signum() * step).clamp(0.0, 1.0);
        self.core.set_volume(next);
        if self.ui.connect.target.is_remote() {
            self.ui.connect.active_device_volume = next;
            if next > 0.0 {
                self.ui.connect.active_device_muted = false;
            }
        } else {
            self.ui.volume = next;
            if next > 0.0 {
                self.ui.muted = false;
            }
            self.vol_visual = next;
        }
        cx.notify();
    }

    pub(super) fn layout_mode(&self) -> LayoutMode {
        self.ui.settings.layout_mode
    }

    pub(super) fn sync_window_background_appearance(
        &mut self,
        mode: LayoutMode,
        window: &Window,
    ) {
        let solid_forced = self.ui.settings.desktop_glass_material
            == noctune_cache::GlassMaterialMode::Solid
            || window.increased_contrast()
            || !window.supports_gpu_liquid_glass();
        let effective_mat = if solid_forced {
            noctune_cache::GlassMaterialMode::Solid
        } else {
            self.ui.settings.desktop_glass_material
        };
        let appearance = match mode {
            LayoutMode::LiquidGlass if !solid_forced => WindowBackgroundAppearance::Blurred,
            LayoutMode::LiquidGlass
            | LayoutMode::Classic
            | LayoutMode::RightPlayer
            | LayoutMode::MobileHub => WindowBackgroundAppearance::Opaque,
        };
        window.set_background_appearance(appearance);
        self.last_window_layout_mode = Some(mode);
        self.last_window_glass_material = Some(effective_mat);
    }

    pub(super) fn apply_layout_mode(
        &mut self,
        mode: LayoutMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.settings.layout_mode == mode {
            self.sync_window_background_appearance(mode, window);
            return;
        }
        self.ui.settings.layout_mode = mode;
        self.core.mutate_settings(|s| s.layout_mode = mode);
        self.sync_window_background_appearance(mode, window);

        if matches!(mode, LayoutMode::RightPlayer | LayoutMode::MobileHub) {
            self.right_open = true;
            if self.right_panel_width < 340.0 {
                self.right_panel_width = 356.0;
                self.core
                    .set_ui_layout(self.ui_scale, self.sidebar_width, self.right_panel_width);
            }
        } else if mode == LayoutMode::LiquidGlass {
            self.sidebar_width = self.sidebar_width.clamp(190.0, 400.0);
        }
        if mode == LayoutMode::MobileHub && self.right_tab == RightTab::NowPlaying {
            self.right_tab = RightTab::Menu;
        } else if mode != LayoutMode::MobileHub
            && matches!(self.right_tab, RightTab::Menu | RightTab::Library)
        {
            self.right_tab = RightTab::NowPlaying;
        }
        self.right_scroll.reset();
        let label = match mode {
            LayoutMode::Classic => "Макет: Классика",
            LayoutMode::RightPlayer => "Макет: Правый плеер",
            LayoutMode::MobileHub => "Макет: Мобильный хаб",
            LayoutMode::LiquidGlass => "Макет: Жидкое стекло",
        };
        self.show_toast(label);
        cx.notify();
    }

    /// Top-section vertical mobile Hi-Fi player rendered inside the Right Panel
    /// for `LayoutMode::RightPlayer` and `LayoutMode::MobileHub`.
    pub(super) fn render_mobile_player_section(
        &self,
        hub_mode: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (_, _, rp_w) = self.effective_pane_widths();
        let cover_sz = super::right_panel::compute_right_panel_cover_unscaled(rp_w, self.ui_scale);
        let cover_rendered_px = cover_sz * self.ui_scale;
        let cur = self.ui.current_track.as_ref();
        let has_track = cur.is_some();
        let prog = self.seek_progress();
        let ab_enabled = self.ui.settings.modules.ab_loop;
        let (ab_label, ab_active, ab_pending) = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(_), Some(_)) => ("A↔B", true, false),
            (Some(_), None) => ("A…", false, true),
            _ => ("A–B", false, false),
        };
        let repeat_ic = match self.ui.repeat {
            RepeatMode::Track => Icon::RepeatOne,
            _ => Icon::Repeat,
        };
        let accent = theme::accent_gold();
        let accent2 = theme::accent_secondary();

        let is_remote = self.ui.connect.target.is_remote();
        let (vol_visual_eff, vol_muted_eff, vol_pct) =
            super::connect_ui::connect_active_volume_state(
                is_remote,
                self.ui.connect.active_device_volume,
                self.ui.connect.active_device_muted,
                self.vol_visual,
                self.ui.muted,
            );
        let vol_ic = if vol_muted_eff || vol_pct == 0 {
            Icon::VolMute
        } else if vol_pct < 40 {
            Icon::VolLow
        } else {
            Icon::VolHigh
        };

        let sleep_label: Option<String> = if self.ui.settings.modules.sleep_timer {
            if let Some(end_ts) = self.ui.sleep_timer_end_ts {
                let rem = (end_ts - chrono::Utc::now().timestamp()).max(0) as f64;
                Some(format_mmss(rem))
            } else if self.ui.sleep_after_current {
                Some("После трека".to_string())
            } else {
                None
            }
        } else {
            None
        };

        let dj_on = self.ui.dj_enabled;
        let dj_mixing = self.ui.dj_mixing;
        let dj_label = if dj_mixing {
            let fx = if self.ui.dj_active_fx.is_empty() {
                "MIX"
            } else {
                self.ui.dj_active_fx.as_str()
            };
            let p = if self.dj_mix_visual_prog.is_finite() {
                self.dj_mix_visual_prog.clamp(0.0, 1.0)
            } else {
                0.0
            };
            format!("⚡ {fx} {}%", (p * 100.0).round() as u32)
        } else if dj_on {
            if let Some(a) = cur
                .and_then(|t| self.ui.dj_analyses.get(&t.id))
                .filter(|a| a.bpm > 0.0)
            {
                format!("DJ {:.0} {}", a.bpm, a.camelot)
            } else {
                "DJ".to_string()
            }
        } else {
            "DJ".to_string()
        };

        let cat_jam_bpm = cur.and_then(|tr| {
            if self.ui.settings.modules.cat_jam {
                Some(
                    self.ui
                        .dj_analyses
                        .get(&tr.id)
                        .map(|a| a.bpm)
                        .filter(|b| *b > 0.0)
                        .unwrap_or(120.0),
                )
            } else {
                None
            }
        });

        let jam_active = self.ui.jam.role != noctune_core::jam::JamRole::Off;
        let is_jam_guest = self.ui.jam.role == noctune_core::jam::JamRole::Guest;
        let render_jam_pill =
            |id_prefix: &'static str, cx: &mut Context<Self>| -> Option<gpui::Stateful<gpui::Div>> {
            if !jam_active {
                return None;
            }
            let role = self.ui.jam.role;
            let peers = self.ui.jam.peer_count;
            let role_lbl = match role {
                noctune_core::jam::JamRole::Host => {
                    if peers > 0 {
                        format!("Jam Хост · {peers}")
                    } else {
                        "Jam Хост".to_string()
                    }
                }
                noctune_core::jam::JamRole::Guest => {
                    if peers > 0 {
                        format!("Jam Гость · {peers}")
                    } else {
                        "Jam Гость".to_string()
                    }
                }
                noctune_core::jam::JamRole::Off => return None,
            };
            let jam_col = if role == noctune_core::jam::JamRole::Host {
                accent
            } else {
                theme::badge_green()
            };
            let share_code = if !self.ui.jam.room_url.is_empty() {
                self.ui.jam.room_url.clone()
            } else {
                self.ui.jam.room_code.clone()
            };
            Some(
                div()
                    .id(SharedString::from(format!("{id_prefix}_jam")))
                    .h(self.spx(24.))
                    .pl_2()
                    .pr_1()
                    .rounded(self.spx(6.))
                    .bg(theme::with_alpha(jam_col, 0.14))
                    .border_1()
                    .border_color(theme::with_alpha(jam_col, 0.34))
                    .hover(move |s| s.bg(theme::with_alpha(jam_col, 0.24)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if role == noctune_core::jam::JamRole::Guest {
                            this.navigate(Page::Wave, cx);
                        } else if !share_code.is_empty() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                share_code.clone(),
                            ));
                            this.show_toast("Код комнаты Jam скопирован");
                            cx.notify();
                        } else {
                            this.modules_tab = ModulesTab::Sync;
                            this.expanded_module = Some("jam");
                            this.navigate(Page::Modules, cx);
                        }
                    }))
                    .child(icon(Icon::Link, self.s(11.0), jam_col))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(self.spx(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(jam_col)
                            .child(role_lbl),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_prefix}_jam_stop")))
                            .size(self.spx(16.))
                            .rounded_full()
                            .hover(|s| s.bg(rgba(0xffffff22)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.core.stop_jam();
                                this.show_toast("Jam-комната отключена");
                                cx.notify();
                            }))
                            .child(icon(Icon::Close, self.s(9.5), jam_col)),
                    ),
            )
        };
        let sleep_mod_on = self.ui.settings.modules.sleep_timer;

        let mut col = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.render_remote_banner("mp", true, cx), |d, banner| {
                d.child(banner)
            });

        // Optional compact utility header inside MobileHub player tab (FLAC + Jam + Sleep + DJ + EQ + Fullscreen)
        if hub_mode {
            let eq_highlighted = self.page == Page::Eq || self.ui.settings.eq.enabled;
            col = col.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .when(!self.ui.quality_badge.is_empty(), |d| {
                                let badge_col = self.quality_badge_color();
                                d.child(
                                    div()
                                        .h(self.spx(24.))
                                        .px_2()
                                        .rounded(self.spx(6.))
                                        .bg(theme::with_alpha(badge_col, 0.16))
                                        .border_1()
                                        .border_color(theme::with_alpha(badge_col, 0.40))
                                        .flex()
                                        .items_center()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(badge_col)
                                        .whitespace_nowrap()
                                        .child(self.ui.quality_badge.clone()),
                                )
                            })
                            .when_some(render_jam_pill("mp_top", cx), |d, pill| d.child(pill))
                            .when_some(sleep_label.clone(), |d, lbl| {
                                d.child(
                                    div()
                                        .id("mp_sleep_top")
                                        .h(self.spx(24.))
                                        .px_2()
                                        .rounded(self.spx(6.))
                                        .bg(theme::with_alpha(accent, 0.14))
                                        .hover(|s| s.bg(theme::with_alpha(accent, 0.24)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent)
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.modules_tab = ModulesTab::Audio;
                                            this.expanded_module = Some("sleep_timer");
                                            this.navigate(Page::Modules, cx);
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.core.set_sleep_timer_mins(None);
                                                this.ui.sleep_timer_end_ts = None;
                                                this.ui.sleep_after_current = false;
                                                this.show_toast("Таймер сна отменён");
                                                cx.notify();
                                            }),
                                        )
                                        .child(icon(Icon::History, self.s(11.0), accent))
                                        .child(lbl),
                                )
                            })
                            .when(sleep_mod_on && sleep_label.is_none(), |d| {
                                d.child(
                                    div()
                                        .id("mp_sleep_quick_top")
                                        .h(self.spx(24.))
                                        .px_2()
                                        .rounded(self.spx(6.))
                                        .bg(theme::bg_chip())
                                        .border_1()
                                        .border_color(theme::hairline())
                                        .hover(|s| {
                                            s.bg(theme::bg_chip_hover()).text_color(theme::white())
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_secondary())
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.modules_tab = ModulesTab::Audio;
                                            this.expanded_module = Some("sleep_timer");
                                            this.navigate(Page::Modules, cx);
                                        }))
                                        .child(icon(Icon::History, self.s(11.0), theme::text_secondary()))
                                        .child("Сон"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(self.render_mobile_dj_cluster(dj_on, dj_mixing, &dj_label, cx))
                            .when_some(cat_jam_bpm, |d, bpm| {
                                d.child(crate::cat_jam::render_cat_jam(
                                    self.anim_clock,
                                    bpm,
                                    self.ui.is_playing,
                                    accent,
                                    self.s(24.0),
                                ))
                            })
                            .child(
                                self.sq_btn(HubSqBtn {
                                    id: "mp_top_eq",
                                    ic: Icon::Eq,
                                    ic_col: if eq_highlighted {
                                        accent
                                    } else {
                                        theme::text_secondary()
                                    },
                                    sz: 26.0,
                                    ic_sz: 13.5,
                                    radius: 7.0,
                                    bg: if eq_highlighted {
                                        theme::with_alpha(accent, 0.14)
                                    } else {
                                        theme::bg_chip()
                                    },
                                    hover_bg: theme::bg_chip_hover(),
                                    border: Some(if eq_highlighted {
                                        theme::with_alpha(accent, 0.34)
                                    } else {
                                        theme::hairline()
                                    }),
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Eq, cx);
                                })),
                            )
                            .child(
                                self.sq_btn(HubSqBtn {
                                    id: "mp_top_fs",
                                    ic: Icon::Fullscreen,
                                    ic_col: if self.fullscreen {
                                        accent
                                    } else {
                                        theme::text_secondary()
                                    },
                                    sz: 26.0,
                                    ic_sz: 13.0,
                                    radius: 7.0,
                                    bg: theme::bg_chip(),
                                    hover_bg: theme::bg_chip_hover(),
                                    border: Some(theme::hairline()),
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fullscreen = !this.fullscreen;
                                    if this.fullscreen {
                                        this.ensure_lyrics_for_current();
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            );
        }

        // 1. Hero Artwork (full-width square cover matching right panel width, click -> Fullscreen)
        let cover_url = cur.and_then(|t| self.best_right_panel_cover_url(t, cover_rendered_px));
        let cover_wrap = div().w_full().flex().justify_center().child(
            div()
                .id("mp_cover_fs")
                .rounded(self.spx(14.))
                .shadow(cover_glow_shadow(
                    self.cur_fs_ambient,
                    if self.ui.is_playing { 0.55 } else { 0.15 },
                ))
                .cursor_pointer()
                .hover(|s| s.opacity(0.92))
                .active(|s| s.opacity(0.8))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_current_track_menu(ev.position, cx);
                    }),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.fullscreen = !this.fullscreen;
                    if this.fullscreen {
                        this.ensure_lyrics_for_current();
                    }
                    cx.notify();
                }))
                .child(self.cover_img(cover_url, cover_sz, 14.0)),
        );
        col = col.child(cover_wrap);

        // 2. Title + Artist + 3 rounded-square action buttons (Лайк / Дизлайк / Волна)
        if let Some(tr) = cur {
            let liked = self.ui.liked_ids.contains(&tr.id);
            let disliked = self.ui.disliked_ids.contains(&tr.id);
            let tr_like = tr.clone();
            let tr_dis = tr.clone();
            let is_wave = self.ui.wave_active && !self.ui.wave_generative_active;
            let is_gen = self.ui.wave_generative_active;
            let first_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());

            let mut mp_artists_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .text_xs()
                .text_color(theme::text_secondary());
            if tr.artists.is_empty() {
                mp_artists_row = mp_artists_row.child(tr.artist_names());
            } else {
                for (ai, art) in tr.artists.iter().enumerate() {
                    if ai > 0 {
                        mp_artists_row = mp_artists_row.child(div().mr_1().child(","));
                    }
                    let aid = art.id.clone();
                    mp_artists_row = mp_artists_row.child(
                        div()
                            .id(SharedString::from(format!("mp_art_{ai}")))
                            .when(!aid.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme::white()).underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(Page::Artist(aid.clone()), cx);
                                    }))
                            })
                            .child(art.name.clone()),
                    );
                }
            }

            let wave_sq = if is_wave {
                self.sq_btn(HubSqBtn {
                    id: "mp_save_wave",
                    ic: Icon::StarFilled,
                    ic_col: accent,
                    sz: 30.0,
                    ic_sz: 14.0,
                    radius: 8.0,
                    bg: theme::with_alpha(accent, 0.16),
                    hover_bg: theme::with_alpha(accent, 0.26),
                    border: Some(theme::with_alpha(accent, 0.38)),
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_save_current_wave_modal(window, cx);
                }))
            } else {
                self.sq_btn(HubSqBtn {
                    id: "mp_continue_wave",
                    ic: Icon::Wave,
                    ic_col: if is_gen { accent } else { theme::text_secondary() },
                    sz: 30.0,
                    ic_sz: 14.0,
                    radius: 8.0,
                    bg: theme::bg_chip(),
                    hover_bg: theme::with_alpha(accent, 0.18),
                    border: Some(theme::hairline()),
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_gen {
                        this.navigate(Page::Wave, cx);
                    } else {
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            c.continue_wave_from_current_track().await;
                        });
                        cx.notify();
                    }
                }))
            };

            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("mp_track_meta")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_current_track_menu(ev.position, cx);
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .id("mp_title")
                                            .min_w_0()
                                            .truncate()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .when_some(first_alb, |d, aid| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.underline())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.navigate(Page::Album(aid.clone()), cx);
                                                    }))
                                            })
                                            .child(tr.display_title()),
                                    )
                                    .when_some(
                                        self.ui
                                            .current_track_uncensor_badge
                                            .clone()
                                            .filter(|b| !b.is_empty()),
                                        |d, badge| {
                                            let is_local = badge.eq_ignore_ascii_case("LOCAL");
                                            let pc = if is_local {
                                                theme::badge_green()
                                            } else {
                                                accent
                                            };
                                            d.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px_1p5()
                                                    .py(self.spx(1.))
                                                    .rounded(self.spx(4.))
                                                    .bg(theme::with_alpha(pc, 0.14))
                                                    .text_size(self.spx(9.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(pc)
                                                    .child(badge),
                                            )
                                        },
                                    ),
                            )
                            .child(mp_artists_row),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                self.sq_btn(HubSqBtn {
                                    id: "mp_like",
                                    ic: if liked {
                                        Icon::HeartFilled
                                    } else {
                                        Icon::HeartOutline
                                    },
                                    ic_col: if liked {
                                        theme::heart_red()
                                    } else {
                                        theme::text_secondary()
                                    },
                                    sz: 30.0,
                                    ic_sz: 14.0,
                                    radius: 8.0,
                                    bg: if liked {
                                        theme::with_alpha(theme::heart_red(), 0.16)
                                    } else {
                                        theme::bg_chip()
                                    },
                                    hover_bg: if liked {
                                        theme::with_alpha(theme::heart_red(), 0.26)
                                    } else {
                                        theme::bg_chip_hover()
                                    },
                                    border: Some(if liked {
                                        theme::with_alpha(theme::heart_red(), 0.36)
                                    } else {
                                        theme::hairline()
                                    }),
                                })
                                .on_click(cx.listener(move |this, _, _, _| {
                                    let c = this.core.clone();
                                    let t = tr_like.clone();
                                    this.rt.spawn(async move { c.toggle_like_track(t).await });
                                })),
                            )
                            .child(
                                self.sq_btn(HubSqBtn {
                                    id: "mp_dislike",
                                    ic: Icon::Dislike,
                                    ic_col: if disliked {
                                        theme::danger_red()
                                    } else {
                                        theme::text_secondary()
                                    },
                                    sz: 30.0,
                                    ic_sz: 14.0,
                                    radius: 8.0,
                                    bg: if disliked {
                                        theme::with_alpha(theme::danger_red(), 0.18)
                                    } else {
                                        theme::bg_chip()
                                    },
                                    hover_bg: if disliked {
                                        theme::with_alpha(theme::danger_red(), 0.28)
                                    } else {
                                        theme::with_alpha(theme::danger_red(), 0.18)
                                    },
                                    border: Some(if disliked {
                                        theme::with_alpha(theme::danger_red(), 0.42)
                                    } else {
                                        theme::hairline()
                                    }),
                                })
                                .on_click(cx.listener(move |this, _, _, _| {
                                    let c = this.core.clone();
                                    let t = tr_dis.clone();
                                    this.rt.spawn(async move { c.dislike_track(t).await });
                                })),
                            )
                            .child(wave_sq),
                    ),
            );
        } else {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Ничего не играет"),
                    )
                    .child(self.action_chip(
                        "mp_start_wave",
                        format!("Включить {}", self.wave_label_acc()),
                        cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                    )),
            );
        }

        // 3. Full-width Mobile Seekbar + timestamps / AI DJ mix bar
        let seek_section = if dj_mixing {
            let p = if self.dj_mix_visual_prog.is_finite() {
                self.dj_mix_visual_prog.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct = (p * 100.0).round() as u32;
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .w_full()
                        .h(self.spx(6.))
                        .rounded_full()
                        .bg(rgba(0xffffff1e))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(p.clamp(0.03, 1.0)))
                                .rounded_full()
                                .bg(linear_gradient(
                                    90.0,
                                    linear_color_stop(accent, 0.0),
                                    linear_color_stop(accent2, 1.0),
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(self.spx(11.0))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent)
                                .child("⚡ AI DJ сведение"),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent)
                                .child(format!("{pct}%")),
                        ),
                )
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .flex()
                        .items_center()
                        .child(bar_slider(
                            "mp_seek_bar",
                            prog,
                            self.s(16.0),
                            theme::white(),
                            rgba(0xffffff28).into(),
                            None,
                            cx.listener(move |this, &ratio: &f32, _, cx| {
                                this.request_seek_ratio(ratio, cx);
                            }),
                        ))
                        .when(
                            ab_enabled
                                && self.ui.duration_secs > 0.0
                                && self.ui.ab_loop_a.is_some(),
                            |wrap| {
                                let a = self.ui.ab_loop_a.unwrap_or(0.0);
                                let a_f = (a / self.ui.duration_secs).clamp(0.0, 1.0) as f32;
                                if let Some(b) = self.ui.ab_loop_b {
                                    let b_f = (b / self.ui.duration_secs).clamp(0.0, 1.0) as f32;
                                    let lo = a_f.min(b_f);
                                    let span = (a_f.max(b_f) - lo).max(0.008);
                                    wrap.child(
                                        div()
                                            .absolute()
                                            .top(self.spx(6.))
                                            .left(relative(lo))
                                            .w(relative(span))
                                            .h(self.spx(4.))
                                            .rounded_full()
                                            .bg(theme::with_alpha(accent, 0.36)),
                                    )
                                } else {
                                    wrap.child(
                                        div()
                                            .absolute()
                                            .top(self.spx(2.))
                                            .left(relative(a_f))
                                            .w(self.spx(2.))
                                            .h(self.spx(12.))
                                            .rounded_full()
                                            .bg(accent),
                                    )
                                }
                            },
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(self.spx(11.0))
                        .text_color(theme::text_muted())
                        .child(format_mmss(self.live_pos_secs))
                        .when(ab_enabled, |d| {
                            d.child(
                                div()
                                    .id("mp_ab_loop")
                                    .px_1p5()
                                    .py(self.spx(1.))
                                    .rounded(self.spx(4.))
                                    .cursor_pointer()
                                    .bg(if ab_active || ab_pending {
                                        theme::with_alpha(accent, 0.16)
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .text_size(self.spx(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if ab_active || ab_pending {
                                        accent
                                    } else {
                                        theme::text_muted()
                                    })
                                    .hover(|s| s.text_color(theme::white()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.core.cycle_ab_loop();
                                        let snap = this.core.state.read();
                                        this.ui.ab_loop_a = snap.ab_loop_a;
                                        this.ui.ab_loop_b = snap.ab_loop_b;
                                        drop(snap);
                                        cx.notify();
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.core.clear_ab_loop();
                                            this.ui.ab_loop_a = None;
                                            this.ui.ab_loop_b = None;
                                            cx.notify();
                                        }),
                                    )
                                    .child(ab_label),
                            )
                        })
                        .child(format_mmss(self.ui.duration_secs)),
                )
        };
        col = col.child(seek_section);

        // 4. Large Tactile Mobile Transport Row (Shuffle · Prev · 50px Play · Next · Repeat)
        col = col.child(
            div()
                .w_full()
                .px_1()
                .when(is_jam_guest, |d| d.opacity(0.72))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("mp_shuf")
                        .h(self.spx(34.))
                        .min_w(self.spx(34.))
                        .px_1p5()
                        .rounded(self.spx(9.))
                        .when(self.ui.smart_shuffle, |d| {
                            d.bg(theme::with_alpha(accent2, 0.14))
                        })
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .active(|s| s.opacity(0.72))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_0p5()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.cycle_shuffle_mode(None).await });
                            cx.notify();
                        }))
                        .child(icon(
                            Icon::Shuffle,
                            self.s(16.5),
                            if self.ui.smart_shuffle {
                                accent2
                            } else if self.ui.shuffle {
                                accent
                            } else {
                                theme::text_secondary()
                            },
                        ))
                        .when(self.ui.smart_shuffle, |d| {
                            d.child(icon(Icon::StarFilled, self.s(9.0), accent2))
                        }),
                )
                .child(
                    self.sq_btn(HubSqBtn {
                        id: "mp_prev",
                        ic: Icon::Prev,
                        ic_col: theme::white(),
                        sz: 36.0,
                        ic_sz: 20.0,
                        radius: 9.0,
                        bg: rgba(0x00000000).into(),
                        hover_bg: theme::bg_row_hover(),
                        border: None,
                    })
                    .on_click(cx.listener(|this, _, _, _| {
                        let c = this.core.clone();
                        this.rt.spawn(async move { c.prev_track().await });
                    })),
                )
                .child(
                    div()
                        .id("mp_play")
                        .size(self.spx(50.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(theme::white())
                        .hover(|s| s.bg(rgb(0xe8e8e8)))
                        .active(|s| s.opacity(0.78))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if has_track {
                                this.core.toggle_play_pause();
                                cx.notify();
                            } else {
                                this.start_default_wave(cx);
                            }
                        }))
                        .child(icon(
                            if self.ui.is_playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            },
                            self.s(20.0),
                            theme::text_dark(),
                        )),
                )
                .child(
                    self.sq_btn(HubSqBtn {
                        id: "mp_next",
                        ic: Icon::Next,
                        ic_col: theme::white(),
                        sz: 36.0,
                        ic_sz: 20.0,
                        radius: 9.0,
                        bg: rgba(0x00000000).into(),
                        hover_bg: theme::bg_row_hover(),
                        border: None,
                    })
                    .on_click(cx.listener(|this, _, _, _| {
                        let c = this.core.clone();
                        this.rt.spawn(async move { c.next_track().await });
                    })),
                )
                .child(
                    self.sq_btn(HubSqBtn {
                        id: "mp_rep",
                        ic: repeat_ic,
                        ic_col: if self.ui.repeat != RepeatMode::None {
                            accent
                        } else {
                            theme::text_secondary()
                        },
                        sz: 34.0,
                        ic_sz: 16.5,
                        radius: 9.0,
                        bg: rgba(0x00000000).into(),
                        hover_bg: theme::bg_row_hover(),
                        border: None,
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = this.ui.repeat.cycle();
                        this.core.set_repeat(next);
                        this.ui.repeat = next;
                        cx.notify();
                    })),
                ),
        );

        // 5. Volume Card (Mute + slider + mouse wheel + % + Devices)
        col = col.child(
            div()
                .id("mp_vol_card")
                .w_full()
                .px_2p5()
                .py_1p5()
                .rounded(self.spx(9.))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::hairline())
                .flex()
                .items_center()
                .gap_2()
                .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                    this.adjust_volume_on_scroll(ev, cx);
                }))
                .child(
                    self.sq_btn(HubSqBtn {
                        id: "mp_mute",
                        ic: vol_ic,
                        ic_col: theme::white(),
                        sz: 24.0,
                        ic_sz: 14.5,
                        radius: 6.0,
                        bg: rgba(0x00000000).into(),
                        hover_bg: theme::bg_row_hover(),
                        border: None,
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.core.toggle_mute();
                        cx.notify();
                    })),
                )
                .child(
                    div().flex_1().min_w_0().flex().items_center().child(bar_slider(
                        "mp_vol_bar",
                        vol_visual_eff.clamp(0.0, 1.0),
                        self.s(16.0),
                        theme::white(),
                        rgba(0xffffff26).into(),
                        None,
                        cx.listener(|this, &ratio: &f32, _, cx| {
                            this.core.set_volume(ratio);
                            if this.ui.connect.target.is_remote() {
                                this.ui.connect.active_device_volume = ratio;
                                if ratio > 0.0 {
                                    this.ui.connect.active_device_muted = false;
                                }
                            } else {
                                this.ui.volume = ratio;
                                if ratio > 0.0 {
                                    this.ui.muted = false;
                                }
                                this.vol_visual = ratio;
                            }
                            cx.notify();
                        }),
                    )),
                )
                .child(
                    div()
                        .w(self.spx(32.))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .text_size(self.spx(11.0))
                        .text_color(theme::text_muted())
                        .child(format!("{vol_pct}%")),
                )
                .child(self.render_devices_button(
                    "mp_devices".into(),
                    self.s(24.0),
                    self.s(14.0),
                    self.s(6.0),
                    false,
                    cx,
                )),
        );

        // 6. Live embedded Acoustic Stage visualizer strip (click cycles bars -> wave -> radial)
        if self.ui.settings.modules.visualizer && self.visualizer_dock_open {
            let cur_style = self.ui.settings.modules.visualizer_style.clone();
            col = col.child(
                div()
                    .id("mp_viz_stage")
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(self.spx(9.))
                    .bg(theme::bg_recessed())
                    .border_1()
                    .border_color(theme::hairline())
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme::with_alpha(accent, 0.35)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = match this.ui.settings.modules.visualizer_style.as_str() {
                            "bars" => "wave",
                            "wave" => "radial",
                            _ => "bars",
                        };
                        this.ui.settings.modules.visualizer_style = next.into();
                        this.core.mutate_settings(|s| {
                            s.modules.visualizer_style = next.into();
                        });
                        cx.notify();
                    }))
                    .child(crate::visualizer::render_visualizer(
                        &self.visualizer_state,
                        &cur_style,
                        accent,
                        accent2,
                        self.s(36.0),
                        true,
                    )),
            );
        }

        // 7. Utility Strip for RightPlayer mode (Quality badge + DJ + Sleep + CatJam + Fullscreen)
        if !hub_mode {
            col = col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .when(!self.ui.quality_badge.is_empty(), |d| {
                                let badge_col = self.quality_badge_color();
                                d.child(
                                    div()
                                        .h(self.spx(26.))
                                        .px_2()
                                        .rounded(self.spx(7.))
                                        .bg(theme::with_alpha(badge_col, 0.16))
                                        .border_1()
                                        .border_color(theme::with_alpha(badge_col, 0.40))
                                        .flex()
                                        .items_center()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(badge_col)
                                        .whitespace_nowrap()
                                        .child(self.ui.quality_badge.clone()),
                                )
                            })
                            .child(self.render_mobile_dj_cluster(dj_on, dj_mixing, &dj_label, cx))
                            .when_some(render_jam_pill("mp_rp", cx), |d, pill| d.child(pill))
                            .when_some(sleep_label.clone(), |d, lbl| {
                                d.child(
                                    div()
                                        .id("mp_sleep_rp")
                                        .h(self.spx(26.))
                                        .px_2()
                                        .rounded(self.spx(7.))
                                        .bg(theme::with_alpha(accent, 0.14))
                                        .hover(|s| s.bg(theme::with_alpha(accent, 0.24)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent)
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.modules_tab = ModulesTab::Audio;
                                            this.expanded_module = Some("sleep_timer");
                                            this.navigate(Page::Modules, cx);
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.core.set_sleep_timer_mins(None);
                                                this.ui.sleep_timer_end_ts = None;
                                                this.ui.sleep_after_current = false;
                                                this.show_toast("Таймер сна отменён");
                                                cx.notify();
                                            }),
                                        )
                                        .child(icon(Icon::History, self.s(11.0), accent))
                                        .child(lbl),
                                )
                            })
                            .when(sleep_mod_on && sleep_label.is_none(), |d| {
                                d.child(
                                    div()
                                        .id("mp_sleep_quick_rp")
                                        .h(self.spx(26.))
                                        .px_2()
                                        .rounded(self.spx(7.))
                                        .bg(theme::bg_chip())
                                        .border_1()
                                        .border_color(theme::hairline())
                                        .hover(|s| {
                                            s.bg(theme::bg_chip_hover()).text_color(theme::white())
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_secondary())
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.modules_tab = ModulesTab::Audio;
                                            this.expanded_module = Some("sleep_timer");
                                            this.navigate(Page::Modules, cx);
                                        }))
                                        .child(icon(Icon::History, self.s(11.0), theme::text_secondary()))
                                        .child("Сон"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when_some(cat_jam_bpm, |d, bpm| {
                                d.child(crate::cat_jam::render_cat_jam(
                                    self.anim_clock,
                                    bpm,
                                    self.ui.is_playing,
                                    accent,
                                    self.s(24.0),
                                ))
                            })
                            .child(
                                self.sq_btn(HubSqBtn {
                                    id: "mp_rp_fs",
                                    ic: Icon::Fullscreen,
                                    ic_col: if self.fullscreen {
                                        accent
                                    } else {
                                        theme::text_secondary()
                                    },
                                    sz: 26.0,
                                    ic_sz: 13.5,
                                    radius: 7.0,
                                    bg: theme::bg_chip(),
                                    hover_bg: theme::bg_chip_hover(),
                                    border: Some(theme::hairline()),
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fullscreen = !this.fullscreen;
                                    if this.fullscreen {
                                        this.ensure_lyrics_for_current();
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            );
        }

        col
    }

    fn render_mobile_dj_cluster(
        &self,
        dj_on: bool,
        dj_mixing: bool,
        dj_label: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("mp_dj_btn")
                    .h(self.spx(26.))
                    .px_2()
                    .rounded(self.spx(7.))
                    .bg(if dj_mixing {
                        accent
                    } else if dj_on {
                        theme::with_alpha(accent, 0.16)
                    } else {
                        theme::bg_chip()
                    })
                    .border_1()
                    .border_color(if dj_on || dj_mixing {
                        theme::with_alpha(accent, 0.38)
                    } else {
                        theme::hairline()
                    })
                    .hover(|s| {
                        if dj_mixing {
                            s.bg(theme::accent_gold_hover())
                        } else {
                            s.bg(theme::bg_chip_hover())
                        }
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(self.spx(10.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if dj_mixing {
                        theme::text_on_accent()
                    } else if dj_on {
                        accent
                    } else {
                        theme::text_secondary()
                    })
                    .whitespace_nowrap()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.dj_enabled;
                        this.ui.dj_enabled = next;
                        let c = this.core.clone();
                        let (st, sm, sc, bm) = (
                            this.ui.dj_style,
                            this.ui.dj_set_mode,
                            this.ui.dj_transition_secs,
                            this.ui.dj_beatmatch,
                        );
                        if next {
                            this.right_open = true;
                            this.switch_right_tab(RightTab::Queue, cx);
                        }
                        this.rt
                            .spawn(async move { c.set_dj_config(next, st, sm, sc, bm).await });
                        this.show_toast(if next {
                            format!("Club AI DJ включён ({} • {})", sm.label(), st.label())
                        } else {
                            "Club AI DJ выключен".to_string()
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Sparkles,
                        self.s(11.5),
                        if dj_mixing {
                            theme::text_on_accent()
                        } else if dj_on {
                            accent
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(dj_label.to_string()),
            )
            .when(dj_on && !dj_mixing, |row| {
                row.child(
                    div()
                        .id("mp_dj_now")
                        .h(self.spx(26.))
                        .px_1p5()
                        .rounded(self.spx(7.))
                        .bg(theme::with_alpha(accent, 0.16))
                        .hover(|s| s.bg(accent).text_color(theme::text_on_accent()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_size(self.spx(10.5))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_color(accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.trigger_dj_mix_now().await });
                            cx.notify();
                        }))
                        .child("⚡"),
                )
            })
    }

    /// Docked Mobile Mini-Player shown above the bottom tab bar on non-Player tabs
    /// (so Pause / Next / Like / Progress stay 1 click away when no bottom player bar exists).
    pub(super) fn render_mobile_mini_player(&self, cx: &mut Context<Self>) -> gpui::Div {
        let cur = self.ui.current_track.as_ref();
        let has_track = cur.is_some();
        let prog = self.seek_progress();
        let accent = theme::accent_gold();

        let (title, sub, cover_url, liked, tr_like) = if let Some(tr) = cur {
            (
                tr.display_title(),
                format!("{} · {}", tr.artist_names(), format_mmss(self.live_pos_secs)),
                tr.cover_url(100),
                self.ui.liked_ids.contains(&tr.id),
                Some(tr.clone()),
            )
        } else {
            (
                "Ничего не играет".to_string(),
                format!("Нажми Play для {}", self.wave_label_gen()),
                None,
                false,
                None,
            )
        };

        div()
            .w_full()
            .flex_shrink_0()
            .px_2p5()
            .pt_1p5()
            .pb_2()
            .child(
                div()
                    .id("mini_pl_card")
                    .w_full()
                    .rounded(self.spx(10.))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::hairline())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                        this.adjust_volume_on_scroll(ev, cx);
                    }))
                    .when_some(self.render_remote_banner("mini", true, cx), |d, banner| {
                        d.child(banner)
                    })
                    .child(
                        div()
                            .w_full()
                            .px_2()
                            .pt_1p5()
                            .pb_0p5()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.track_slide(
                                div()
                                    .id("mini_pl_open")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_current_track_menu(ev.position, cx);
                                        }),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_right_tab(RightTab::NowPlaying, cx);
                                    }))
                                    .child(self.cover_img(cover_url, 38.0, 6.0))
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
                                                    .child(title),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(self.spx(10.5))
                                                    .text_color(theme::text_secondary())
                                                    .child(sub),
                                            ),
                                    ),
                                38.0, 6.0,
                            ))
                            .child(self.render_devices_button(
                                "mini_pl_devices".into(),
                                self.s(26.0),
                                self.s(13.5),
                                self.s(7.0),
                                true,
                                cx,
                            ))
                            .when_some(tr_like, |d, tr_l| {
                                d.child(
                                    self.sq_btn(HubSqBtn {
                                        id: "mini_pl_like",
                                        ic: if liked {
                                            Icon::HeartFilled
                                        } else {
                                            Icon::HeartOutline
                                        },
                                        ic_col: if liked {
                                            theme::heart_red()
                                        } else {
                                            theme::text_secondary()
                                        },
                                        sz: 26.0,
                                        ic_sz: 13.0,
                                        radius: 7.0,
                                        bg: if liked {
                                            theme::with_alpha(theme::heart_red(), 0.16)
                                        } else {
                                            theme::bg_chip()
                                        },
                                        hover_bg: theme::bg_chip_hover(),
                                        border: Some(if liked {
                                            theme::with_alpha(theme::heart_red(), 0.34)
                                        } else {
                                            theme::hairline()
                                        }),
                                    })
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        let c = this.core.clone();
                                        let t = tr_l.clone();
                                        this.rt.spawn(async move { c.toggle_like_track(t).await });
                                    })),
                                )
                            })
                            .child(
                                div()
                                    .id("mini_pl_play")
                                    .size(self.spx(30.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(theme::white())
                                    .hover(|s| s.bg(rgb(0xe8e8e8)))
                                    .active(|s| s.opacity(0.78))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if has_track {
                                            this.core.toggle_play_pause();
                                            cx.notify();
                                        } else {
                                            this.start_default_wave(cx);
                                        }
                                    }))
                                    .child(icon(
                                        if self.ui.is_playing {
                                            Icon::Pause
                                        } else {
                                            Icon::Play
                                        },
                                        self.s(13.0),
                                        theme::text_dark(),
                                    )),
                            )
                            .child(
                                self.sq_btn(HubSqBtn {
                                    id: "mini_pl_next",
                                    ic: Icon::Next,
                                    ic_col: theme::white(),
                                    sz: 26.0,
                                    ic_sz: 13.0,
                                    radius: 7.0,
                                    bg: rgba(0x00000000).into(),
                                    hover_bg: theme::bg_row_hover(),
                                    border: None,
                                })
                                .on_click(cx.listener(|this, _, _, _| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.next_track().await });
                                })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2()
                            .pb_0p5()
                            .rounded_b(self.spx(10.))
                            .flex()
                            .items_center()
                            .child(bar_slider(
                                "mh_mini_seek",
                                prog,
                                self.s(16.0),
                                accent,
                                rgba(0xffffff1a).into(),
                                None,
                                cx.listener(move |this, &ratio: &f32, _, cx| {
                                    this.request_seek_ratio(ratio, cx);
                                }),
                            )),
                    ),
            )
    }

    fn open_mobile_search_or_power_bar(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.settings.modules.power_bar {
            self.power_bar_open = true;
            self.power_bar_query.clear();
            self.power_bar_selected = 0;
            self.power_bar_scroll.scroll_to_item(0);
            self.close_all_popovers();
            self.input_modal = None;
            self.playlist_picker_track = None;
            self.active_field = ActiveField::PowerBar;
            self.input_select_all = false;
            self.focus_handle.focus(window, cx);
            cx.notify();
        } else {
            self.navigate(Page::Search, cx);
            self.active_field = ActiveField::Search;
            self.input_select_all = !self.search_query.is_empty();
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// Mobile Hub Tab 1 (`Меню`): replaces the top half of the left sidebar with a tactile mobile launcher.
    pub(super) fn render_mobile_menu_tab(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let login = self.active_profile_display_label();
        let plus_lbl = if self.is_youtube_only() {
            if self.is_yt_authenticated() && self.ui.settings.yt_music.account_is_premium {
                format!("YouTube Premium · v{}", noctune_core::updater::CURRENT_VERSION)
            } else if self.is_yt_authenticated() {
                format!("YouTube Music · v{}", noctune_core::updater::CURRENT_VERSION)
            } else {
                format!("YouTube Гость · v{}", noctune_core::updater::CURRENT_VERSION)
            }
        } else if self.ui.account.as_ref().is_some_and(|a| a.has_active_plus()) {
            format!("Яндекс Плюс · v{}", noctune_core::updater::CURRENT_VERSION)
        } else {
            format!("Noctune v{}", noctune_core::updater::CURRENT_VERSION)
        };
        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let (mods_on, mods_total) = super::modules::active_modules_count(&self.ui.settings.modules);
        let stats_on = self.ui.settings.modules.listening_stats;

        let profile_hdr = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .id("mh_menu_profile")
                    .flex_1()
                    .min_w_0()
                    .p_1()
                    .rounded(self.spx(10.))
                    .when(self.page == Page::Profile, |d| d.bg(theme::bg_row_active()))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Profile, cx);
                    }))
                    .child(self.user_avatar_el(32.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if self.page == Page::Profile {
                                        accent
                                    } else {
                                        theme::white()
                                    })
                                    .child(login),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(self.spx(11.0))
                                    .text_color(theme::text_muted())
                                    .child(plus_lbl),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(self.is_yt_ui_enabled(), |d| {
                        let yt_status = match &self.ui.yt_transport_status {
                            noctune_core::YtTransportStatus::Socks5 { .. }
                            | noctune_core::YtTransportStatus::HttpProxy { .. } => {
                                Some((theme::badge_green(), "YT Proxy"))
                            }
                            noctune_core::YtTransportStatus::LanGateway { .. } => {
                                Some((accent, "YT LAN"))
                            }
                            noctune_core::YtTransportStatus::Direct => None,
                            noctune_core::YtTransportStatus::Unavailable { .. } => {
                                Some((theme::danger_red(), "YT !"))
                            }
                        };
                        let Some((yt_tint, yt_lbl)) = yt_status else {
                            return d;
                        };
                        let yt_bg = theme::with_alpha(yt_tint, 0.14);
                        let yt_hover = theme::with_alpha(yt_tint, 0.24);
                        let yt_border = theme::with_alpha(yt_tint, 0.28);
                        d.child(
                            div()
                                .id("mh_menu_yt_status")
                                .h(self.spx(30.))
                                .px_2()
                                .rounded(self.spx(8.))
                                .bg(yt_bg)
                                .border_1()
                                .border_color(yt_border)
                                .hover(move |s| s.bg(yt_hover))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Settings, cx);
                                }))
                                .child(div().size(self.spx(6.5)).rounded_full().bg(yt_tint))
                                .child(
                                    div()
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .child(yt_lbl),
                                ),
                        )
                    })
                    .child(
                        self.sq_btn(HubSqBtn {
                            id: "mh_menu_settings",
                            ic: Icon::Settings,
                            ic_col: if self.settings_open {
                                accent
                            } else {
                                theme::text_secondary()
                            },
                            sz: 30.0,
                            ic_sz: 14.5,
                            radius: 8.0,
                            bg: if self.settings_open {
                                theme::with_alpha(accent, 0.16)
                            } else {
                                theme::bg_chip()
                            },
                            hover_bg: theme::bg_chip_hover(),
                            border: Some(if self.settings_open {
                                theme::with_alpha(accent, 0.36)
                            } else {
                                theme::hairline()
                            }),
                        })
                        .relative()
                        .child(self.settings_anchor_marker())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::Settings, cx);
                        })),
                    ),
            );

        // Hero Wave card (sibling click targets: left opens Wave studio, right Play starts default wave directly)
        let wave_active = self.ui.wave_active || self.page == Page::Wave;
        let default_wave_playing = self.is_default_wave_active() && self.ui.is_playing;
        let wave_hero = div()
            .w_full()
            .p_1p5()
            .rounded(self.spx(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(if wave_active {
                theme::with_alpha(accent, 0.42)
            } else {
                theme::hairline()
            })
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .id("mh_wave_hero")
                    .flex_1()
                    .min_w_0()
                    .p_1p5()
                    .rounded(self.spx(9.))
                    .hover(|s| s.bg(theme::bg_card_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                    .child(
                        div()
                            .size(self.spx(38.))
                            .flex_shrink_0()
                            .rounded(self.spx(9.))
                            .bg(theme::with_alpha(accent, 0.16))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if wave_playing {
                                eq_bars(true, accent, self.s(16.0)).into_any_element()
                            } else {
                                icon(Icon::Wave, self.s(18.0), accent).into_any_element()
                            }),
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
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(self.wave_label()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(self.spx(11.0))
                                    .text_color(theme::text_secondary())
                                    .child(if default_wave_playing {
                                        "Персональный поток · играет"
                                    } else {
                                        "▶ справа — сразу без настроек"
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .id("mh_wave_play")
                    .mr_1p5()
                    .size(self.spx(34.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(accent)
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_default_wave(cx);
                    }))
                    .child(icon(
                        if default_wave_playing {
                            Icon::Pause
                        } else {
                            Icon::Play
                        },
                        self.s(13.5),
                        theme::text_on_accent(),
                    )),
            );

        // 2x2 Navigation Grid
        let nav_tile = |id: &'static str,
                        ic: Icon,
                        title: &'static str,
                        sub: String,
                        target: Page,
                        cx: &mut Context<Self>| {
            let active = self.page == target;
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .p_3()
                .rounded(self.spx(11.))
                .bg(if active {
                    theme::bg_card_hover()
                } else {
                    theme::bg_card()
                })
                .border_1()
                .border_color(if active {
                    theme::with_alpha(accent, 0.42)
                } else {
                    theme::hairline()
                })
                .hover(|s| s.bg(theme::bg_card_hover()))
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap_2()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(target.clone(), cx);
                }))
                .child(
                    div()
                        .size(self.spx(28.))
                        .rounded(self.spx(8.))
                        .bg(if active {
                            theme::with_alpha(accent, 0.16)
                        } else {
                            theme::bg_chip()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(ic, self.s(14.5), if active { accent } else { theme::white() })),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(self.spx(10.5))
                                .text_color(theme::text_muted())
                                .child(sub),
                        ),
                )
        };

        let tile4 = nav_tile(
            "mh_tile_offline",
            Icon::Offline,
            "Офлайн",
            format!("{} треков", self.ui.offline_tracks.len()),
            Page::Collection(CollectionTab::Offline),
            cx,
        );

        let nav_grid = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_2()
                    .child(nav_tile(
                        "mh_tile_home",
                        Icon::Home,
                        "Главная",
                        "Чарты и релизы".into(),
                        Page::Home,
                        cx,
                    ))
                    .child(nav_tile(
                        "mh_tile_ai",
                        Icon::Sliders,
                        "AI-плейлист",
                        "Сборка по вайбу".into(),
                        Page::AiPlaylist,
                        cx,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_2()
                    .child(nav_tile(
                        "mh_tile_mods",
                        Icon::Star,
                        "Модули",
                        format!("{mods_on} из {mods_total} активно"),
                        Page::Modules,
                        cx,
                    ))
                    .child(tile4),
            );

        // Quick Tools row (EQ + Search / Power Bar + optional Stats)
        let search_tool_label = if self.ui.settings.modules.power_bar {
            "Команды · Ctrl+K"
        } else {
            match self.provider_mode() {
                noctune_core::MusicProviderMode::YoutubeOnly => "Поиск в YT Music",
                noctune_core::MusicProviderMode::YandexOnly => "Поиск в Я.Музыке",
                noctune_core::MusicProviderMode::Hybrid => "Поиск музыки",
            }
        };
        let tools_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .id("mh_tool_eq")
                    .flex_1()
                    .h(self.spx(34.))
                    .px_2p5()
                    .rounded(self.spx(9.))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(if self.page == Page::Eq || self.ui.settings.eq.enabled {
                        theme::with_alpha(accent, 0.36)
                    } else {
                        theme::hairline()
                    })
                    .hover(|s| s.bg(theme::bg_card_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Eq, cx)))
                    .child(icon(Icon::Eq, self.s(13.5), accent))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .whitespace_nowrap()
                            .child("Эквалайзер"),
                    ),
            )
            .child(
                div()
                    .id("mh_tool_search")
                    .flex_1()
                    .h(self.spx(34.))
                    .px_2p5()
                    .rounded(self.spx(9.))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::hairline())
                    .hover(|s| s.bg(theme::bg_card_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_mobile_search_or_power_bar(window, cx);
                    }))
                    .child(icon(Icon::Search, self.s(13.5), theme::text_secondary()))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .whitespace_nowrap()
                            .child(search_tool_label),
                    ),
            )
            .when(stats_on, |d| {
                let stats_active = self.page == Page::Stats;
                d.child(
                    div()
                        .id("mh_tool_stats")
                        .flex_1()
                        .h(self.spx(34.))
                        .px_2p5()
                        .rounded(self.spx(9.))
                        .bg(if stats_active {
                            theme::bg_card_hover()
                        } else {
                            theme::bg_card()
                        })
                        .border_1()
                        .border_color(if stats_active {
                            theme::with_alpha(accent, 0.36)
                        } else {
                            theme::hairline()
                        })
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1p5()
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Stats, cx)))
                        .child(icon(
                            Icon::ChartBar,
                            self.s(13.5),
                            if stats_active {
                                accent
                            } else {
                                theme::text_secondary()
                            },
                        ))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if stats_active {
                                    accent
                                } else {
                                    theme::white()
                                })
                                .whitespace_nowrap()
                                .child("Статистика"),
                        ),
                )
            });

        // Quick Waves (saved wave_presets + recent_waves)
        let mut quick_waves: Vec<noctune_cache::WavePreset> =
            self.ui.settings.wave_presets.iter().take(4).cloned().collect();
        if quick_waves.len() < 4 {
            for rw in &self.ui.settings.recent_waves {
                if quick_waves.len() >= 4 {
                    break;
                }
                if !quick_waves.iter().any(|p| p.seeds == rw.seeds) {
                    quick_waves.push(rw.clone());
                }
            }
        }

        let mut waves_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Быстрые волны"),
                    )
                    .child(
                        div()
                            .id("mh_waves_all")
                            .text_size(self.spx(11.0))
                            .text_color(theme::text_muted())
                            .hover(|s| s.text_color(theme::white()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                            .child("Все ›"),
                    ),
            );

        if quick_waves.is_empty() {
            waves_section = waves_section.child(
                div()
                    .id("mh_waves_empty")
                    .w_full()
                    .p_3()
                    .rounded(self.spx(9.))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::hairline())
                    .hover(|s| s.bg(theme::bg_card_hover()))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                    .child(format!(
                        "Открой {} и сохрани любимый пресет для запуска в один клик.",
                        self.wave_label_acc()
                    )),
            );
        } else {
            for (wi, preset) in quick_waves.into_iter().enumerate() {
                let title = preset.name.clone();
                let sub = if !preset.subtitle.is_empty() {
                    preset.subtitle.clone()
                } else {
                    "Сохранённый пресет".to_string()
                };
                let cov = preset.cover_url.clone();
                let is_active_wave =
                    self.active_wave_preset_id.as_deref() == Some(preset.id.as_str());
                let p_click = preset.clone();
                waves_section = waves_section.child(
                    div()
                        .id(SharedString::from(format!("mh_qwave_{wi}")))
                        .w_full()
                        .p_2()
                        .rounded(self.spx(9.))
                        .bg(theme::bg_card())
                        .border_1()
                        .border_color(if is_active_wave {
                            theme::with_alpha(accent, 0.42)
                        } else {
                            rgba(0x00000000).into()
                        })
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.launch_wave_preset(p_click.clone(), cx);
                        }))
                        .child(self.cover_img(cov, 36.0, 6.0))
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
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(self.spx(10.5))
                                        .text_color(theme::text_muted())
                                        .child(sub),
                                ),
                        )
                        .child(
                            div()
                                .size(self.spx(26.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Play, self.s(10.5), theme::white())),
                        ),
                );
            }
        }

        div()
            .w_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(profile_hdr)
            .child(wave_hero)
            .child(nav_grid)
            .child(tools_row)
            .child(waves_section)
    }

    /// 5-tab mobile bottom navigation dock pinned to the bottom of `LayoutMode::MobileHub`.
    pub(super) fn render_mobile_bottom_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let tabs: [(&'static str, &'static str, Icon, RightTab, bool); 5] = [
            ("mh_tab_menu", "Меню", Icon::Grid, RightTab::Menu, self.right_tab == RightTab::Menu),
            (
                "mh_tab_lib",
                "Медиатека",
                Icon::Library,
                RightTab::Library,
                self.right_tab == RightTab::Library,
            ),
            (
                "mh_tab_pl",
                "Плеер",
                Icon::Note,
                RightTab::NowPlaying,
                self.right_tab == RightTab::NowPlaying,
            ),
            (
                "mh_tab_q",
                "Очередь",
                Icon::Queue,
                RightTab::Queue,
                self.right_tab == RightTab::Queue,
            ),
            (
                "mh_tab_lyr",
                "Текст",
                Icon::Lyrics,
                RightTab::Lyrics,
                matches!(self.right_tab, RightTab::Lyrics | RightTab::Eq),
            ),
        ];

        let mut bar = div()
            .w_full()
            .flex_shrink_0()
            .rounded_b(self.spx(10.))
            .bg(theme::bg_recessed())
            .border_t_1()
            .border_color(theme::hairline())
            .px_1p5()
            .pt_1()
            .pb_1p5()
            .flex()
            .items_center()
            .justify_between()
            .gap_0p5();

        for (id, label, ic, target, active) in tabs {
            bar = bar.child(
                div()
                    .id(id)
                    .flex_1()
                    .min_w_0()
                    .py_0p5()
                    .rounded(self.spx(8.))
                    .cursor_pointer()
                    .hover(|s| {
                        if active {
                            s
                        } else {
                            s.bg(theme::bg_row_hover())
                        }
                    })
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(self.spx(2.5))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.switch_right_tab(target, cx);
                    }))
                    .child(
                        div()
                            .w(self.spx(20.))
                            .h(self.spx(2.5))
                            .rounded_full()
                            .bg(if active {
                                accent
                            } else {
                                rgba(0x00000000).into()
                            }),
                    )
                    .child(
                        div()
                            .w(self.spx(34.))
                            .h(self.spx(22.))
                            .rounded(self.spx(7.))
                            .bg(if active {
                                theme::with_alpha(accent, 0.16)
                            } else {
                                rgba(0x00000000).into()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(
                                ic,
                                self.s(15.0),
                                if active {
                                    accent
                                } else {
                                    theme::text_muted()
                                },
                            )),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_center()
                            .text_size(self.spx(10.0))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                theme::white()
                            } else {
                                theme::text_muted()
                            })
                            .child(label),
                    ),
            );
        }

        bar
    }
}
