use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::{bar_slider, eq_bars};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba, Context,
    FontFeatures, FontWeight, MouseButton, Point, SharedString, Window,
};
use noctune_cache::{LayoutMode, RepeatMode};
use noctune_core::YtTransportStatus;
use noctune_glass::{glass_surface, inner_radius, GlassMaterialProfile};
use std::sync::{Arc, LazyLock};

const LG_MARGIN: f32 = 14.0;
const LG_ISLAND_RADIUS: f32 = 22.0;
const LG_CAPSULE_RADIUS: f32 = 22.0;
const LG_CAPSULE_H: f32 = 44.0;
const LG_DOCK_RADIUS: f32 = 26.0;
const LG_DOCK_H: f32 = 74.0;
const LG_DOCK_BOTTOM: f32 = 16.0;
const LG_VIZ_H: f32 = 56.0;
const LG_VIZ_GAP: f32 = 10.0;
const LG_SIDEBAR_COLLAPSED_W: f32 = 64.0;
const LG_COLLAPSE_BREAKPOINT_W: f32 = 1040.0;
const LG_INSPECTOR_DOCK_SIDE_BREAKPOINT_W: f32 = 1020.0;

/// Secondary text ink calibrated to `#BFC1CD` (8.63:1 over `#23242B`, 5.50:1 over 86% scrim on `#FFFFFF`).
#[inline]
fn glass_text_secondary() -> gpui::Hsla {
    rgb(0xbfc1cd).into()
}

#[inline]
fn tabular_nums() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    TNUM.clone()
}

