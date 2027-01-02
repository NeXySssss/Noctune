use gpui::{
    AbsoluteLength, AnyElement, App, BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Display,
    Edges, Element, ElementId, Fill, GlobalElementId, GlassGroupEdge, GlassLens, HitboxBehavior,
    Hsla, InspectorElementId, LayoutId, ParentElement, Pixels, Refineable, Style,
    StyleRefinement, Styled, Window, hsla, linear_color_stop, linear_gradient, point, px, quad,
    transparent_black,
};
use smallvec::SmallVec;

use crate::concentric::GlassTokens;
use crate::profile::{GlassMaterialProfile, GlassParams};
use crate::scope::GlassScope;

/// Multi-member layout and optical specification for a [`GlassGroup`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassGroupSpec {
    /// Material profile applied when [`Self::paint_backdrop`] is enabled.
    pub profile: GlassMaterialProfile,
    /// Outer corner radius in logical pixels.
    pub corner_radius: Pixels,
    /// Inter-member spacing in logical pixels.
    pub spacing: Pixels,
    /// Arranges group members vertically when `true`, horizontally when `false`.
    pub vertical: bool,
    /// Number of refracting members (`0` = flat diffused, `1..=3` = joined glass lenses).
    pub members: u8,
    /// Normalized or pixel diameters for up to 3 joined members.
    pub diameters: [f32; 3],
    /// Edge falloff, filtering, shadow, and edge diffusion controls.
    pub group_edge: GlassGroupEdge,
    /// When `true`, `GlassGroup` paints a unified Liquid Glass backdrop and guards children
    /// with [`GlassScope`]. When `false`, acts as a spacing/layout container for sibling
    /// top-level [`GlassSurface`] elements.
    pub paint_backdrop: bool,
    /// Dark vs. light appearance hint for adaptive scrim and specular rim polarity.
    pub dark_mode: bool,
    /// Marks interactive button-style optical specular tuning in the shader.
    pub button: bool,
    /// Vertical optical center offset.
    pub center_offset: Pixels,
    /// Forces opaque [`GlassMaterialProfile::Solid`] fallback without altering layout.
    pub reduce_transparency: bool,
    /// Blocks mouse hit-testing underneath this glass group (e.g. window drag areas).
    pub occlude: bool,
}

impl Default for GlassGroupSpec {
    fn default() -> Self {
        Self {
            profile: GlassMaterialProfile::Regular,
            corner_radius: px(GlassTokens::PILL_RADIUS),
            spacing: px(GlassTokens::GROUP_SPACING),
            vertical: false,
            members: 1,
            diameters: [0.0; 3],
            group_edge: GlassGroupEdge::default(),
            paint_backdrop: true,
            dark_mode: true,
            button: false,
            center_offset: Pixels::ZERO,
            reduce_transparency: false,
            occlude: false,
        }
    }
}

impl GlassGroupSpec {
    /// Converts this group specification + [`GlassParams`] into a [`gpui::GlassLens`].
    #[must_use]
    pub fn to_lens(&self, params: GlassParams, radius_override: Option<Pixels>) -> GlassLens {
        let mut lens = params.to_lens(radius_override.or(Some(self.corner_radius)), self.button);
        if params.members > 0 {
            lens.members = self.members.clamp(1, 3);
            lens.spacing = self.spacing;
            lens.vertical = self.vertical;
            lens.diameters = self.diameters;
        }
        lens.center_offset = self.center_offset;
        if self.group_edge != GlassGroupEdge::default() {
            lens.group_edge = self.group_edge;
        }
        lens
    }
}

/// Creates a new [`GlassSurface`] with [`GlassMaterialProfile::Regular`].
#[inline]
#[must_use]
pub fn glass_surface() -> GlassSurface {
    GlassSurface::new()
}

/// Creates a new [`GlassGroup`] with default [`GlassGroupSpec`].
#[inline]
#[must_use]
pub fn glass_group() -> GlassGroup {
    GlassGroup::new()
}

/// Liquid Glass container element with automatic GPU glass rendering,
/// opaque Solid fallback (Reduce Transparency / unsupported GPU), and
/// zero-glass-on-glass nesting guard.
pub struct GlassSurface {
    id: Option<ElementId>,
    style: StyleRefinement,
    children: SmallVec<[AnyElement; 2]>,
    profile: GlassMaterialProfile,
    params_override: Option<GlassParams>,
    corner_radius: Option<Pixels>,
    dark_mode: bool,
    elevated: bool,
    button: bool,
    reduce_transparency: bool,
    occlude: bool,
}

impl Default for GlassSurface {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl GlassSurface {
    /// Creates a new [`GlassSurface`] with the default [`GlassMaterialProfile::Regular`] preset.
    #[must_use]
    pub fn new() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            children: SmallVec::new(),
            profile: GlassMaterialProfile::Regular,
            params_override: None,
            corner_radius: None,
            dark_mode: true,
            elevated: false,
            button: false,
            reduce_transparency: false,
            occlude: false,
        }
    }

    /// Assigns an element ID for GPUI tracking.
    #[inline]
    #[must_use]
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Selects the [`GlassMaterialProfile`].
    #[inline]
    #[must_use]
    pub fn profile(mut self, profile: GlassMaterialProfile) -> Self {
        self.profile = profile;
        self
    }

    /// Shortcut for [`GlassMaterialProfile::Clear`].
    #[inline]
    #[must_use]
    pub fn clear(self) -> Self {
        self.profile(GlassMaterialProfile::Clear)
    }

    /// Shortcut for [`GlassMaterialProfile::Regular`].
    #[inline]
    #[must_use]
    pub fn regular(self) -> Self {
        self.profile(GlassMaterialProfile::Regular)
    }

    /// Shortcut for [`GlassMaterialProfile::Solid`].
    #[inline]
    #[must_use]
    pub fn solid(self) -> Self {
        self.profile(GlassMaterialProfile::Solid)
    }

    /// Forces opaque [`GlassMaterialProfile::Solid`] rendering (Reduce Transparency).
    #[inline]
    #[must_use]
    pub fn reduce_transparency(mut self, reduce: bool) -> Self {
        self.reduce_transparency = reduce;
        self
    }

    /// Blocks mouse hit-testing underneath this surface (e.g., prevents window drag
    /// regions behind toolbars from intercepting pointer events).
    #[inline]
    #[must_use]
    pub fn occlude(mut self) -> Self {
        self.occlude = true;
        self
    }

    /// Overrides the derived optical/scrim/fallback parameters.
    #[inline]
    #[must_use]
    pub fn params(mut self, params: GlassParams) -> Self {
        self.params_override = Some(params);
        self
    }

    /// Sets uniform corner radius in logical pixels (synced to both layout style and shader lens).
    #[inline]
    #[must_use]
    pub fn corner_radius(mut self, radius: Pixels) -> Self {
        self.corner_radius = Some(radius);
        self
    }

    /// Sets whether the surrounding theme is dark (`true`) or light (`false`).
    #[inline]
    #[must_use]
    pub fn dark_mode(mut self, dark_mode: bool) -> Self {
        self.dark_mode = dark_mode;
        self
    }

    /// Adds a subtle floating ambient elevation drop shadow beneath the glass surface.
    #[inline]
    #[must_use]
    pub fn elevated(mut self, elevated: bool) -> Self {
        self.elevated = elevated;
        self
    }

    /// Marks the glass surface as an interactive button pill for shader specular tuning.
    #[inline]
    #[must_use]
    pub fn button(mut self, button: bool) -> Self {
        self.button = button;
        self
    }

    #[inline]
    fn resolved_params(&self) -> GlassParams {
        self.params_override
            .unwrap_or_else(|| self.profile.params())
    }
}