/// Returns the tinted top-bar YT transport badge `(color, label)` only when an
/// exceptional transport state is active (Proxy / LAN Gateway / Unavailable).
/// Returns `None` in normal `Direct` mode so no ugly idle grey/red pill clutters the bar.
pub(super) fn yt_transport_pill_spec(
    status: &YtTransportStatus,
    accent: gpui::Hsla,
) -> Option<(gpui::Hsla, &'static str)> {
    match status {
        YtTransportStatus::Socks5 { .. } | YtTransportStatus::HttpProxy { .. } => {
            Some((theme::badge_green(), "YT Proxy"))
        }
        YtTransportStatus::LanGateway { .. } => Some((accent, "YT LAN")),
        YtTransportStatus::Unavailable { .. } => Some((theme::lg_danger_ink(), "YT !")),
        YtTransportStatus::Direct => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LiquidGlassGeometry {
    pub sidebar_collapsed: bool,
    pub sidebar_w: f32,
    pub right_w: f32,
    pub right_beside_dock: bool,
    pub top_left: f32,
    pub top_right: f32,
    pub dock_left: f32,
    pub dock_w: f32,
    pub right_bottom: f32,
    pub content_left_pad: f32,
    pub content_right_pad: f32,
    pub content_top_pad: f32,
    pub content_bottom_pad: f32,
    pub top_scrim_h: f32,
    pub bottom_scrim_h: f32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_liquid_glass_geometry(
    viewport_w: f32,
    ui_scale: f32,
    sidebar_pref_w: f32,
    right_pref_w: f32,
    collapse_progress: f32,
    right_slide: f32,
    top_inset: f32,
    win_controls_reserve: f32,
    viz_open: bool,
    remote_banner_open: bool,
    hero_bleed: bool,
) -> LiquidGlassGeometry {
    let vw = viewport_w.max(640.0);
    let scale = ui_scale.max(0.5);
    let eff_vw = vw / scale;
    let s = |v: f32| v * scale;
    let cp = if collapse_progress.is_finite() {
        collapse_progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let auto_compact = eff_vw < LG_COLLAPSE_BREAKPOINT_W;
    let sidebar_collapsed = auto_compact || cp >= 0.5;

    let mut sidebar_w = if auto_compact {
        s(LG_SIDEBAR_COLLAPSED_W)
    } else {
        let expanded_w = s(sidebar_pref_w.clamp(190.0, 400.0));
        expanded_w + (s(LG_SIDEBAR_COLLAPSED_W) - expanded_w) * theme::smoothstep(cp)
    };

    let slide = if right_slide.is_finite() {
        right_slide.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut right_w = if slide > 0.01 {
        s(right_pref_w.clamp(280.0, 520.0)) * slide
    } else {
        0.0
    };

    // Never let sidebar + inspector crush the center reading width below 340dp (or 42% on narrow viewports).
    let min_center = s(340.0).min(vw * 0.42);
    let max_chrome_budget = (vw - min_center - LG_MARGIN * 4.0).max(200.0);
    if sidebar_w + right_w > max_chrome_budget {
        if auto_compact || cp >= 0.5 {
            right_w = (max_chrome_budget - sidebar_w).clamp(0.0, right_w);
        } else {
            let ratio = max_chrome_budget / (sidebar_w + right_w).max(1.0);
            let min_sb = s(176.0).min(max_chrome_budget * 0.45).min(sidebar_w);
            sidebar_w = (sidebar_w * ratio).max(min_sb);
            if slide > 0.01 {
                right_w = (max_chrome_budget - sidebar_w).clamp(0.0, right_w);
            }
        }
    }
    let viz_h = if viz_open {
        s(LG_VIZ_H) + LG_VIZ_GAP
    } else {
        0.0
    };
    let remote_h = if remote_banner_open {
        s(28.0) + 8.0
    } else {
        0.0
    };
    let dock_h = s(LG_DOCK_H);

    let dock_left_bound = LG_MARGIN + sidebar_w + 14.0;
    let dock_beside_avail = vw - dock_left_bound - (LG_MARGIN + right_w + 14.0);
    let right_beside_dock = (vw >= LG_INSPECTOR_DOCK_SIDE_BREAKPOINT_W
        && dock_beside_avail >= s(640.0))
        || right_w <= 1.0;
    let right_bottom = if !right_beside_dock && right_w > 1.0 {
        LG_DOCK_BOTTOM + dock_h + viz_h + remote_h + 12.0
    } else {
        LG_MARGIN
    };

    let top_left = LG_MARGIN + sidebar_w + 12.0;
    let top_right = LG_MARGIN + win_controls_reserve;

    let dock_right_reserve = if right_beside_dock && right_w > 1.0 {
        LG_MARGIN + right_w + 14.0
    } else {
        LG_MARGIN
    };
    let dock_avail =
        (vw - dock_left_bound - dock_right_reserve).max(s(320.0).min(vw - dock_left_bound - LG_MARGIN));
    let dock_w = dock_avail.min(s(1020.0));
    let dock_left = dock_left_bound + (dock_avail - dock_w) * 0.5;

    let content_left_pad = LG_MARGIN + sidebar_w + 12.0;
    let content_right_pad = if right_w > 1.0 {
        LG_MARGIN + right_w + 12.0
    } else {
        LG_MARGIN
    };
    let top_scrim_h = top_inset + s(LG_CAPSULE_H) + 30.0;
    let content_top_pad = if hero_bleed { 0.0 } else { top_scrim_h };
    let bottom_scrim_h = LG_DOCK_BOTTOM + dock_h + viz_h + remote_h + 24.0;
    let content_bottom_pad = bottom_scrim_h;

    LiquidGlassGeometry {
        sidebar_collapsed,
        sidebar_w,
        right_w,
        right_beside_dock,
        top_left,
        top_right,
        dock_left,
        dock_w,
        right_bottom,
        content_left_pad,
        content_right_pad,
        content_top_pad,
        content_bottom_pad,
        top_scrim_h,
        bottom_scrim_h,
    }
}

/// Computes `(eff_vol_w, show_dj, show_viz)` for the Liquid Glass bottom dock's right zone
/// using a cumulative unscaled-dp width budget so controls never overflow or clip.
fn lg_right_dock_visibility(
    eff_dock_w: f32,
    eff_side_budget: f32,
    transport_btn_sz: f32,
    eff_gap: f32,
    dj_active: bool,
    viz_module_enabled: bool,
) -> (f32, bool, bool) {
    let compact = eff_dock_w < 780.0;
    let very_narrow = eff_dock_w < 640.0;
    let ultra_compact = eff_dock_w < 460.0;
    let eff_vol_w = if eff_side_budget < 180.0 {
        44.0
    } else if eff_side_budget < 190.0 {
        48.0
    } else if eff_side_budget < 260.0 {
        66.0
    } else {
        80.0
    };
    let mut used_eff_w = transport_btn_sz * 2.0 + eff_gap; // devices + mute
    if !ultra_compact {
        used_eff_w += (transport_btn_sz + eff_gap) * 2.0; // lyrics + queue
    }
    if !very_narrow {
        used_eff_w += eff_vol_w + eff_gap; // volume slider
    }
    let dj_est_eff_w = if compact { 30.0 } else { 52.0 };
    let viz_est_eff_w = transport_btn_sz;
    let mut show_dj = false;
    if dj_active && !very_narrow && used_eff_w + dj_est_eff_w + eff_gap <= eff_side_budget {
        used_eff_w += dj_est_eff_w + eff_gap;
        show_dj = true;
    }
    let show_viz = if viz_module_enabled
        && !very_narrow
        && used_eff_w + viz_est_eff_w + eff_gap <= eff_side_budget
    {
        used_eff_w += viz_est_eff_w + eff_gap;
        true
    } else {
        false
    };
    if !dj_active && !very_narrow && used_eff_w + dj_est_eff_w + eff_gap <= eff_side_budget {
        show_dj = true;
    }
    (eff_vol_w, show_dj, show_viz)
}

impl NoctuneApp {
    #[inline]
    pub(super) fn is_liquid_glass(&self) -> bool {
        self.layout_mode() == LayoutMode::LiquidGlass
    }

    #[inline]
    pub(super) fn glass_profile(&self, window: &Window) -> GlassMaterialProfile {
        if window.increased_contrast() || !window.supports_gpu_liquid_glass() {
            GlassMaterialProfile::Solid
        } else {
            GlassMaterialProfile::from(self.ui.settings.desktop_glass_material)
        }
    }

    #[inline]
    pub(super) fn glass_dark_mode(&self) -> bool {
        theme::is_dark_bg()
    }

    pub(super) fn liquid_glass_geometry(&self) -> LiquidGlassGeometry {
        let win_controls_reserve = if cfg!(windows) {
            self.lights_right_reserved()
        } else {
            0.0
        };
        let viz_open =
            self.ui.settings.modules.visualizer && self.visualizer_dock_open && !self.fullscreen;
        let remote_open = self.ui.connect.target.is_remote() && !self.fullscreen;
        let hero_bleed = matches!(
            self.page,
            Page::Home
                | Page::Wave
                | Page::Album(_)
                | Page::Artist(_)
                | Page::Playlist { .. }
                | Page::Profile
        );

        compute_liquid_glass_geometry(
            self.viewport_w,
            self.ui_scale,
            self.sidebar_width,
            self.right_panel_width,
            self.sidebar_collapse,
            theme::smoothstep(self.right_width_anim),
            self.top_inset(),
            win_controls_reserve,
            viz_open,
            remote_open,
            hero_bleed,
        )
    }

    pub(super) fn liquid_glass_canvas_alpha(&self, profile: GlassMaterialProfile) -> f32 {
        match profile {
            GlassMaterialProfile::Clear => 0.86,
            GlassMaterialProfile::Regular => 0.90,
            GlassMaterialProfile::Solid => 1.0,
        }
    }

    fn wrap_glass_overlay_inner<E: IntoElement>(
        &self,
        id: &'static str,
        radius_px: f32,
        max_h: Option<f32>,
        content: E,
    ) -> gpui::AnyElement {
        if self.is_liquid_glass() {
            glass_surface()
                .id(id)
                .profile(self.lg_view_glass_profile())
                .corner_radius(px(radius_px))
                .dark_mode(self.glass_dark_mode())
                .elevated(true)
                .overflow_hidden()
                .when_some(max_h, |d, mh| d.max_h(px(mh)))
                .child(content)
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }

    pub(super) fn wrap_glass_overlay<E: IntoElement>(
        &self,
        id: &'static str,
        radius_px: f32,
        content: E,
    ) -> gpui::AnyElement {
        self.wrap_glass_overlay_inner(id, radius_px, None, content)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn wrap_glass_overlay_at<E: IntoElement>(
        &self,
        id: &'static str,
        radius_px: f32,
        left_x: f32,
        top_y: f32,
        width: f32,
        max_h: Option<f32>,
        content: E,
    ) -> gpui::AnyElement {
        if self.is_liquid_glass() {
            let mut wrap = div()
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(width));
            if let Some(mh) = max_h {
                wrap = wrap.max_h(px(mh));
            }
            wrap.child(self.wrap_glass_overlay_inner(id, radius_px, max_h, content))
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }

    pub(super) fn wrap_glass_overlay_bottom<E: IntoElement>(
        &self,
        id: &'static str,
        radius_px: f32,
        rect: (f32, f32, f32, Option<f32>),
        content: E,
    ) -> gpui::AnyElement {
        if self.is_liquid_glass() {
            let (left_x, bottom_y, width, max_h) = rect;
            let mut wrap = div()
                .absolute()
                .left(px(left_x))
                .bottom(px(bottom_y))
                .w(px(width));
            if let Some(mh) = max_h {
                wrap = wrap.max_h(px(mh));
            }
            wrap.child(self.wrap_glass_overlay_inner(id, radius_px, max_h, content))
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }

    pub(super) fn render_liquid_glass_shell(
        &self,
        root_div: gpui::Div,
        center_body: gpui::AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let geom = self.liquid_glass_geometry();
        let profile = self.glass_profile(window);
        let dark = self.glass_dark_mode();
        let top_inset = self.top_inset();
        let tint = self.cur_header_tint;
        let canvas_alpha = self.liquid_glass_canvas_alpha(profile);

        let base_canvas = theme::with_alpha(theme::bg_outer(), canvas_alpha);
        let top_ambient = theme::with_alpha(tint, 0.28);
        let bottom_ambient = theme::with_alpha(
            self.current_ambient().unwrap_or(tint),
            0.22,
        );
        let mid_ambient = theme::with_alpha(theme::bg_outer(), 0.0);

        // Layer 0 — Calm content canvas spanning edge-to-edge underneath floating chrome.
        // Rich cover-derived top/bottom ambient washes feed real color into the multi-layer
        // refractive GPU glass islands, while lighter edge scrims keep artwork refraction alive.
        let canvas_layer = div()
            .relative()
            .size_full()
            .bg(base_canvas)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(460.0))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(top_ambient, 0.0),
                        linear_color_stop(mid_ambient, 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(280.0))
                    .bg(linear_gradient(
                        0.0,
                        linear_color_stop(bottom_ambient, 0.0),
                        linear_color_stop(mid_ambient, 1.0),
                    )),
            )
            .child(
                div()
                    .id("center_main_scroll")
                    .track_scroll(&self.center_scroll)
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .pt(px(geom.content_top_pad))
                            .pl(px(geom.content_left_pad))
                            .pr(px(geom.content_right_pad))
                            .pb(px(geom.content_bottom_pad))
                            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                                if this.center_scroll.on_wheel(ev) {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .opacity(self.page_opacity())
                            .relative()
                            .top(px(self.profile_enter_offset(cx.reduce_motion())))
                            .child(center_body),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(geom.top_scrim_h))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(theme::with_alpha(theme::bg_outer(), 0.24), 0.0),
                        linear_color_stop(rgba(0x00000000), 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(geom.bottom_scrim_h))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(rgba(0x00000000), 0.0),
                        linear_color_stop(theme::with_alpha(theme::bg_outer(), 0.26), 1.0),
                    )),
            );

        // Layer 1 — Floating Left Sidebar Glass Island
        let sidebar_island = self.render_lg_sidebar_island(&geom, profile, dark, top_inset, cx);

        // Layer 2 — Floating Top Navigation, Unified Search & Utility Glass Capsules
        let top_capsules = self.render_lg_top_capsules(&geom, profile, dark, top_inset, cx);

        // Layer 3 — Floating Bottom Now Playing Glass Dock (+ Visualizer Dock & Remote Banner)
        let bottom_dock = self.render_lg_bottom_dock(&geom, profile, dark, cx);

        // Layer 4 — Floating Slide-Over Right Glass Inspector
        let right_inspector = if self.right_open || self.right_width_anim > 0.01 {
            Some(self.render_lg_right_inspector(&geom, profile, dark, top_inset, cx))
        } else {
            None
        };

        let mut shell = root_div
            .relative()
            .size_full()
            .overflow_hidden()
            .child(canvas_layer)
            .child(sidebar_island);

        if !geom.sidebar_collapsed && self.sidebar_collapse == 0.0 {
            shell = shell.child(self.render_lg_left_resize_handle(&geom, top_inset, cx));
        }

        shell = shell.child(top_capsules);

        if let Some(inspector) = right_inspector {
            shell = shell
                .child(self.render_lg_right_resize_handle(&geom, top_inset, cx))
                .child(inspector);
        }

        shell = shell.child(bottom_dock);
        shell
    }

    fn render_lg_left_resize_handle(
        &self,
        geom: &LiquidGlassGeometry,
        top_inset: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dragging = self.dragging_resize.map(|d| d.edge) == Some(ResizeEdge::Left);
        div()
            .id("resize_left_handle")
            .absolute()
            .top(px(top_inset + LG_MARGIN + 18.0))
            .bottom(px(LG_MARGIN + 18.0))
            .left(px(LG_MARGIN + geom.sidebar_w - 3.0))
            .w(px(10.0))
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .group("rsz_l")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let scale = this.ui_scale.max(0.5);
                    let eff_w = this.liquid_glass_geometry().sidebar_w / scale;
                    this.dragging_resize = Some(ResizeDrag {
                        edge: ResizeEdge::Left,
                        start_x: f32::from(ev.position.x),
                        start_width: if eff_w.is_finite() {
                            eff_w
                        } else {
                            this.sidebar_width
                        },
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(2.5))
                    .h(if dragging { px(110.0) } else { px(44.0) })
                    .rounded_full()
                    .bg(if dragging {
                        theme::accent_gold()
                    } else {
                        rgba(0xffffff00).into()
                    })
                    .group_hover("rsz_l", |s| s.bg(rgba(0xffffff4c)).h(px(90.0))),
            )
    }

    fn render_lg_right_resize_handle(
        &self,
        geom: &LiquidGlassGeometry,
        top_inset: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dragging = self.dragging_resize.map(|d| d.edge) == Some(ResizeEdge::Right);
        let slide = theme::smoothstep(self.right_width_anim);
        div()
            .id("resize_right_handle")
            .absolute()
            .top(px(top_inset + LG_MARGIN + self.s(LG_CAPSULE_H) + 12.0 + 18.0))
            .bottom(px(geom.right_bottom + 18.0))
            .right(px(LG_MARGIN + geom.right_w - 3.0))
            .w(px(10.0 * slide))
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .group("rsz_r")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let scale = this.ui_scale.max(0.5);
                    let cur_slide = theme::smoothstep(this.right_width_anim);
                    let start_width = if cur_slide > 0.01 {
                        let eff_w = this.liquid_glass_geometry().right_w / (scale * cur_slide);
                        if eff_w.is_finite() {
                            eff_w
                        } else {
                            this.right_panel_width
                        }
                    } else {
                        this.right_panel_width
                    };
                    this.dragging_resize = Some(ResizeDrag {
                        edge: ResizeEdge::Right,
                        start_x: f32::from(ev.position.x),
                        start_width,
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(2.5))
                    .h(if dragging { px(110.0) } else { px(44.0) })
                    .rounded_full()
                    .bg(if dragging {
                        theme::accent_gold()
                    } else {
                        rgba(0xffffff00).into()
                    })
                    .group_hover("rsz_r", |s| s.bg(rgba(0xffffff4c)).h(px(90.0))),
            )
    }

    fn render_lg_sidebar_island(
        &self,
        geom: &LiquidGlassGeometry,
        profile: GlassMaterialProfile,
        dark: bool,
        top_inset: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let pad = 8.0;
        let inner_r = inner_radius(LG_ISLAND_RADIUS, pad);
        let collapsed = geom.sidebar_collapsed;
        let auto_compact =
            self.viewport_w.max(640.0) / self.ui_scale.max(0.5) < LG_COLLAPSE_BREAKPOINT_W;
        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let default_wave_playing = self.is_default_wave_active() && self.ui.is_playing;
        let accent = theme::accent_gold();
        let fg_secondary = glass_text_secondary();

        let nav_pill = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        target: Page,
                        active: bool,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .h(self.spx(38.0))
                .flex_shrink_0()
                .when(collapsed, |d| d.w(self.spx(46.0)).justify_center())
                .when(!collapsed, |d| d.w_full().px_3().gap_3())
                .rounded(px(inner_r))
                .cursor_pointer()
                .bg(if active {
                    theme::with_alpha(theme::white(), 0.14)
                } else {
                    rgba(0x00000000).into()
                })
                .hover(move |s| {
                    if active {
                        s.bg(theme::with_alpha(theme::white(), 0.18))
                    } else {
                        s.bg(rgba(0xffffff10))
                    }
                })
                .active(|s| s.opacity(0.76))
                .flex()
                .items_center()
                .on_click(cx.listener(move |this, _, window, cx| {
                    let is_search = target == Page::Search;
                    this.navigate(target.clone(), cx);
                    if is_search {
                        this.active_field = ActiveField::Search;
                        this.input_select_all = !this.search_query.is_empty();
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    }
                }))
                .child(icon(
                    ic,
                    self.s(18.0),
                    if active { accent } else { fg_secondary },
                ))
                .when(!collapsed, |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                theme::white()
                            } else {
                                fg_secondary
                            })
                            .child(label),
                    )
                })
        };

        let header_row = div()
            .w_full()
            .pt_1()
            .px(px(if collapsed { 0.0 } else { 6.0 }))
            .flex()
            .items_center()
            .when(collapsed, |d| d.justify_center())
            .when(!collapsed, |d| d.justify_between())
            .when(!collapsed, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(self.spx(26.0))
                                .rounded(px(8.0))
                                .bg(theme::with_alpha(accent, 0.22))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Note, self.s(13.5), accent)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("Noctune"),
                        ),
                )
            })
            .when(!auto_compact, |d| {
                d.child(
                    div()
                        .id("lg_sb_collapse_btn")
                        .size(self.spx(28.0))
                        .rounded_full()
                        .bg(rgba(0xffffff10))
                        .hover(|s| s.bg(rgba(0xffffff1e)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let eff_vw = this.viewport_w.max(640.0) / this.ui_scale.max(0.5);
                            if eff_vw >= LG_COLLAPSE_BREAKPOINT_W {
                                this.set_sidebar_collapsed(!this.sidebar_collapsed);
                                cx.notify();
                            }
                        }))
                        .child(icon(
                            if collapsed {
                                Icon::Forward
                            } else {
                                Icon::Back
                            },
                            self.s(13.0),
                            fg_secondary,
                        )),
                )
            })
            .when(auto_compact, |d| {
                d.child(
                    div()
                        .size(self.spx(28.0))
                        .rounded(self.spx(8.0))
                        .bg(theme::with_alpha(accent, 0.22))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Note, self.s(14.0), accent)),
                )
            });

        let wave_nav_row = if collapsed {
            div()
                .id("nav_wave")
                .w(self.spx(46.0))
                .h(self.spx(38.0))
                .flex_shrink_0()
                .rounded(px(inner_r))
                .cursor_pointer()
                .bg(if self.page == Page::Wave || self.ui.wave_active {
                    theme::with_alpha(accent, 0.16)
                } else {
                    rgba(0x00000000).into()
                })
                .hover(|s| s.bg(rgba(0xffffff12)))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                .child(if wave_playing {
                    eq_bars(true, accent, self.s(15.0)).into_any_element()
                } else {
                    icon(
                        Icon::Wave,
                        self.s(18.0),
                        if self.ui.wave_active || self.page == Page::Wave {
                            accent
                        } else {
                            fg_secondary
                        },
                    )
                    .into_any_element()
                })
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("nav_wave")
                        .flex_1()
                        .min_w_0()
                        .h(self.spx(38.0))
                        .px_3()
                        .rounded(px(inner_r))
                        .cursor_pointer()
                        .bg(if self.page == Page::Wave {
                            theme::with_alpha(theme::white(), 0.14)
                        } else {
                            rgba(0x00000000).into()
                        })
                        .hover(|s| s.bg(rgba(0xffffff10)))
                        .flex()
                        .items_center()
                        .gap_3()
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                        .child(if wave_playing {
                            div()
                                .w(self.spx(18.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(eq_bars(true, accent, self.s(15.0)))
                        } else {
                            div().flex_shrink_0().child(icon(
                                Icon::Wave,
                                self.s(18.0),
                                if self.ui.wave_active || self.page == Page::Wave {
                                    accent
                                } else {
                                    fg_secondary
                                },
                            ))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(if self.ui.wave_active || self.page == Page::Wave {
                                    theme::white()
                                } else {
                                    fg_secondary
                                })
                                .child(self.wave_label()),
                        ),
                )
                .child(
                    div()
                        .id("nav_wave_play")
                        .size(self.spx(28.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(accent)
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                        .child(icon(
                            if default_wave_playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            },
                            self.s(12.0),
                            theme::text_on_accent(),
                        )),
                )
                .into_any_element()
        };

        let in_collection = matches!(self.page, Page::Collection(_));
        let nav_col = div()
            .w_full()
            .flex()
            .flex_col()
            .when(collapsed, |d| d.items_center())
            .gap_0p5()
            .child(nav_pill(
                "nav_home",
                Icon::Home,
                "Главная",
                Page::Home,
                self.page == Page::Home,
                cx,
            ))
            .child(wave_nav_row)
            .child(nav_pill(
                "nav_ai_playlist",
                Icon::Sliders,
                "AI-плейлист",
                Page::AiPlaylist,
                self.page == Page::AiPlaylist,
                cx,
            ))
            .child(nav_pill(
                "nav_search",
                Icon::Search,
                "Поиск",
                Page::Search,
                self.page == Page::Search,
                cx,
            ))
            .child(nav_pill(
                "nav_collection",
                Icon::Library,
                "Коллекция",
                Page::Collection(CollectionTab::Likes),
                in_collection,
                cx,
            ))
            .child(nav_pill(
                "nav_modules",
                Icon::Star,
                "Модули",
                Page::Modules,
                self.page == Page::Modules,
                cx,
            ))
            .when(self.ui.settings.modules.listening_stats, |d| {
                d.child(nav_pill(
                    "nav_stats",
                    Icon::ChartBar,
                    "Статистика",
                    Page::Stats,
                    self.page == Page::Stats,
                    cx,
                ))
            })
            .child(nav_pill(
                "nav_eq",
                Icon::Eq,
                "EQ",
                Page::Eq,
                self.page == Page::Eq,
                cx,
            ));

        let lib_section: gpui::AnyElement = if collapsed {
            let likes_active = self.page == Page::Collection(CollectionTab::Likes);
            let off_active = self.page == Page::Collection(CollectionTab::Offline);
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(rgba(0xffffff12))
                .child(
                    div()
                        .id("lg_sb_col_likes")
                        .size(self.spx(42.0))
                        .flex_shrink_0()
                        .rounded(px(12.0))
                        .cursor_pointer()
                        .when(likes_active, |d| d.border_1().border_color(accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::Collection(CollectionTab::Likes), cx);
                        }))
                        .child(self.liked_gradient_cover(36.0, 9.0)),
                )
                .child(
                    div()
                        .id("lg_sb_col_off")
                        .size(self.spx(42.0))
                        .flex_shrink_0()
                        .rounded(px(12.0))
                        .bg(rgb(0x163826))
                        .when(off_active, |d| {
                            d.border_1().border_color(theme::badge_green())
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::Collection(CollectionTab::Offline), cx);
                        }))
                        .child(icon(Icon::Offline, self.s(18.0), theme::badge_green())),
                )
                .when(self.is_yt_ui_enabled(), |d| {
                    d.child(
                        div()
                            .id("lg_sb_col_yt_imp")
                            .size(self.spx(42.0))
                            .flex_shrink_0()
                            .rounded(px(12.0))
                            .bg(rgba(0xffffff10))
                            .hover(|s| s.bg(rgba(0xffffff1c)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_yt_playlist_import(cx);
                            }))
                            .child(icon(Icon::Link, self.s(17.0), theme::lg_danger_ink())),
                    )
                })
                .into_any_element()
        } else {
            self.render_lg_sidebar_library(geom, inner_r, cx)
                .into_any_element()
        };

        let inner = if collapsed {
            div()
                .id("lg_sidebar_inner")
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .p(px(pad))
                .flex()
                .flex_col()
                .gap_2p5()
                .child(header_row)
                .child(
                    div()
                        .id("lg_sidebar_collapsed_scroll")
                        .track_scroll(&self.sidebar_scroll)
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .min_h_full()
                                .pb_1()
                                .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                                    if this.sidebar_scroll.on_wheel(ev) {
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                }))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2p5()
                                .opacity(self.sidebar_content_alpha())
                                .child(nav_col.flex_shrink_0())
                                .child(lib_section),
                        ),
                )
        } else {
            div()
                .id("lg_sidebar_inner")
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .p(px(pad))
                .flex()
                .flex_col()
                .gap_2p5()
                .child(header_row)
                .child(nav_col.opacity(self.sidebar_content_alpha()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .opacity(self.sidebar_content_alpha())
                        .child(lib_section),
                )
        };

        div()
            .absolute()
            .top(px(top_inset + LG_MARGIN))
            .left(px(LG_MARGIN))
            .bottom(px(LG_MARGIN))
            .w(px(geom.sidebar_w))
            .child(
                glass_surface()
                    .id("lg_sidebar_glass")
                    .profile(profile)
                    .corner_radius(px(LG_ISLAND_RADIUS))
                    .dark_mode(dark)
                    .elevated(true)
                    .overflow_hidden()
                    .size_full()
                    .child(inner),
            )
            .when(self.snow_visible, |d| {
                d.child(crate::snow::render_snow_cap(
                    37,
                    8.5,
                    if collapsed {
                        10.0
                    } else {
                        LG_ISLAND_RADIUS * 0.65
                    },
                ))
            })
            .into_any_element()
    }

    fn render_lg_sidebar_library(
        &self,
        geom: &LiquidGlassGeometry,
        inner_r: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        let fg_secondary = glass_text_secondary();
        let row_r = inner_radius(inner_r, 2.0).max(10.0);
        let art_r = inner_radius(row_r, 2.0).max(8.0);
        let yt_enabled = self.is_yt_ui_enabled();

        let filter_pill = |id: &'static str, label: &'static str, f: SidebarFilter, cx: &mut Context<Self>| {
            let active = self.sidebar_filter == f;
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h(self.spx(24.0))
                .px_1p5()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(self.spx(11.0))
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if active {
                    theme::white()
                } else {
                    rgba(0x00000000).into()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    fg_secondary
                })
                .hover(move |s| {
                    if active {
                        s.bg(theme::white())
                    } else {
                        s.bg(rgba(0xffffff14)).text_color(theme::white())
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.sidebar_filter != f {
                        this.sidebar_filter = f;
                        this.sidebar_scroll.reset();
                    }
                    match f {
                        SidebarFilter::Albums => {
                            let albs = this.ui.liked_albums.clone();
                            for a in albs.iter().take(24) {
                                this.request_cover(a.cover_url(100));
                            }
                        }
                        SidebarFilter::Artists => {
                            let arts = this.ui.liked_artists.clone();
                            for a in arts.iter().take(24) {
                                this.request_cover(a.cover_url(100));
                            }
                        }
                        SidebarFilter::Playlists => {}
                    }
                    cx.notify();
                }))
                .child(div().min_w_0().truncate().child(label))
        };

        let mut lib_list = div()
            .w_full()
            .min_h_full()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if this.sidebar_scroll.on_wheel(ev) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_1()
            .pr_0p5();

        let likes_active = self.page == Page::Collection(CollectionTab::Likes);
        let off_active = self.page == Page::Collection(CollectionTab::Offline);

        lib_list = lib_list
            .child(
                div()
                    .id("lib_likes_row")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .p_1p5()
                    .rounded(px(row_r))
                    .cursor_pointer()
                    .when(likes_active, |d| d.bg(rgba(0xffffff1a)))
                    .hover(|s| s.bg(rgba(0xffffff10)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Collection(CollectionTab::Likes), cx);
                    }))
                    .child(self.liked_gradient_cover(42.0, art_r))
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
                                    .text_color(if likes_active {
                                        accent
                                    } else {
                                        theme::white()
                                    })
                                    .child("Мне нравится"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(self.spx(11.0))
                                    .text_color(fg_secondary)
                                    .child(format!("{} треков", self.ui.liked_tracks.len())),
                            ),
                    ),
            )
            .child(
                div()
                    .id("lib_offline_row")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .p_1p5()
                    .rounded(px(row_r))
                    .cursor_pointer()
                    .when(off_active, |d| d.bg(rgba(0xffffff1a)))
                    .hover(|s| s.bg(rgba(0xffffff10)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Collection(CollectionTab::Offline), cx);
                    }))
                    .child(
                        div()
                            .size(self.spx(42.0))
                            .flex_shrink_0()
                            .rounded(self.spx(art_r))
                            .bg(rgb(0x163826))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Offline, self.s(18.0), theme::badge_green())),
                    )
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
                                    .text_color(if off_active {
                                        theme::badge_green()
                                    } else {
                                        theme::white()
                                    })
                                    .child("Офлайн"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(self.spx(11.0))
                                    .text_color(fg_secondary)
                                    .child(format!("Скачано • {}", self.ui.offline_tracks.len())),
                            ),
                    ),
            );

        let pop_x = LG_MARGIN + geom.sidebar_w + 14.0;
        if matches!(
            self.sidebar_filter,
            SidebarFilter::Playlists | SidebarFilter::Albums
        ) && !self.ui.settings.folders.is_empty()
        {
            let valid_keys: std::collections::HashSet<String> = self
                .ui
                .playlists
                .iter()
                .map(|pl| playlist_key(pl.owner_uid(), pl.kind))
                .chain(self.ui.liked_albums.iter().map(|alb| album_key(&alb.id)))
                .collect();
            for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                let fid = folder.id.clone();
                let fid_click = fid.clone();
                let fid_rmb = fid.clone();
                let fid_drop = fid.clone();
                let fname = folder.name.clone();
                let fname_drop = fname.clone();
                let item_count = folder
                    .items
                    .iter()
                    .filter(|k| valid_keys.contains(k.as_str()))
                    .count();
                let is_open = self
                    .folder_popover
                    .as_ref()
                    .is_some_and(|p| p.folder_id == fid);

                lib_list = lib_list.child(
                    div()
                        .id(SharedString::from(format!("sb_folder_{fi}")))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .p_1p5()
                        .rounded(px(row_r))
                        .border_1()
                        .border_color(if is_open {
                            accent
                        } else {
                            rgba(0x00000000).into()
                        })
                        .bg(if is_open {
                            theme::with_alpha(accent, 0.14)
                        } else {
                            rgba(0x00000000).into()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff10)))
                        .drag_over::<DragLibraryItem>(|style, _, _, _| {
                            style
                                .bg(theme::with_alpha(theme::accent_gold(), 0.22))
                                .border_1()
                                .border_color(theme::accent_gold())
                        })
                        .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                            let key = dragged.key.clone();
                            let fid_m = fid_drop.clone();
                            this.core.mutate_settings(|s| {
                                s.move_item_to_folder(&key, &fid_m);
                            });
                            this.show_toast(format!(
                                "«{}» → папка «{}»",
                                dragged.title, fname_drop
                            ));
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                let already = this
                                    .folder_popover
                                    .as_ref()
                                    .is_some_and(|p| p.folder_id == fid_click);
                                this.close_all_popovers();
                                if !already {
                                    this.folder_scroll.reset();
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: pop_x,
                                        y: f32::from(ev.position.y) - 24.0,
                                    });
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_all_popovers();
                                this.folder_context_menu = Some(FolderContextMenu {
                                    folder_id: fid_rmb.clone(),
                                    x: f32::from(ev.position.x),
                                    y: f32::from(ev.position.y),
                                });
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .size(self.spx(42.0))
                                .flex_shrink_0()
                                .rounded(self.spx(art_r))
                                .bg(theme::with_alpha(accent, 0.14))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Folder, self.s(18.0), accent)),
                        )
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
                                        .text_color(if is_open { accent } else { theme::white() })
                                        .child(fname),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(self.spx(11.0))
                                        .text_color(fg_secondary)
                                        .child(format!("Папка • {item_count}")),
                                ),
                        )
                        .child(icon(Icon::Forward, self.s(12.0), fg_secondary)),
                );
            }
        }

        match self.sidebar_filter {
            SidebarFilter::Playlists => {
                let mut indices: Vec<usize> = self
                    .ui
                    .playlists
                    .iter()
                    .enumerate()
                    .filter(|(_, pl)| {
                        let k = playlist_key(pl.owner_uid(), pl.kind);
                        self.ui.settings.item_folder_id(&k).is_none()
                    })
                    .map(|(i, _)| i)
                    .collect();
                indices.sort_by_key(|&i| {
                    let pl = &self.ui.playlists[i];
                    let k = playlist_key(pl.owner_uid(), pl.kind);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                for i in indices {
                    let pl = &self.ui.playlists[i];
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let key = playlist_key(owner, kind);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &pl.title);
                    let subtitle = if owner == 0 && pl.track_count == 0 {
                        "YouTube Music".to_string()
                    } else {
                        format!("Плейлист • {}", pl.track_count)
                    };
                    let active = matches!(
                        self.page,
                        Page::Playlist { owner_uid, kind: k } if owner_uid == owner && k == kind
                    );
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = pl.title.clone();
                    let rmb_cover = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_pl_{i}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(row_r))
                            .cursor_pointer()
                            .when(active, |d| d.bg(rgba(0xffffff1a)))
                            .hover(|s| s.bg(rgba(0xffffff10)))
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<gpui::Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_all_popovers();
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
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: false,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(pl.cover_url(100), 42.0, art_r))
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
                                            .text_color(if active { accent } else { theme::white() })
                                            .child(display_title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(fg_secondary)
                                            .child(subtitle),
                                    ),
                            )
                            .when(pinned, |d| {
                                d.child(icon(Icon::Pin, self.s(12.0), accent))
                            }),
                    );
                }
            }
            SidebarFilter::Albums => {
                let mut indices: Vec<usize> = self
                    .ui
                    .liked_albums
                    .iter()
                    .enumerate()
                    .filter(|(_, alb)| {
                        let k = album_key(&alb.id);
                        self.ui.settings.item_folder_id(&k).is_none()
                    })
                    .map(|(i, _)| i)
                    .collect();
                indices.sort_by_key(|&i| {
                    let alb = &self.ui.liked_albums[i];
                    let k = album_key(&alb.id);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                for i in indices {
                    let alb = &self.ui.liked_albums[i];
                    let aid = alb.id.clone();
                    let key = album_key(&aid);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &alb.title);
                    let subtitle = alb.artist_names();
                    let active = matches!(&self.page, Page::Album(id) if id == &aid);
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = alb.title.clone();
                    let rmb_cover = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_alb_{i}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(row_r))
                            .cursor_pointer()
                            .when(active, |d| d.bg(rgba(0xffffff1a)))
                            .hover(|s| s.bg(rgba(0xffffff10)))
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<gpui::Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_all_popovers();
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(alb.cover_url(100), 42.0, art_r))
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
                                            .text_color(if active { accent } else { theme::white() })
                                            .child(display_title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(self.spx(11.0))
                                            .text_color(fg_secondary)
                                            .child(subtitle),
                                    ),
                            )
                            .when(pinned, |d| {
                                d.child(icon(Icon::Pin, self.s(12.0), accent))
                            }),
                    );
                }
            }
            SidebarFilter::Artists => {
                for (i, a) in self.ui.liked_artists.iter().enumerate() {
                    let aid = a.id.clone();
                    let active = matches!(&self.page, Page::Artist(id) if id == &aid);
                    let rmb_id = a.id.clone();
                    let rmb_name = a.name.clone();
                    let rmb_cov = a.cover_url(300);

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_art_{i}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(row_r))
                            .cursor_pointer()
                            .when(active, |d| d.bg(rgba(0xffffff1a)))
                            .hover(|s| s.bg(rgba(0xffffff10)))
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
                                this.close_all_popovers();
                                this.navigate(Page::Artist(aid.clone()), cx);
                            }))
                            .child(self.cover_img(a.cover_url(100), 42.0, 21.0))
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
                                            .text_color(if active { accent } else { theme::white() })
                                            .child(a.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(self.spx(11.0))
                                            .text_color(fg_secondary)
                                            .child("Исполнитель"),
                                    ),
                            ),
                    );
                }
            }
        }

        let lib_hdr = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .px_1p5()
            .child(
                div()
                    .id("lib_header_btn")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Collection(CollectionTab::Playlists), cx);
                    }))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(fg_secondary)
                            .child("МЕДИАТЕКА"),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .when(yt_enabled, |d| {
                        d.child(
                            div()
                                .id("btn_yt_import_sb")
                                .px_1p5()
                                .h(self.spx(22.0))
                                .rounded_full()
                                .bg(theme::with_alpha(theme::lg_danger_ink(), 0.20))
                                .hover(|s| s.bg(theme::with_alpha(theme::lg_danger_ink(), 0.32)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(self.spx(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_yt_playlist_import(cx);
                                }))
                                .child("+ YT"),
                        )
                    })
                    .child(
                        div()
                            .id("btn_new_folder")
                            .p_1()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff18)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_input_modal(
                                    InputModal::CreateFolder { initial_item: None },
                                    String::new(),
                                    window,
                                    cx,
                                );
                            }))
                            .child(icon(Icon::FolderPlus, self.s(14.0), fg_secondary)),
                    )
                    .child(
                        div()
                            .id("btn_new_pl")
                            .p_1()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff18)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.creating_playlist = !this.creating_playlist;
                                if this.creating_playlist {
                                    this.focus_handle.focus(window, cx);
                                    this.active_field = ActiveField::NewPlaylist;
                                } else {
                                    this.new_playlist_name.clear();
                                    if this.active_field == ActiveField::NewPlaylist {
                                        this.active_field = ActiveField::None;
                                        this.input_select_all = false;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icon(Icon::Plus, self.s(14.0), fg_secondary)),
                    ),
            );

        let filter_row = div()
            .w_full()
            .p(px(2.5))
            .rounded_full()
            .bg(rgba(0x00000038))
            .flex()
            .items_center()
            .gap_0p5()
            .child(filter_pill("sf_pl", "Плейлисты", SidebarFilter::Playlists, cx))
            .child(filter_pill("sf_alb", "Альбомы", SidebarFilter::Albums, cx))
            .child(filter_pill("sf_art", "Артисты", SidebarFilter::Artists, cx));

        let mut col = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .pt_2()
            .border_t_1()
            .border_color(rgba(0xffffff12))
            .flex()
            .flex_col()
            .gap_2()
            .child(lib_hdr)
            .child(filter_row);

        if self.creating_playlist {
            let can_create = !self.new_playlist_name.trim().is_empty();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().flex_1().min_w_0().child(self.render_input_box(
                        "new_pl_input",
                        ActiveField::NewPlaylist,
                        &self.new_playlist_name,
                        "Название плейлиста...",
                        cx,
                    )))
                    .child(
                        div()
                            .id("btn_new_pl_submit")
                            .flex_shrink_0()
                            .h(self.spx(34.0))
                            .px_2p5()
                            .rounded_full()
                            .bg(if can_create {
                                accent
                            } else {
                                theme::bg_chip()
                            })
                            .hover(move |s| {
                                if can_create {
                                    s.bg(theme::accent_gold_hover())
                                } else {
                                    s.bg(theme::bg_chip_hover())
                                }
                            })
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if can_create {
                                theme::text_on_accent()
                            } else {
                                fg_secondary
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let name = this.new_playlist_name.trim().to_string();
                                if name.is_empty() {
                                    this.focus_handle.focus(window, cx);
                                    this.active_field = ActiveField::NewPlaylist;
                                    this.show_toast("Введи название плейлиста");
                                    cx.notify();
                                    return;
                                }
                                this.creating_playlist = false;
                                this.new_playlist_name.clear();
                                this.active_field = ActiveField::None;
                                this.input_select_all = false;
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.create_playlist(name).await });
                                cx.notify();
                            }))
                            .child("+"),
                    ),
            );
        }

        col.child(
            div()
                .id("sidebar_lib_scroll")
                .track_scroll(&self.sidebar_scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(lib_list),
        )
    }

    fn render_lg_top_capsules(
        &self,
        geom: &LiquidGlassGeometry,
        profile: GlassMaterialProfile,
        dark: bool,
        top_inset: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let cap_h = self.spx(LG_CAPSULE_H);
        let btn_sz = self.spx(32.0);
        let accent = theme::accent_gold();
        let fg_secondary = glass_text_secondary();
        let disabled_arrow: gpui::Hsla = theme::with_alpha(rgb(0xe2e4ec).into(), 0.70);
        let avail_top_w = (self.viewport_w - geom.top_left - geom.top_right).max(320.0);
        let narrow = avail_top_w < self.s(660.0);
        let show_context_capsule = match self.page {
            Page::Collection(_) => avail_top_w >= self.s(1000.0),
            Page::Search => avail_top_w >= self.s(860.0),
            _ => false,
        };

        // 1. Left Navigation Capsule (symmetric concentric glass pill for Back / Forward)
        let cap_r = self.spx(LG_CAPSULE_RADIUS);
        let nav_group = div()
            .id("lg_top_nav_wrap")
            .h(cap_h)
            .rounded(cap_r)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex_shrink_0()
            .child(
                glass_surface()
                    .id("lg_top_nav_group")
                    .profile(profile)
                    .corner_radius(cap_r)
                    .dark_mode(dark)
                    .elevated(true)
                    .button(true)
                    .h(cap_h)
                    .px(self.spx(6.0))
                    .flex()
                    .items_center()
                    .gap(self.spx(4.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("nav_back")
                            .occlude()
                            .size(btn_sz)
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .when(!self.back_stack.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .active(|s| s.opacity(0.72))
                                    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                            })
                            .child(icon(
                                Icon::Back,
                                self.s(15.5),
                                if self.back_stack.is_empty() {
                                    disabled_arrow
                                } else {
                                    theme::white()
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("nav_forward")
                            .occlude()
                            .size(btn_sz)
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .when(!self.forward_stack.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .active(|s| s.opacity(0.72))
                                    .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
                            })
                            .child(icon(
                                Icon::Forward,
                                self.s(15.5),
                                if self.forward_stack.is_empty() {
                                    disabled_arrow
                                } else {
                                    theme::white()
                                },
                            )),
                    ),
            );

        // Optional contextual segmented page capsule (Collection / Search)
        let context_capsule = if show_context_capsule {
            match self.page {
                Page::Collection(active_tab) => {
                    let tabs = [
                        (CollectionTab::Likes, "Мне нравится"),
                        (CollectionTab::Playlists, "Плейлисты"),
                        (CollectionTab::Albums, "Альбомы"),
                        (CollectionTab::Artists, "Артисты"),
                        (CollectionTab::History, "История"),
                        (CollectionTab::Offline, "Офлайн"),
                    ];
                    let mut seg = div()
                        .id("lg_ctx_col_inner")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .flex()
                        .items_center()
                        .gap_0p5();
                    for (idx, (tab, lbl)) in tabs.into_iter().enumerate() {
                        let is_a = active_tab == tab;
                        seg = seg.child(
                            div()
                                .id(SharedString::from(format!("lg_ctx_col_{idx}")))
                                .h(btn_sz)
                                .px_2p5()
                                .rounded_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_xs()
                                .font_weight(if is_a {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .bg(if is_a {
                                    theme::white()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_color(if is_a {
                                    theme::text_dark()
                                } else {
                                    fg_secondary
                                })
                                .hover(move |s| {
                                    if is_a {
                                        s.bg(theme::white())
                                    } else {
                                        s.bg(rgba(0xffffff14)).text_color(theme::white())
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(Page::Collection(tab), cx);
                                }))
                                .child(lbl),
                        );
                    }
                    Some(
                        glass_surface()
                            .id("lg_ctx_capsule")
                            .profile(profile)
                            .corner_radius(cap_r)
                            .dark_mode(dark)
                            .elevated(true)
                            .h(cap_h)
                            .px(self.spx(6.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .child(seg),
                    )
                }
                Page::Search => {
                    let tabs = [
                        SearchTab::All,
                        SearchTab::Tracks,
                        SearchTab::Artists,
                        SearchTab::Albums,
                        SearchTab::Playlists,
                    ];
                    let mut seg = div()
                        .id("lg_ctx_search_inner")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .flex()
                        .items_center()
                        .gap_0p5();
                    for tab in tabs {
                        let is_a = self.search_tab == tab;
                        seg = seg.child(
                            div()
                                .id(SharedString::from(format!("lg_ctx_s_{}", tab.api_type())))
                                .h(btn_sz)
                                .px_2p5()
                                .rounded_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_xs()
                                .font_weight(if is_a {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .bg(if is_a {
                                    theme::white()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_color(if is_a {
                                    theme::text_dark()
                                } else {
                                    fg_secondary
                                })
                                .hover(move |s| {
                                    if is_a {
                                        s.bg(theme::white())
                                    } else {
                                        s.bg(rgba(0xffffff14)).text_color(theme::white())
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.search_tab != tab {
                                        this.page_anim = 0.0;
                                        this.center_scroll.reset();
                                        this.search_tab = tab;
                                    }
                                    this.submit_search(cx);
                                }))
                                .child(tab.label()),
                        );
                    }
                    Some(
                        glass_surface()
                            .id("lg_ctx_capsule")
                            .profile(profile)
                            .corner_radius(cap_r)
                            .dark_mode(dark)
                            .elevated(true)
                            .h(cap_h)
                            .px(self.spx(6.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .child(seg),
                    )
                }
                _ => None,
            }
        } else {
            None
        };

        // 2. Center Unified YM + YT Search Glass Pill (zero nested glass inside!)
        let search_focused = self.active_field == ActiveField::Search;
        let search_empty = self.search_query.is_empty();
        let search_sel_all = search_focused && self.input_select_all && !search_empty;
        let search_placeholder = self.search_placeholder();
        let search_display: SharedString = if search_empty {
            if search_focused {
                format!("| {search_placeholder}").into()
            } else {
                search_placeholder.into()
            }
        } else if search_focused {
            format!("{}|", self.search_query).into()
        } else {
            self.search_query.clone().into()
        };

        let search_min_w = self.s(160.0).min((avail_top_w * 0.30).max(96.0));
        let search_capsule = div()
            .relative()
            .flex_1()
            .min_w(px(search_min_w))
            .max_w(self.spx(440.0))
            .h(cap_h)
            .child(
                glass_surface()
                    .id("lg_top_search_glass")
                    .profile(profile)
                    .corner_radius(cap_r)
                    .dark_mode(dark)
                    .elevated(true)
                    .overflow_hidden()
                    .when(search_focused, |d| d.border_1().border_color(accent))
                    .size_full()
                    .px(self.spx(8.0))
                    .child(
                        div()
                            .id("top_search")
                    .size_full()
                    .occlude()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1p5()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.focus_handle.focus(window, cx);
                            this.active_field = ActiveField::Search;
                            this.input_select_all = false;
                            cx.notify();
                        }),
                    )
                    .child(icon(
                        Icon::Search,
                        self.s(15.0),
                        if search_focused { accent } else { fg_secondary },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .when(search_focused && !search_empty, |d| d.justify_end())
                            .child(
                                div()
                                    .when(!search_focused, |d| d.w_full().truncate())
                                    .when(search_focused, |d| d.flex_shrink_0().mr_auto())
                                    .whitespace_nowrap()
                                    .text_sm()
                                    .when(search_sel_all, |d| {
                                        d.px_1()
                                            .rounded(px(4.0))
                                            .bg(theme::with_alpha(accent, 0.28))
                                    })
                                    .text_color(if search_empty {
                                        fg_secondary
                                    } else {
                                        theme::white()
                                    })
                                    .child(search_display),
                            ),
                    )
                    .when(!search_empty, |d| {
                        d.child(
                            div()
                                .id("top_search_clear")
                                .p_1()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffffff1a)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.clear_search(cx);
                                }))
                                .child(icon(Icon::Close, self.s(12.5), fg_secondary)),
                        )
                    })
                    .when(self.ui.settings.modules.power_bar && !narrow, |d| {
                        d.child(
                            div()
                                .id("lg_top_power_bar_btn")
                                .h(self.spx(24.0))
                                .px_2()
                                .rounded_full()
                                .bg(rgba(0xffffff14))
                                .hover(|s| s.bg(rgba(0xffffff24)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_size(self.spx(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg_secondary)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.focus_handle.focus(window, cx);
                                    this.power_bar_open = true;
                                    this.power_bar_query.clear();
                                    this.power_bar_selected = 0;
                                    this.power_bar_scroll.scroll_to_item(0);
                                    this.close_all_popovers();
                                    this.active_field = ActiveField::PowerBar;
                                    this.input_select_all = false;
                                    cx.notify();
                                }))
                                .child(if cfg!(target_os = "macos") {
                                    "⌘K"
                                } else {
                                    "Ctrl+K"
                                }),
                        )
                    }),
            ),
            )
            .when(self.snow_visible, |d| {
                d.child(crate::snow::render_snow_cap(11, 6.5, 14.0))
            });

        // 3. Right Action & Account Glass Capsule
        let login = self.active_profile_display_label();
        let profile_active = self.page == Page::Profile;
        let settings_active = self.settings_open;
        let jam_active = self.ui.jam.role != noctune_core::jam::JamRole::Off;
        let yt_enabled = self.is_yt_ui_enabled();
        let yt_status_pill = if yt_enabled {
            yt_transport_pill_spec(&self.ui.yt_transport_status, accent)
        } else {
            None
        };

        let right_capsule = glass_surface()
            .id("lg_top_right_glass")
            .profile(profile)
            .corner_radius(cap_r)
            .dark_mode(dark)
            .elevated(true)
            .h(cap_h)
            .px(self.spx(6.0))
            .flex_shrink_0()
            .child(
                div()
                    .id("lg_top_right_inner")
                    .h_full()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(self.release_bell(cx))
                    .when(jam_active, |d| {
                        let role = self.ui.jam.role;
                        let peers = self.ui.jam.peer_count;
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
                        let jam_lbl = if peers > 0 {
                            format!("Jam · {peers}")
                        } else {
                            "Jam".to_string()
                        };
                        d.child(
                            div()
                                .id("lg_top_jam_pill")
                                .h(btn_sz)
                                .px_2p5()
                                .rounded_full()
                                .bg(theme::with_alpha(jam_col, 0.18))
                                .hover(move |s| s.bg(theme::with_alpha(jam_col, 0.28)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(jam_col)
                                .whitespace_nowrap()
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
                                .child(icon(Icon::Link, self.s(12.0), jam_col))
                                .when(!narrow, |r| r.child(jam_lbl)),
                        )
                    })
                    .when_some(yt_status_pill, |d, (yt_tint, yt_badge_lbl)| {
                        let yt_bg = theme::with_alpha(yt_tint, 0.16);
                        let yt_hover = theme::with_alpha(yt_tint, 0.26);
                        let yt_border = theme::with_alpha(yt_tint, 0.34);
                        d.child(
                            div()
                                .id("lg_top_yt_status")
                                .h(self.spx(28.0))
                                .px_2p5()
                                .rounded_full()
                                .bg(yt_bg)
                                .border_1()
                                .border_color(yt_border)
                                .hover(move |s| s.bg(yt_hover))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Settings, cx);
                                }))
                                .child(div().size(px(6.5)).rounded_full().bg(yt_tint))
                                .when(!narrow, |r| {
                                    r.child(
                                        div()
                                            .text_size(self.spx(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                            .child(yt_badge_lbl),
                                    )
                                }),
                        )
                    })
                    .child(
                        div()
                            .id("top_profile_btn")
                            .h(btn_sz)
                            .pl(px(4.0))
                            .pr(px(if narrow { 6.0 } else { 10.0 }))
                            .rounded_full()
                            .bg(if profile_active {
                                theme::with_alpha(accent, 0.22)
                            } else {
                                rgba(0xffffff10).into()
                            })
                            .hover(|s| s.bg(rgba(0xffffff20)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Profile, cx);
                            }))
                            .child(self.user_avatar_el(24.0))
                            .when(!narrow, |d| {
                                d.child(
                                    div()
                                        .max_w(self.spx(110.0))
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if profile_active {
                                            accent
                                        } else {
                                            theme::white()
                                        })
                                        .child(login),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("top_settings_btn")
                            .size(btn_sz)
                            .rounded_full()
                            .bg(if settings_active {
                                theme::with_alpha(accent, 0.22)
                            } else {
                                rgba(0xffffff10).into()
                            })
                            .hover(|s| s.bg(rgba(0xffffff20)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .relative()
                            .child(self.settings_anchor_marker())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Settings, cx);
                            }))
                            .child(icon(
                                Icon::Settings,
                                self.s(15.0),
                                if settings_active {
                                    accent
                                } else {
                                    fg_secondary
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("top_toggle_dock")
                            .size(btn_sz)
                            .rounded_full()
                            .bg(if self.right_open {
                                theme::with_alpha(accent, 0.22)
                            } else {
                                rgba(0xffffff10).into()
                            })
                            .hover(|s| s.bg(rgba(0xffffff20)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.right_open = !this.right_open;
                                cx.notify();
                            }))
                            .child(icon(
                                Icon::PanelRight,
                                self.s(15.0),
                                if self.right_open { accent } else { fg_secondary },
                            )),
                    ),
            );

        let mut row = div()
            .absolute()
            .top(px(top_inset + LG_MARGIN))
            .left(px(geom.top_left))
            .right(px(geom.top_right))
            .h(cap_h)
            .flex()
            .items_center()
            .justify_between()
            .gap_2p5()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(nav_group)
                    .when_some(context_capsule, |d, cap| d.child(cap)),
            )
            .child(search_capsule)
            .child(right_capsule);

        if cfg!(windows) {
            row = row.window_control_area(gpui::WindowControlArea::Drag);
        }
        row.into_any_element()
    }

    fn render_lg_bottom_dock(
        &self,
        geom: &LiquidGlassGeometry,
        profile: GlassMaterialProfile,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cur = self.ui.current_track.as_ref();
        let has_track = cur.is_some();
        let dock_h = self.spx(LG_DOCK_H);
        let scale = self.ui_scale.max(0.5);
        let eff_dock_w = geom.dock_w / scale;
        let compact = eff_dock_w < 780.0;
        let very_narrow = eff_dock_w < 640.0;
        let ultra_compact = eff_dock_w < 460.0;
        let art_sz = if very_narrow { 40.0 } else { 48.0 };
        let art_r = inner_radius(LG_DOCK_RADIUS, if very_narrow { 11.0 } else { 13.0 });
        let accent = theme::accent_gold();
        let accent2 = theme::accent_secondary();
        let fg_secondary = glass_text_secondary();
        let tnum = tabular_nums();

        let eff_center_w = if ultra_compact {
            (eff_dock_w * 0.40).clamp(146.0, 200.0)
        } else if very_narrow {
            (eff_dock_w * 0.36).clamp(184.0, 250.0)
        } else {
            (eff_dock_w * 0.37).clamp(228.0, 372.0)
        };
        let center_w = self.s(eff_center_w).min(geom.dock_w * 0.43);
        let eff_inner_chrome = if very_narrow {
            10.0 * 2.0 + 8.0 * 2.0
        } else {
            14.0 * 2.0 + 12.0 * 2.0
        };
        let eff_side_budget = ((eff_dock_w - eff_center_w - eff_inner_chrome) * 0.5).max(80.0);

        let ambient_overlay = self
            .current_ambient()
            .map(|c| theme::with_alpha(c, 0.11));

        let dj_next = if self.ui.dj_mixing {
            self.ui
                .dj_next_track
                .as_ref()
                .or_else(|| self.ui.queue.get(self.ui.queue_index + 1))
        } else {
            None
        };

        let left_track_block = if let (Some(tr_a), Some(tr_b)) = (cur, dj_next) {
            let p = self.dj_mix_visual_prog.clamp(0.0, 1.0);
            let pe = theme::ease_in_out_cubic(p);
            let op_a = (1.0 - 0.30 * pe).clamp(0.70, 1.0);
            let op_b = (0.70 + 0.30 * pe).clamp(0.70, 1.0);
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .px_2()
                .py_1()
                .rounded(px(14.0))
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(theme::with_alpha(accent, 0.14), 0.0),
                    linear_color_stop(theme::with_alpha(accent2, 0.16), 1.0),
                ))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("lg_pb_dj_cov")
                        .flex_shrink_0()
                        .opacity(op_a)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fullscreen = !this.fullscreen;
                            if this.fullscreen {
                                this.ensure_lyrics_for_current();
                            }
                            cx.notify();
                        }))
                        .child(self.cover_img(tr_a.cover_url(100), 38.0, 9.0)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .opacity(op_a)
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::white())
                        .child(tr_a.display_title()),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(accent)
                        .child("›"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .opacity(op_b)
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::white())
                        .child(tr_b.display_title()),
                )
                .into_any_element()
        } else if let Some(tr) = cur {
            let first_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let first_art = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let origin_pill = self.track_origin_badge(tr, Some(tr.id.as_str()));
            let extra_badge = self
                .ui
                .current_track_uncensor_badge
                .clone()
                .filter(|b| {
                    !b.is_empty()
                        && !matches!(
                            b.as_str(),
                            "YT" | "ТОЛЬКО YT" | "YT FALLBACK" | "ЯМ → YT" | "YT UNCUT" | "ЯМ · UNCUT"
                        )
                });
            let liked = self.ui.liked_ids.contains(&tr.id);
            let disliked = self.ui.disliked_ids.contains(&tr.id);
            let tr_like = tr.clone();
            let tr_dis = tr.clone();

            // Always keep technical badges (`[FLAC]`, `[UNCENSOR]`, `[YT]`, `[LOCAL]`) on the
            // artist row so the track title always gets full clean width and never truncates
            // short titles like "во снах" into "во...".
            let artist_origin_pill = origin_pill;

            let metadata = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2p5()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_current_track_menu(ev.position, cx);
                    }),
                )
                .child(
                    div()
                        .id("lg_pb_cover")
                        .group("lg_cov_grp")
                        .relative()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fullscreen = !this.fullscreen;
                            if this.fullscreen {
                                this.ensure_lyrics_for_current();
                            }
                            cx.notify();
                        }))
                        .child(self.cover_img(tr.cover_url(100), art_sz, art_r))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(self.spx(art_r))
                                .bg(rgba(0x00000072))
                                .opacity(0.0)
                                .group_hover("lg_cov_grp", |s| s.opacity(1.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Fullscreen, self.s(15.0), theme::white())),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(1.5))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .child(
                                    div()
                                        .id("lg_pb_title")
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .when_some(first_alb, |d, aid| {
                                            d.cursor_pointer()
                                                .hover(|s| s.underline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.fullscreen = false;
                                                    this.navigate(Page::Album(aid.clone()), cx);
                                                }))
                                        })
                                        .child(tr.display_title()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .id("lg_pb_artist")
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(fg_secondary)
                                        .when_some(first_art, |d, aid| {
                                            d.cursor_pointer()
                                                .hover(|s| s.text_color(theme::white()).underline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.fullscreen = false;
                                                    this.navigate(Page::Artist(aid.clone()), cx);
                                                }))
                                        })
                                        .child(tr.artist_names()),
                                )
                                .when_some(artist_origin_pill, |d, (lbl, is_yt)| {
                                    d.child(self.render_source_pill(lbl, is_yt, lbl == "FLAC"))
                                })
                                .when_some(extra_badge, |d, badge| {
                                    let is_local = badge.eq_ignore_ascii_case("LOCAL");
                                    d.child(self.render_source_pill(badge, false, is_local))
                                }),
                        ),
                );
            div().flex_1().min_w_0().flex().items_center().gap_2p5()
                .child(self.track_slide(metadata, art_sz, art_r))
                .when(!very_narrow, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("lg_pb_like")
                                    .size(self.spx(26.0))
                                    .rounded_full()
                                    .bg(if liked {
                                        theme::with_alpha(theme::lg_heart_ink(), 0.20)
                                    } else {
                                        rgba(0xffffff10).into()
                                    })
                                    .hover(|s| s.bg(rgba(0xffffff1e)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        let c = this.core.clone();
                                        let t = tr_like.clone();
                                        this.rt.spawn(async move { c.toggle_like_track(t).await });
                                    }))
                                    .child(icon(
                                        if liked {
                                            Icon::HeartFilled
                                        } else {
                                            Icon::HeartOutline
                                        },
                                        self.s(13.5),
                                        if liked {
                                            theme::lg_heart_ink()
                                        } else {
                                            fg_secondary
                                        },
                                    )),
                            )
                            .when(!compact, |r| {
                                r.child(
                                    div()
                                        .id("lg_pb_dislike")
                                        .size(self.spx(26.0))
                                        .rounded_full()
                                        .bg(if disliked {
                                            theme::with_alpha(theme::lg_danger_ink(), 0.20)
                                        } else {
                                            rgba(0xffffff10).into()
                                        })
                                        .hover(|s| s.bg(theme::with_alpha(theme::lg_danger_ink(), 0.22)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            let c = this.core.clone();
                                            let t = tr_dis.clone();
                                            this.rt.spawn(async move { c.dislike_track(t).await });
                                        }))
                                        .child(icon(
                                            Icon::Dislike,
                                            self.s(13.0),
                                            if disliked {
                                                theme::lg_danger_ink()
                                            } else {
                                                fg_secondary
                                            },
                                        )),
                                )
                            })
                            .when(self.ui.settings.modules.bookmarks_enabled && !compact, |r| {
                                r.child(
                                    div()
                                        .id("lg_pb_bookmark")
                                        .size(self.spx(26.0))
                                        .rounded_full()
                                        .bg(rgba(0xffffff10))
                                        .hover(|s| s.bg(rgba(0xffffff1e)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_input_modal(
                                                InputModal::AddBookmark,
                                                String::new(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(Icon::Bookmark, self.s(13.0), fg_secondary)),
                                )
                            }),
                    )
                })
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2p5()
                .child(self.cover_img(None, art_sz, art_r))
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
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child("Ничего не играет"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(fg_secondary)
                                .child(format!("Включи трек или {}", self.wave_label_acc())),
                        ),
                )
                .into_any_element()
        };

        // Center Zone: Transport + 60-360Hz live seekbar + tabular timestamps + A-B loop + DJ mix bar
        let dur = self.ui.duration_secs.max(0.001);
        let prog = (self.live_pos_secs / dur) as f32;
        let repeat_ic = match self.ui.repeat {
            RepeatMode::Track => Icon::RepeatOne,
            _ => Icon::Repeat,
        };
        let ab_enabled = self.ui.settings.modules.ab_loop && !very_narrow;
        let (ab_label, ab_active, ab_pending) = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(_), Some(_)) => ("A↔B", true, false),
            (Some(_), None) => ("A…", false, true),
            _ => ("A–B", false, false),
        };
        let transport_btn_sz = if very_narrow { 24.0 } else { 28.0 };
        let play_btn_sz = if very_narrow { 34.0 } else { 38.0 };
        let show_shuf_rep = !ultra_compact;
        let icon_pill = |id: &'static str, ic: Icon, ic_sz: f32, col: gpui::Hsla| {
            div()
                .id(id)
                .size(self.spx(transport_btn_sz))
                .rounded_full()
                .hover(|s| s.bg(rgba(0xffffff18)))
                .active(|s| s.opacity(0.72))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(ic, self.s(ic_sz), col))
        };

        let seek_row = if self.ui.dj_mixing {
            let p = self.dj_mix_visual_prog.clamp(0.0, 1.0);
            let pct = (p * 100.0).round() as u32;
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded_full()
                        .bg(theme::with_alpha(accent, 0.22))
                        .text_size(self.spx(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(accent)
                        .child("AI DJ"),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(5.0))
                        .rounded_full()
                        .bg(rgba(0xffffff22))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(p.clamp(0.02, 1.0)))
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
                        .font_features(tnum.clone())
                        .text_size(self.spx(10.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(accent)
                        .child(format!("{pct}%")),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .items_center()
                .when(very_narrow, |d| d.gap_1p5())
                .when(!very_narrow, |d| d.gap_2())
                .when(!ultra_compact, |d| {
                    d.child(
                        div()
                            .w(self.spx(if very_narrow { 32.0 } else { 38.0 }))
                            .flex_shrink_0()
                            .text_right()
                            .font_features(tnum.clone())
                            .text_size(self.spx(11.0))
                            .text_color(fg_secondary)
                            .child(format_mmss(self.live_pos_secs)),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w(self.spx(if very_narrow { 44.0 } else { 60.0 }))
                        .flex()
                        .items_center()
                        .child(bar_slider(
                            "lg_seek_bar",
                            prog,
                            14.0,
                            theme::white(),
                            rgba(0xffffff2c).into(),
                            None,
                            cx.listener(move |this, &ratio: &f32, _, cx| {
                                let target = ratio as f64 * this.ui.duration_secs;
                                this.ui.position_secs = target;
                                this.live_pos_secs = target;
                                this.lyrics_user_cooldown = 0.0;
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.seek_secs(target).await });
                                cx.notify();
                            }),
                        ))
                        .when(
                            ab_enabled && self.ui.duration_secs > 0.0 && self.ui.ab_loop_a.is_some(),
                            |wrap| {
                                let a = self.ui.ab_loop_a.unwrap_or(0.0);
                                let a_frac = (a / self.ui.duration_secs).clamp(0.0, 1.0) as f32;
                                if let Some(b) = self.ui.ab_loop_b {
                                    let b_frac = (b / self.ui.duration_secs).clamp(0.0, 1.0) as f32;
                                    let lo = a_frac.min(b_frac);
                                    let hi = a_frac.max(b_frac);
                                    let span = (hi - lo).max(0.008);
                                    wrap.child(
                                        div()
                                            .absolute()
                                            .top(px(5.0))
                                            .left(relative(lo))
                                            .w(relative(span))
                                            .h(px(4.0))
                                            .rounded_full()
                                            .bg(theme::with_alpha(accent, 0.36)),
                                    )
                                } else {
                                    wrap.child(
                                        div()
                                            .absolute()
                                            .top(px(2.0))
                                            .left(relative(a_frac))
                                            .w(px(2.0))
                                            .h(px(10.0))
                                            .rounded_full()
                                            .bg(accent),
                                    )
                                }
                            },
                        ),
                )
                .when(!ultra_compact, |d| {
                    d.child(
                        div()
                            .w(self.spx(if very_narrow { 32.0 } else { 38.0 }))
                            .flex_shrink_0()
                            .font_features(tnum)
                            .text_size(self.spx(11.0))
                            .text_color(fg_secondary)
                            .child(format_mmss(self.ui.duration_secs)),
                    )
                })
                .into_any_element()
        };

        let center_zone = div()
            .w(px(center_w))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(very_narrow, |d| d.gap_1())
                    .when(!very_narrow, |d| d.gap_2())
                    .when(show_shuf_rep, |d| {
                        d.child(
                            div()
                                .id("lg_pb_shuf")
                                .h(self.spx(transport_btn_sz))
                                .min_w(self.spx(transport_btn_sz))
                                .px_1()
                                .rounded_full()
                                .when(self.ui.smart_shuffle, |d| {
                                    d.bg(theme::with_alpha(accent2, 0.16))
                                })
                                .hover(|s| s.bg(rgba(0xffffff18)))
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
                                    self.s(if very_narrow { 13.5 } else { 15.0 }),
                                    if self.ui.smart_shuffle {
                                        accent2
                                    } else if self.ui.shuffle {
                                        accent
                                    } else {
                                        fg_secondary
                                    },
                                )),
                        )
                    })
                    .child(
                        icon_pill(
                            "lg_pb_prev",
                            Icon::Prev,
                            if very_narrow { 14.5 } else { 16.0 },
                            theme::white(),
                        )
                        .on_click(cx.listener(|this, _, _, _| {
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.prev_track().await });
                        })),
                    )
                    .child(
                        div()
                            .id("lg_pb_play")
                            .size(self.spx(play_btn_sz))
                            .rounded_full()
                            .bg(theme::white())
                            .hover(|s| s.bg(rgb(0xeaeaea)))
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
                                self.s(if very_narrow { 14.5 } else { 16.0 }),
                                theme::text_dark(),
                            )),
                    )
                    .child(
                        icon_pill(
                            "lg_pb_next",
                            Icon::Next,
                            if very_narrow { 14.5 } else { 16.0 },
                            theme::white(),
                        )
                        .on_click(cx.listener(|this, _, _, _| {
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.next_track().await });
                        })),
                    )
                    .when(show_shuf_rep, |d| {
                        d.child(
                            icon_pill(
                                "lg_pb_rep",
                                repeat_ic,
                                if very_narrow { 13.5 } else { 15.0 },
                                if self.ui.repeat != RepeatMode::None {
                                    accent
                                } else {
                                    fg_secondary
                                },
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = this.ui.repeat.cycle();
                                this.core.set_repeat(next);
                                this.ui.repeat = next;
                                cx.notify();
                            })),
                        )
                    })
                    .when(ab_enabled, |d| {
                        d.child(
                            div()
                                .id("lg_pb_ab")
                                .h(self.spx(22.0))
                                .px_1p5()
                                .rounded_full()
                                .bg(if ab_active || ab_pending {
                                    theme::with_alpha(accent, 0.20)
                                } else {
                                    rgba(0xffffff10).into()
                                })
                                .hover(|s| s.bg(rgba(0xffffff1e)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_size(self.spx(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(if ab_active || ab_pending {
                                    accent
                                } else {
                                    fg_secondary
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.core.cycle_ab_loop();
                                    let snap = this.core.state.read();
                                    this.ui.ab_loop_a = snap.ab_loop_a;
                                    this.ui.ab_loop_b = snap.ab_loop_b;
                                    drop(snap);
                                    cx.notify();
                                }))
                                .child(ab_label),
                        )
                    }),
            )
            .child(seek_row);

        // Right Zone: DJ / Visualizer / Lyrics / Queue / Connect / Volume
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
        let eff_gap = if very_narrow { 2.0 } else { 4.0 };
        let dj_on = self.ui.dj_enabled;
        let (eff_vol_w, show_dj, show_viz) = lg_right_dock_visibility(
            eff_dock_w,
            eff_side_budget,
            transport_btn_sz,
            eff_gap,
            dj_on || self.ui.dj_mixing,
            self.ui.settings.modules.visualizer,
        );
        let vol_w = self.s(eff_vol_w);
        let toggle_inspector_tab = |tab: RightTab, this: &mut Self, cx: &mut Context<Self>| {
            if this.right_open && this.right_tab == tab {
                this.right_open = false;
                cx.notify();
            } else {
                this.right_open = true;
                if tab == RightTab::Lyrics {
                    this.ensure_lyrics_for_current();
                }
                this.switch_right_tab(tab, cx);
            }
        };

        let right_zone = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_end()
            .gap(self.spx(eff_gap))
            .when(show_dj, |d| {
                d.child(
                    div()
                        .id("lg_pb_dj")
                        .h(self.spx(26.0))
                        .flex_shrink_0()
                        .px(self.spx(8.0))
                        .rounded_full()
                        .bg(if self.ui.dj_mixing {
                            accent
                        } else if dj_on {
                            theme::with_alpha(accent, 0.20)
                        } else {
                            rgba(0xffffff10).into()
                        })
                        .hover(|s| s.bg(rgba(0xffffff20)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(self.spx(4.0))
                        .text_size(self.spx(10.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if self.ui.dj_mixing {
                            theme::text_on_accent()
                        } else if dj_on {
                            accent
                        } else {
                            fg_secondary
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.dj_enabled;
                            this.ui.dj_enabled = next;
                            let c = this.core.clone();
                            let st = this.ui.dj_style;
                            let sm = this.ui.dj_set_mode;
                            let sc = this.ui.dj_transition_secs;
                            let bm = this.ui.dj_beatmatch;
                            if next {
                                this.right_open = true;
                                this.switch_right_tab(RightTab::Queue, cx);
                            }
                            this.rt.spawn(async move {
                                c.set_dj_config(next, st, sm, sc, bm).await;
                            });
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
                            if self.ui.dj_mixing {
                                theme::text_on_accent()
                            } else if dj_on {
                                accent
                            } else {
                                fg_secondary
                            },
                        ))
                        .when(!compact, |r| r.child("DJ")),
                )
            })
            .when(show_viz, |d| {
                let viz_open = self.visualizer_dock_open;
                d.child(
                    icon_pill(
                        "lg_pb_viz",
                        Icon::Visualizer,
                        15.0,
                        if viz_open { accent } else { fg_secondary },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.visualizer_dock_open = !this.visualizer_dock_open;
                        cx.notify();
                    })),
                )
            })
            .when(!ultra_compact, |d| {
                d.child(
                    icon_pill(
                        "lg_pb_lyr",
                        Icon::Lyrics,
                        if very_narrow { 13.5 } else { 15.0 },
                        if self.right_open && self.right_tab == RightTab::Lyrics {
                            accent
                        } else {
                            fg_secondary
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        toggle_inspector_tab(RightTab::Lyrics, this, cx);
                    })),
                )
                .child(
                    icon_pill(
                        "lg_pb_q",
                        Icon::Queue,
                        if very_narrow { 13.5 } else { 15.0 },
                        if self.right_open && self.right_tab == RightTab::Queue {
                            accent
                        } else {
                            fg_secondary
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        toggle_inspector_tab(RightTab::Queue, this, cx);
                    })),
                )
            })
            .child(self.render_devices_button(
                "lg_pb_devices".into(),
                self.s(transport_btn_sz),
                self.s(if very_narrow { 13.5 } else { 15.0 }),
                self.s(if very_narrow { 13.0 } else { 14.0 }),
                false,
                cx,
            ))
            .child(
                icon_pill("lg_pb_mute", vol_ic, 15.0, theme::white()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.core.toggle_mute();
                        cx.notify();
                    },
                )),
            )
            .when(!very_narrow, |d| {
                d.child(
                    div()
                        .id("lg_vol_wheel_wrap")
                        .h(self.spx(28.0))
                        .flex()
                        .items_center()
                        .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                            let dy = match ev.delta {
                                gpui::ScrollDelta::Lines(d) => d.y,
                                gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 36.0,
                            };
                            if dy.abs() > 0.01 {
                                cx.stop_propagation();
                                let cur_v = if this.ui.connect.target.is_remote() {
                                    this.ui.connect.active_device_volume
                                } else {
                                    this.ui.volume
                                };
                                let step = if cur_v <= 0.12 { 0.01 } else { 0.03 };
                                let next = (cur_v + dy.signum() * step).clamp(0.0, 1.0);
                                this.core.set_volume(next);
                                if this.ui.connect.target.is_remote() {
                                    this.ui.connect.active_device_volume = next;
                                    this.ui.connect.active_device_muted = false;
                                } else {
                                    this.ui.volume = next;
                                    this.ui.muted = false;
                                }
                                cx.notify();
                            }
                        }))
                        .child(bar_slider(
                            "lg_vol_bar",
                            vol_visual_eff.clamp(0.0, 1.0),
                            16.0,
                            theme::white(),
                            rgba(0xffffff2c).into(),
                            Some(vol_w),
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
            });

        let mut dock_inner = div()
            .id("lg_bottom_dock_inner")
            .size_full()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .px(self.spx(if very_narrow { 10.0 } else { 14.0 }))
            .flex()
            .items_center()
            .justify_between()
            .gap(self.spx(if very_narrow { 8.0 } else { 12.0 }));

        if let Some(tint_col) = ambient_overlay {
            dock_inner = dock_inner.rounded(px(LG_DOCK_RADIUS)).bg(tint_col);
        }

        dock_inner = dock_inner
            .child(left_track_block)
            .child(center_zone)
            .child(right_zone);

        let dock_surface = div()
            .absolute()
            .bottom(px(LG_DOCK_BOTTOM))
            .left(px(geom.dock_left))
            .w(px(geom.dock_w))
            .h(dock_h)
            .child(
                glass_surface()
                    .id("lg_bottom_dock_glass")
                    .profile(profile)
                    .corner_radius(px(LG_DOCK_RADIUS))
                    .dark_mode(dark)
                    .elevated(true)
                    .overflow_hidden()
                    .size_full()
                    .child(dock_inner),
            )
            .when(self.snow_visible, |d| {
                d.child(crate::snow::render_snow_cap(
                    23,
                    10.0,
                    LG_DOCK_RADIUS * 0.65,
                ))
            });

        let viz_open =
            self.ui.settings.modules.visualizer && self.visualizer_dock_open && !self.fullscreen;
        let viz_capsule = if viz_open {
            let cur_style = self.ui.settings.modules.visualizer_style.clone();
            let viz_h = self.spx(LG_VIZ_H);
            let viz_bottom = LG_DOCK_BOTTOM + self.s(LG_DOCK_H) + LG_VIZ_GAP;
            let viz_w = geom.dock_w.min(720.0);
            let viz_left = geom.dock_left + (geom.dock_w - viz_w) * 0.5;
            let mode_pill = |id: &'static str, key: &'static str, label: &'static str| {
                let active = cur_style == key;
                div()
                    .id(id)
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(self.spx(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if active {
                        accent
                    } else {
                        rgba(0x00000068).into()
                    })
                    .text_color(if active {
                        theme::text_on_accent()
                    } else {
                        fg_secondary
                    })
                    .hover(|s| {
                        if active {
                            s.bg(theme::accent_gold_hover())
                        } else {
                            s.bg(rgba(0xffffff1e)).text_color(theme::white())
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui.settings.modules.visualizer_style = key.into();
                        this.core.mutate_settings(|s| {
                            s.modules.visualizer_style = key.into();
                        });
                        cx.notify();
                    }))
                    .child(label)
            };
            Some(
                glass_surface()
                    .id("lg_visualizer_dock_glass")
                    .profile(profile)
                    .corner_radius(px(20.0))
                    .dark_mode(dark)
                    .elevated(true)
                    .overflow_hidden()
                    .absolute()
                    .bottom(px(viz_bottom))
                    .left(px(viz_left))
                    .w(px(viz_w))
                    .h(viz_h)
                    .child(
                        div()
                            .id("lg_viz_dock_inner")
                            .relative()
                            .size_full()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .px_4()
                            .flex()
                            .items_center()
                            .child(crate::visualizer::render_visualizer(
                                &self.visualizer_state,
                                &cur_style,
                                accent,
                                accent2,
                                self.s(LG_VIZ_H - 6.0),
                                true,
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .top_1p5()
                                    .right_2p5()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(rgba(0x00000072))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(mode_pill("dock_viz_bars", "bars", "Спектр"))
                                    .child(mode_pill("dock_viz_wave", "wave", "Волна"))
                                    .child(mode_pill("dock_viz_radial", "radial", "Кольцо"))
                                    .child(
                                        div()
                                            .id("dock_viz_close")
                                            .p_0p5()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgba(0xffffff22)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.visualizer_dock_open = false;
                                                cx.notify();
                                            }))
                                            .child(icon(Icon::Close, self.s(11.0), fg_secondary)),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        let remote_bottom = LG_DOCK_BOTTOM
            + self.s(LG_DOCK_H)
            + if viz_open {
                self.s(LG_VIZ_H) + LG_VIZ_GAP
            } else {
                0.0
            }
            + 8.0;

        let remote_capsule = self
            .render_remote_banner("lg", true, cx)
            .map(|banner| {
                let rem_w = geom.dock_w.min(460.0);
                let rem_left = geom.dock_left + (geom.dock_w - rem_w) * 0.5;
                glass_surface()
                    .id("lg_remote_banner_glass")
                    .profile(profile)
                    .corner_radius(px(14.0))
                    .dark_mode(dark)
                    .elevated(true)
                    .overflow_hidden()
                    .absolute()
                    .bottom(px(remote_bottom))
                    .left(px(rem_left))
                    .w(px(rem_w))
                    .child(banner)
            });

        div()
            .when_some(remote_capsule, |d, r| d.child(r))
            .when_some(viz_capsule, |d, v| d.child(v))
            .child(dock_surface)
    }

    fn render_lg_right_inspector(
        &self,
        geom: &LiquidGlassGeometry,
        profile: GlassMaterialProfile,
        dark: bool,
        top_inset: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let effective_tab = if matches!(self.right_tab, RightTab::Library | RightTab::Menu) {
            RightTab::NowPlaying
        } else {
            self.right_tab
        };
        let header = self.render_right_panel_header(effective_tab, LayoutMode::LiquidGlass, cx);
        let body = self.render_right_panel_body(effective_tab, LayoutMode::LiquidGlass, cx);

        div()
            .absolute()
            .top(px(top_inset + LG_MARGIN + self.s(LG_CAPSULE_H) + 12.0))
            .right(px(LG_MARGIN))
            .bottom(px(geom.right_bottom))
            .w(px(geom.right_w))
            .child(
                glass_surface()
                    .id("lg_right_inspector_glass")
                    .profile(profile)
                    .corner_radius(px(LG_ISLAND_RADIUS))
                    .dark_mode(dark)
                    .elevated(true)
                    .overflow_hidden()
                    .size_full()
                    .child(
                        div()
                            .id("lg_right_inspector_inner")
                            .size_full()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .when_some(header, |d, h| d.child(h))
                            .child(body),
                    ),
            )
            .when(self.snow_visible, |d| {
                d.child(crate::snow::render_snow_cap(
                    71,
                    8.5,
                    LG_ISLAND_RADIUS * 0.65,
                ))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liquid_glass_geometry_adapts_at_960x640_and_1380x860() {
        let compact = compute_liquid_glass_geometry(
            960.0,
            1.0,
            264.0,
            340.0,
            0.0,
            1.0,
            0.0,
            0.0,
            false,
            false,
            true,
        );
        assert!(compact.sidebar_collapsed);
        assert_eq!(compact.sidebar_w, LG_SIDEBAR_COLLAPSED_W);
        assert!(!compact.right_beside_dock);
        assert!(compact.right_bottom > LG_DOCK_H);
        assert_eq!(compact.content_top_pad, 0.0);
        assert!(compact.dock_w >= 320.0);
        assert!(compact.dock_left + compact.dock_w <= 960.0 - LG_MARGIN + 0.5);

        let wide = compute_liquid_glass_geometry(
            1380.0,
            1.0,
            264.0,
            340.0,
            0.0,
            1.0,
            0.0,
            0.0,
            true,
            false,
            false,
        );
        assert!(!wide.sidebar_collapsed);
        assert_eq!(wide.sidebar_w, 264.0);
        assert!(wide.right_beside_dock);
        assert_eq!(wide.right_bottom, LG_MARGIN);
        assert!(wide.content_top_pad > 70.0);
        assert!(wide.content_bottom_pad > LG_DOCK_H + LG_VIZ_H);
        assert!(wide.dock_left + wide.dock_w <= 1380.0 - wide.right_w - LG_MARGIN * 2.0 + 0.5);
    }

    #[test]
    fn concentric_dock_artwork_radius_matches_apple_hig() {
        let r_art = inner_radius(LG_DOCK_RADIUS, 13.0);
        assert!((r_art - 13.0).abs() < f32::EPSILON);
        let r_nav = inner_radius(LG_ISLAND_RADIUS, 8.0);
        assert!((r_nav - 14.0).abs() < f32::EPSILON);
    }

    #[test]
    fn liquid_glass_dock_adapts_at_150_percent_scale_without_clipping() {
        let g_1020 = compute_liquid_glass_geometry(
            1020.0,
            1.50,
            264.0,
            340.0,
            0.0,
            1.0,
            0.0,
            0.0,
            false,
            false,
            true,
        );
        assert!(g_1020.sidebar_collapsed);
        assert!(
            !g_1020.right_beside_dock,
            "inspector must stack above dock at 1020x700 @ 150% so dock never clips"
        );
        assert!(g_1020.right_bottom > LG_DOCK_H * 1.50);
        assert!(g_1020.dock_w >= 800.0, "expected full-span dock_w, got {}", g_1020.dock_w);
        assert!(g_1020.dock_left + g_1020.dock_w <= 1020.0 - LG_MARGIN + 0.5);
        let eff_dock_w = g_1020.dock_w / 1.50;
        let eff_center_w = (eff_dock_w * 0.38).clamp(190.0, 260.0);
        let center_w = eff_center_w * 1.50;
        assert!(
            center_w <= g_1020.dock_w * 0.46,
            "center_w {center_w} must not crush sides inside dock_w {}",
            g_1020.dock_w
        );

        let g_1380 = compute_liquid_glass_geometry(
            1380.0,
            1.50,
            264.0,
            340.0,
            0.0,
            1.0,
            0.0,
            0.0,
            true,
            false,
            false,
        );
        assert!(g_1380.sidebar_collapsed);
        assert!(!g_1380.right_beside_dock);
        assert!(g_1380.dock_w >= 1100.0);
        assert!(g_1380.dock_left + g_1380.dock_w <= 1380.0 - LG_MARGIN + 0.5);
    }

    #[test]
    fn yt_transport_pill_hidden_in_direct_mode_and_shown_for_proxy_lan_error() {
        let accent: gpui::Hsla = rgb(0xff_cc00).into();
        assert!(yt_transport_pill_spec(&YtTransportStatus::Direct, accent).is_none());
        assert_eq!(
            yt_transport_pill_spec(
                &YtTransportStatus::Socks5 {
                    proxy_display: "127.0.0.1:1080".into(),
                },
                accent
            )
            .map(|(_, l)| l),
            Some("YT Proxy")
        );
        assert_eq!(
            yt_transport_pill_spec(
                &YtTransportStatus::HttpProxy {
                    proxy_display: "127.0.0.1:8080".into(),
                },
                accent
            )
            .map(|(_, l)| l),
            Some("YT Proxy")
        );
        assert_eq!(
            yt_transport_pill_spec(
                &YtTransportStatus::LanGateway {
                    device_id: "dev1".into(),
                    device_name: "Club".into(),
                },
                accent
            )
            .map(|(_, l)| l),
            Some("YT LAN")
        );
        assert_eq!(
            yt_transport_pill_spec(
                &YtTransportStatus::Unavailable {
                    reason: "timeout".into()
                },
                accent
            )
            .map(|(_, l)| l),
            Some("YT !")
        );
    }

    #[test]
    fn collapsing_sidebar_preserves_right_inspector_budget() {
        let expanded = compute_liquid_glass_geometry(
            1080.0, 1.0, 400.0, 520.0, 0.0, 1.0, 0.0, 0.0, false, false, false,
        );
        let collapsed = compute_liquid_glass_geometry(
            1080.0, 1.0, 400.0, 520.0, 1.0, 1.0, 0.0, 0.0, false, false, false,
        );
        assert!(collapsed.sidebar_collapsed);
        assert_eq!(collapsed.sidebar_w, LG_SIDEBAR_COLLAPSED_W);
        assert_eq!(collapsed.right_w, 520.0);
        assert!(collapsed.right_w > expanded.right_w);

        let mid = compute_liquid_glass_geometry(
            1080.0, 1.0, 400.0, 520.0, 0.8, 1.0, 0.0, 0.0, false, false, false,
        );
        assert!(mid.sidebar_w < 176.0, "clamping must not inflate collapsing sidebar");
        assert_eq!(mid.right_w, 520.0);
    }

    #[test]
    fn lg_right_dock_controls_never_exceed_side_budget() {
        for eff_dock_w in [400.0_f32, 460.0, 639.0, 640.0, 700.0, 780.0, 840.0, 960.0, 1020.0] {
            let very_narrow = eff_dock_w < 640.0;
            let ultra_compact = eff_dock_w < 460.0;
            let compact = eff_dock_w < 780.0;
            let eff_center_w = if ultra_compact {
                (eff_dock_w * 0.40).clamp(146.0, 200.0)
            } else if very_narrow {
                (eff_dock_w * 0.36).clamp(184.0, 250.0)
            } else {
                (eff_dock_w * 0.37).clamp(228.0, 372.0)
            };
            let eff_inner_chrome = if very_narrow {
                10.0 * 2.0 + 8.0 * 2.0
            } else {
                14.0 * 2.0 + 12.0 * 2.0
            };
            let eff_side_budget =
                ((eff_dock_w - eff_center_w - eff_inner_chrome) * 0.5).max(80.0);
            let btn_sz = if very_narrow { 24.0 } else { 28.0 };
            let gap = if very_narrow { 2.0 } else { 4.0 };
            for dj_active in [false, true] {
                let (vol_w, show_dj, show_viz) =
                    lg_right_dock_visibility(eff_dock_w, eff_side_budget, btn_sz, gap, dj_active, true);
                let mut total = btn_sz * 2.0 + gap;
                if !ultra_compact {
                    total += (btn_sz + gap) * 2.0;
                }
                if !very_narrow {
                    total += vol_w + gap;
                }
                if show_dj {
                    total += if compact { 30.0 } else { 52.0 } + gap;
                }
                if show_viz {
                    total += btn_sz + gap;
                }
                if eff_dock_w >= 640.0 {
                    assert!(
                        total <= eff_side_budget + 0.01,
                        "overflow at eff_dock_w={eff_dock_w} dj_active={dj_active}: {total} > {eff_side_budget}"
                    );
                }
            }
        }
        let (_, show_dj_640, show_viz_640) =
            lg_right_dock_visibility(640.0, 175.6, 28.0, 4.0, true, true);
        assert!(!show_dj_640 && !show_viz_640);
        let (_, show_dj_1020, show_viz_1020) =
            lg_right_dock_visibility(1020.0, 298.0, 28.0, 4.0, false, true);
        assert!(show_dj_1020 && show_viz_1020);
    }
}