impl Styled for GlassSurface {
    #[inline]
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for GlassSurface {
    #[inline]
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

#[doc(hidden)]
pub struct GlassElementLayoutState {
    style: Style,
    _child_layout_ids: SmallVec<[LayoutId; 2]>,
}

impl Element for GlassSurface {
    type RequestLayoutState = GlassElementLayoutState;
    type PrepaintState = Option<ContentMask<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        if let Some(radius) = self.corner_radius {
            style.corner_radii = uniform_corner_radii(radius);
        }

        let child_layout_ids = window.with_text_style(style.text_style().cloned(), |window| {
            self.children
                .iter_mut()
                .map(|child| child.request_layout(window, cx))
                .collect::<SmallVec<[LayoutId; 2]>>()
        });

        let layout_id = window.request_layout(style.clone(), child_layout_ids.iter().copied(), cx);
        (
            layout_id,
            GlassElementLayoutState {
                style,
                _child_layout_ids: child_layout_ids,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if request_layout.style.display == Display::None {
            return None;
        }
        let mask = request_layout
            .style
            .overflow_mask(bounds, window.rem_size());
        window.with_content_mask(mask, |window| {
            if self.occlude {
                window.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
            }
            window.with_text_style(request_layout.style.text_style().cloned(), |window| {
                for child in &mut self.children {
                    child.prepaint(window, cx);
                }
            });
        });
        mask
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if request_layout.style.display == Display::None {
            return;
        }

        let params = self.resolved_params();
        let corner_radii = resolved_corner_radii(&request_layout.style, bounds, window);
        let lens_radius = self
            .corner_radius
            .unwrap_or_else(|| max_corner_radius(corner_radii));
        let lens = params.to_lens(Some(lens_radius), self.button);

        paint_glass_chrome_and_children(
            bounds,
            corner_radii,
            &request_layout.style,
            prepaint.as_ref(),
            params,
            lens,
            self.dark_mode,
            self.elevated,
            self.profile.is_solid() || self.reduce_transparency,
            &mut self.children,
            window,
            cx,
        );
    }
}

/// Cohesive Liquid Glass group element for joined pills, segmented bars, and
/// floating transport capsules.
pub struct GlassGroup {
    id: Option<ElementId>,
    style: StyleRefinement,
    children: SmallVec<[AnyElement; 2]>,
    spec: GlassGroupSpec,
    elevated: bool,
}

impl Default for GlassGroup {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl GlassGroup {
    /// Creates a new [`GlassGroup`] that paints a unified Liquid Glass backdrop
    /// and guards children against glass-on-glass nesting.
    #[must_use]
    pub fn new() -> Self {
        let mut style = StyleRefinement {
            display: Some(Display::Flex),
            flex_direction: Some(gpui::FlexDirection::Row),
            align_items: Some(gpui::AlignItems::Center),
            ..Default::default()
        };
        style.gap.width = Some(gpui::DefiniteLength::Absolute(AbsoluteLength::from(px(
            GlassTokens::GROUP_SPACING,
        ))));

        Self {
            id: None,
            style,
            children: SmallVec::new(),
            spec: GlassGroupSpec::default(),
            elevated: false,
        }
    }

    /// Creates a layout-only [`GlassGroup`] container (`paint_backdrop = false`)
    /// so sibling top-level [`GlassSurface`] children can share spacing without
    /// triggering glass-on-glass suppression.
    #[must_use]
    pub fn container() -> Self {
        let mut group = Self::new();
        group.spec.paint_backdrop = false;
        group
    }

    /// Assigns an element ID for GPUI tracking.
    #[inline]
    #[must_use]
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Replaces the entire [`GlassGroupSpec`].
    #[must_use]
    pub fn spec(mut self, spec: GlassGroupSpec) -> Self {
        self.spec = spec;
        self.sync_layout_from_spec();
        self
    }

    /// Selects the [`GlassMaterialProfile`] for the unified backdrop.
    #[inline]
    #[must_use]
    pub fn profile(mut self, profile: GlassMaterialProfile) -> Self {
        self.spec.profile = profile;
        self
    }

    /// Shortcut for [`GlassMaterialProfile::Clear`].
    #[inline]
    #[must_use]
    pub fn clear(self) -> Self {
        self.profile(GlassMaterialProfile::Clear)
    }

    /// Shortcut for [`GlassMaterialProfile::Regular`].
    #[inline]
    #[must_use]
    pub fn regular(self) -> Self {
        self.profile(GlassMaterialProfile::Regular)
    }

    /// Shortcut for [`GlassMaterialProfile::Solid`].
    #[inline]
    #[must_use]
    pub fn solid(self) -> Self {
        self.profile(GlassMaterialProfile::Solid)
    }

    /// Forces opaque [`GlassMaterialProfile::Solid`] rendering (Reduce Transparency).
    #[inline]
    #[must_use]
    pub fn reduce_transparency(mut self, reduce: bool) -> Self {
        self.spec.reduce_transparency = reduce;
        self
    }

    /// Blocks mouse hit-testing underneath this glass group (e.g., prevents window
    /// drag regions behind navigation/transport bars from intercepting pointer events).
    #[inline]
    #[must_use]
    pub fn occlude(mut self) -> Self {
        self.spec.occlude = true;
        self
    }

    /// Sets the outer corner radius in logical pixels.
    #[inline]
    #[must_use]
    pub fn corner_radius(mut self, radius: Pixels) -> Self {
        self.spec.corner_radius = radius;
        self
    }

    /// Sets the gap between group members in logical pixels.
    #[must_use]
    pub fn spacing(mut self, spacing: Pixels) -> Self {
        self.spec.spacing = spacing;
        self.sync_layout_from_spec();
        self
    }

    /// Configures vertical (`true`) vs. horizontal (`false`) group orientation.
    #[must_use]
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.spec.vertical = vertical;
        self.sync_layout_from_spec();
        self
    }

    /// Sets the number of joined refracting members (`1..=3`, or `0` for diffused).
    #[inline]
    #[must_use]
    pub fn members(mut self, members: u8) -> Self {
        self.spec.members = members.min(3);
        self
    }

    /// Sets individual member diameters for joined multi-member rendering.
    #[inline]
    #[must_use]
    pub fn diameters(mut self, diameters: [f32; 3]) -> Self {
        self.spec.diameters = diameters;
        self
    }

    /// Sets the [`GlassGroupEdge`] treatment.
    #[inline]
    #[must_use]
    pub fn group_edge(mut self, edge: GlassGroupEdge) -> Self {
        self.spec.group_edge = edge;
        self
    }

    /// Enables or disables painting the unified glass backdrop.
    #[inline]
    #[must_use]
    pub fn paint_backdrop(mut self, paint_backdrop: bool) -> Self {
        self.spec.paint_backdrop = paint_backdrop;
        self
    }

    /// Sets whether the surrounding theme is dark (`true`) or light (`false`).
    #[inline]
    #[must_use]
    pub fn dark_mode(mut self, dark_mode: bool) -> Self {
        self.spec.dark_mode = dark_mode;
        self
    }

    /// Adds a subtle floating ambient elevation shadow beneath the group.
    #[inline]
    #[must_use]
    pub fn elevated(mut self, elevated: bool) -> Self {
        self.elevated = elevated;
        self
    }

    /// Marks the group as an interactive button bar for shader specular tuning.
    #[inline]
    #[must_use]
    pub fn button(mut self, button: bool) -> Self {
        self.spec.button = button;
        self
    }

    /// Returns a copy of the resolved [`GlassGroupSpec`].
    #[inline]
    #[must_use]
    pub fn resolved_spec(&self) -> GlassGroupSpec {
        self.spec
    }

    fn sync_layout_from_spec(&mut self) {
        self.style.flex_direction = Some(if self.spec.vertical {
            gpui::FlexDirection::Column
        } else {
            gpui::FlexDirection::Row
        });
        let gap = gpui::DefiniteLength::Absolute(AbsoluteLength::from(self.spec.spacing));
        if self.spec.vertical {
            self.style.gap.height = Some(gap);
            self.style.gap.width = None;
        } else {
            self.style.gap.width = Some(gap);
            self.style.gap.height = None;
        }
    }
}

impl Styled for GlassGroup {
    #[inline]
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for GlassGroup {
    #[inline]
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Element for GlassGroup {
    type RequestLayoutState = GlassElementLayoutState;
    type PrepaintState = Option<ContentMask<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        if self.spec.paint_backdrop && style.corner_radii == Corners::default() {
            style.corner_radii = uniform_corner_radii(self.spec.corner_radius);
        }

        let child_layout_ids = window.with_text_style(style.text_style().cloned(), |window| {
            self.children
                .iter_mut()
                .map(|child| child.request_layout(window, cx))
                .collect::<SmallVec<[LayoutId; 2]>>()
        });

        let layout_id = window.request_layout(style.clone(), child_layout_ids.iter().copied(), cx);
        (
            layout_id,
            GlassElementLayoutState {
                style,
                _child_layout_ids: child_layout_ids,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if request_layout.style.display == Display::None {
            return None;
        }
        let mask = request_layout
            .style
            .overflow_mask(bounds, window.rem_size());
        window.with_content_mask(mask, |window| {
            if self.spec.occlude {
                window.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
            }
            window.with_text_style(request_layout.style.text_style().cloned(), |window| {
                for child in &mut self.children {
                    child.prepaint(window, cx);
                }
            });
        });
        mask
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if request_layout.style.display == Display::None {
            return;
        }

        if !self.spec.paint_backdrop {
            request_layout.style.paint(bounds, window, cx, |window, cx| {
                paint_children(
                    &request_layout.style,
                    prepaint.as_ref(),
                    &mut self.children,
                    window,
                    cx,
                );
            });
            return;
        }

        let params = self.spec.profile.params();
        let corner_radii = resolved_corner_radii(&request_layout.style, bounds, window);
        let lens_radius = max_corner_radius(corner_radii);
        let effective_radius = if lens_radius > Pixels::ZERO {
            Some(lens_radius)
        } else {
            Some(self.spec.corner_radius)
        };
        let lens = self.spec.to_lens(params, effective_radius);

        paint_glass_chrome_and_children(
            bounds,
            corner_radii,
            &request_layout.style,
            prepaint.as_ref(),
            params,
            lens,
            self.spec.dark_mode,
            self.elevated,
            self.spec.profile.is_solid() || self.spec.reduce_transparency,
            &mut self.children,
            window,
            cx,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_glass_chrome_and_children(
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    style: &Style,
    mask: Option<&ContentMask<Pixels>>,
    params: GlassParams,
    mut lens: GlassLens,
    dark_mode: bool,
    elevated: bool,
    solid_override: bool,
    children: &mut [AnyElement],
    window: &mut Window,
    cx: &mut App,
) {
    let increased_contrast = window.increased_contrast();
    let chrome_opacity = resolved_chrome_opacity(style);
    if chrome_opacity <= 0.0 {
        paint_children(style, mask, children, window, cx);
        return;
    }
    if chrome_opacity < 1.0 {
        lens.strength = (lens.strength * chrome_opacity).clamp(0.0, 1.0);
    }

    if let Some(_scope_guard) = GlassScope::try_enter() {
        let mut drop_shadows: SmallVec<[BoxShadow; 2]> = style
            .box_shadow
            .iter()
            .filter(|shadow| !shadow.inset)
            .cloned()
            .map(|mut shadow| {
                shadow.color = shadow.color.opacity(chrome_opacity);
                shadow
            })
            .collect();
        if elevated && drop_shadows.is_empty() {
            // Two-stage elevation shadow: broad soft ambient lift + crisp contact shadow.
            drop_shadows.push(BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if dark_mode { 0.38 } else { 0.14 })
                    .opacity(chrome_opacity),
                offset: point(px(0.0), px(12.0)),
                blur_radius: px(30.0),
                spread_radius: px(-2.0),
                inset: false,
            });
            drop_shadows.push(BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if dark_mode { 0.24 } else { 0.08 })
                    .opacity(chrome_opacity),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(8.0),
                spread_radius: px(0.0),
                inset: false,
            });
        }
        if !drop_shadows.is_empty() {
            window.paint_drop_shadows(bounds, corner_radii, &drop_shadows);
        }

        let mut inset_shadows: SmallVec<[BoxShadow; 2]> = style
            .box_shadow
            .iter()
            .filter(|shadow| shadow.inset)
            .cloned()
            .map(|mut shadow| {
                shadow.color = shadow.color.opacity(chrome_opacity);
                shadow
            })
            .collect();

        lens.dark_override = Some(dark_mode);
        let gpu_glass = !solid_override && window.try_paint_glass_surface(bounds, lens);
        if gpu_glass {
            // Layer 3: Translucent smoked/frosted optical body letting live refraction & blur breathe.
            let body = params
                .gpu_body_color(dark_mode, increased_contrast)
                .opacity(chrome_opacity);
            if body.a > 0.0 {
                window.paint_quad(quad(
                    bounds,
                    corner_radii,
                    body,
                    Edges::default(),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            paint_optional_style_background(bounds, corner_radii, style, chrome_opacity, window);
            // Layer 4: Vertical internal lens sheen giving physical curved-glass depth.
            if !increased_contrast {
                let (sheen_top, sheen_bottom) = params.gpu_sheen_colors(dark_mode);
                window.paint_quad(quad(
                    bounds,
                    corner_radii,
                    linear_gradient(
                        180.0,
                        linear_color_stop(sheen_top.opacity(chrome_opacity), 0.0),
                        linear_color_stop(sheen_bottom.opacity(chrome_opacity), 1.0),
                    ),
                    Edges::default(),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
                // Layer 5: Subtle meniscus catch + bottom glass thickness inset shadows
                // complementing the shader's directional rim and exit caustic.
                inset_shadows.push(BoxShadow {
                    color: hsla(0.0, 0.0, 1.0, if dark_mode { 0.10 } else { 0.24 })
                        .opacity(chrome_opacity),
                    offset: point(px(0.0), px(1.0)),
                    blur_radius: px(1.5),
                    spread_radius: px(0.0),
                    inset: true,
                });
                inset_shadows.push(BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, if dark_mode { 0.07 } else { 0.18 })
                        .opacity(chrome_opacity),
                    offset: point(px(0.0), px(-1.0)),
                    blur_radius: px(2.0),
                    spread_radius: px(0.0),
                    inset: true,
                });
            }
            // Crisp optical specular bevel painted *after* the body tint (unless caller overrides).
            paint_rim_or_border(
                bounds,
                corner_radii,
                style,
                params
                    .gpu_optical_rim_color(dark_mode, increased_contrast)
                    .opacity(chrome_opacity),
                chrome_opacity,
                window,
            );
        } else {
            paint_solid_fallback(
                bounds,
                corner_radii,
                params,
                dark_mode,
                increased_contrast,
                chrome_opacity,
                window,
            );
            paint_optional_style_background(bounds, corner_radii, style, chrome_opacity, window);
            paint_rim_or_border(
                bounds,
                corner_radii,
                style,
                params
                    .rim_color(dark_mode, increased_contrast)
                    .opacity(chrome_opacity),
                chrome_opacity,
                window,
            );
        }

        if !inset_shadows.is_empty() {
            window.paint_inset_shadows(bounds, corner_radii, &inset_shadows);
        }

        // Foreground text/icons always render crisp AFTER glass/background effects
        // (style.opacity only affects glass chrome, never foreground text opacity).
        paint_children(style, mask, children, window, cx);
    } else {
        // Zero glass-on-glass: nested surface renders as crisp flat elevation without
        // requesting a second GPU glass backdrop.
        paint_nested_flat_surface(
            bounds,
            corner_radii,
            style,
            dark_mode,
            increased_contrast,
            chrome_opacity,
            window,
        );
        if style.box_shadow.iter().any(|shadow| shadow.inset) {
            let inset_shadows: SmallVec<[BoxShadow; 2]> = style
                .box_shadow
                .iter()
                .filter(|shadow| shadow.inset)
                .cloned()
                .map(|mut shadow| {
                    shadow.color = shadow.color.opacity(chrome_opacity);
                    shadow
                })
                .collect();
            window.paint_inset_shadows(bounds, corner_radii, &inset_shadows);
        }
        paint_children(style, mask, children, window, cx);
    }
}

fn paint_solid_fallback(
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    params: GlassParams,
    dark_mode: bool,
    increased_contrast: bool,
    chrome_opacity: f32,
    window: &mut Window,
) {
    let base = params
        .fallback_color(dark_mode, increased_contrast)
        .opacity(chrome_opacity);
    window.paint_quad(quad(
        bounds,
        corner_radii,
        base,
        Edges::default(),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

fn paint_nested_flat_surface(
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    style: &Style,
    dark_mode: bool,
    increased_contrast: bool,
    chrome_opacity: f32,
    window: &mut Window,
) {
    let bg = if dark_mode {
        hsla(0.0, 0.0, 1.0, if increased_contrast { 0.14 } else { 0.08 })
    } else {
        hsla(0.0, 0.0, 0.0, if increased_contrast { 0.10 } else { 0.05 })
    }
    .opacity(chrome_opacity);
    window.paint_quad(quad(
        bounds,
        corner_radii,
        bg,
        Edges::default(),
        transparent_black(),
        BorderStyle::Solid,
    ));
    paint_optional_style_background(bounds, corner_radii, style, chrome_opacity, window);
    let nested_rim = if dark_mode {
        hsla(0.0, 0.0, 1.0, if increased_contrast { 0.14 } else { 0.06 })
    } else {
        hsla(0.0, 0.0, 0.0, if increased_contrast { 0.16 } else { 0.08 })
    }
    .opacity(chrome_opacity);
    paint_rim_or_border(
        bounds,
        corner_radii,
        style,
        nested_rim,
        chrome_opacity,
        window,
    );
}

fn paint_optional_style_background(
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    style: &Style,
    chrome_opacity: f32,
    window: &mut Window,
) {
    // In this GPUI version, `Fill` only has `Fill::Color(Background)`; gradients
    // live inside `Background` (`BackgroundTag::LinearGradient`) and
    // `Background::opacity` scales both solid and gradient stops.
    if let Some(bg) = style.background.as_ref().and_then(Fill::color)
        && !bg.is_transparent()
    {
        window.paint_quad(quad(
            bounds,
            corner_radii,
            bg.opacity(chrome_opacity),
            Edges::default(),
            transparent_black(),
            style.border_style,
        ));
    }
}

fn paint_rim_or_border(
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    style: &Style,
    default_rim_color: Hsla,
    chrome_opacity: f32,
    window: &mut Window,
) {
    let rem_size = window.rem_size();
    match style.border_color {
        Some(raw_border_color) if style.border_widths != Edges::default() => {
            let border_color = raw_border_color.opacity(chrome_opacity);
            if border_color.a > 0.0 {
                let border_widths = style.border_widths.to_pixels(rem_size);
                window.paint_quad(quad(
                    bounds,
                    corner_radii,
                    transparent_black(),
                    border_widths,
                    border_color,
                    style.border_style,
                ));
            }
        }
        _ if default_rim_color.a > 0.0 => {
            window.paint_quad(quad(
                bounds,
                corner_radii,
                transparent_black(),
                Edges::all(px(GlassTokens::RIM_WIDTH)),
                default_rim_color,
                BorderStyle::Solid,
            ));
        }
        _ => {}
    }
}

#[inline]
fn resolved_chrome_opacity(style: &Style) -> f32 {
    style
        .opacity
        .filter(|op| op.is_finite())
        .map_or(1.0, |op| op.clamp(0.0, 1.0))
}

fn paint_children(
    style: &Style,
    mask: Option<&ContentMask<Pixels>>,
    children: &mut [AnyElement],
    window: &mut Window,
    cx: &mut App,
) {
    window.with_content_mask(mask.cloned(), |window| {
        window.with_text_style(style.text_style().cloned(), |window| {
            for child in children {
                child.paint(window, cx);
            }
        });
    });
}

fn uniform_corner_radii(radius: Pixels) -> Corners<AbsoluteLength> {
    let len = AbsoluteLength::from(radius);
    Corners {
        top_left: len,
        top_right: len,
        bottom_right: len,
        bottom_left: len,
    }
}

fn resolved_corner_radii(style: &Style, bounds: Bounds<Pixels>, window: &Window) -> Corners<Pixels> {
    style
        .corner_radii
        .to_pixels(window.rem_size())
        .clamp_radii_for_quad_size(bounds.size)
}

fn max_corner_radius(corners: Corners<Pixels>) -> Pixels {
    corners
        .top_left
        .max(corners.top_right)
        .max(corners.bottom_right)
        .max(corners.bottom_left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_group_spec_builds_multi_member_lens() {
        let edge = GlassGroupEdge::new(0.6, 0.4)
            .with_diffusion(0.5)
            .with_shadow(0.3);
        let spec = GlassGroupSpec {
            profile: GlassMaterialProfile::Clear,
            corner_radius: px(24.0),
            spacing: px(8.0),
            vertical: true,
            members: 3,
            diameters: [40.0, 64.0, 40.0],
            group_edge: edge,
            paint_backdrop: true,
            dark_mode: true,
            button: true,
            center_offset: px(2.0),
            reduce_transparency: false,
            occlude: false,
        };

        let lens = spec.to_lens(spec.profile.params(), None);
        assert_eq!(lens.radius, px(24.0));
        assert_eq!(lens.spacing, px(8.0));
        assert!(lens.vertical);
        assert_eq!(lens.members, 3);
        assert_eq!(lens.diameters, [40.0, 64.0, 40.0]);
        assert!(lens.button);
        assert_eq!(lens.center_offset, px(2.0));
        assert_eq!(lens.group_edge, edge);
    }

    #[test]
    fn glass_surface_and_group_builders_work_with_gpui_styled() {
        let surface = glass_surface()
            .id("player-bar")
            .solid()
            .reduce_transparency(true)
            .occlude()
            .corner_radius(px(22.0))
            .dark_mode(false)
            .elevated(true)
            .button(false)
            .opacity(0.5)
            .px_4()
            .py_2();

        assert_eq!(surface.corner_radius, Some(px(22.0)));
        assert_eq!(surface.profile, GlassMaterialProfile::Solid);
        assert!(surface.reduce_transparency);
        assert!(surface.occlude);
        assert!(!surface.dark_mode);
        assert!(surface.elevated);

        let group = glass_group()
            .id("transport-group")
            .regular()
            .occlude()
            .corner_radius(px(24.0))
            .spacing(px(10.0))
            .vertical(false)
            .members(2)
            .diameters([44.0, 56.0, 0.0]);

        let resolved = group.resolved_spec();
        assert_eq!(resolved.members, 2);
        assert_eq!(resolved.spacing, px(10.0));
        assert!(resolved.paint_backdrop);
        assert!(resolved.occlude);

        let container = GlassGroup::container();
        assert!(!container.resolved_spec().paint_backdrop);

        let mut style = Style::default();
        assert!((resolved_chrome_opacity(&style) - 1.0).abs() < f32::EPSILON);
        style.opacity = Some(0.5);
        assert!((resolved_chrome_opacity(&style) - 0.5).abs() < f32::EPSILON);
        style.opacity = Some(f32::NAN);
        assert!((resolved_chrome_opacity(&style) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn glass_group_clears_cross_axis_gap_on_orientation_toggle() {
        let vertical = glass_group().spacing(px(12.0)).vertical(true);
        let expected = gpui::DefiniteLength::Absolute(AbsoluteLength::from(px(12.0)));
        assert_eq!(vertical.style.gap.height, Some(expected));
        assert_eq!(vertical.style.gap.width, None);

        let horizontal_again = vertical.vertical(false);
        assert_eq!(horizontal_again.style.gap.width, Some(expected));
        assert_eq!(horizontal_again.style.gap.height, None);

        let via_spec = glass_group().spec(GlassGroupSpec {
            vertical: true,
            spacing: px(9.0),
            ..Default::default()
        });
        let spec_gap = gpui::DefiniteLength::Absolute(AbsoluteLength::from(px(9.0)));
        assert_eq!(via_spec.style.gap.height, Some(spec_gap));
        assert_eq!(via_spec.style.gap.width, None);
    }
}
