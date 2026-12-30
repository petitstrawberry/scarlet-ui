//! Shared visual roles for ScarletUI's built-in widgets.
//!
//! Geometry is role-based: structural layout stays square, controls use a
//! compact radius, floating surfaces use a slightly larger radius, and tracks
//! use a capsule. Palette values and widget layout remain owned by the widget.

use crate::color::{Color, ColorPalette};
use crate::environment::EnvironmentKey;
use crate::geometry::{EdgeInsets, Offset, Rect};
use crate::input_environment::{InteractionMode, current_input_environment};
use crate::renderer::PaintContext;
use crate::views::surface::{Face, PanelStyle};

const TEXT_SELECTION_MIX: f32 = 0.24;
const TEXT_SELECTION_TINT_LIFT: f32 = 0.12;
const SELECTED_ITEM_MIX: f32 = 0.14;
const SELECTED_ITEM_TINT_LIFT: f32 = 0.08;
const CACHED_SHADOW_LAYER_WEIGHTS: [f32; 8] = [0.02, 0.03, 0.05, 0.08, 0.12, 0.17, 0.23, 0.30];

const FLOATING_AMBIENT_OFFSET: Offset = Offset::new(0.0, 1.0);
const FLOATING_AMBIENT_BLUR: f32 = 3.0;
const FLOATING_AMBIENT_OPACITY: f32 = 0.55;
const FLOATING_KEY_OFFSET: Offset = Offset::new(0.0, 4.0);
const FLOATING_KEY_BLUR: f32 = 10.0;
const FLOATING_KEY_OPACITY: f32 = 0.75;
const FLOATING_OUTSETS: EdgeInsets = EdgeInsets::new(10.0, 6.0, 10.0, 14.0);

const RAISED_SHADOW_OFFSET: Offset = Offset::new(0.0, 1.0);
const RAISED_SHADOW_BLUR: f32 = 4.0;
const RAISED_SHADOW_OPACITY: f32 = 0.40;
const RAISED_OUTSETS: EdgeInsets = EdgeInsets::new(4.0, 3.0, 4.0, 5.0);

const WINDOW_AMBIENT_OFFSET: Offset = Offset::new(0.0, 1.0);
const WINDOW_AMBIENT_BLUR: f32 = 4.0;
const WINDOW_AMBIENT_OPACITY: f32 = 0.45;
const WINDOW_KEY_OFFSET: Offset = Offset::new(0.0, 5.0);
const WINDOW_KEY_BLUR: f32 = 11.0;
const WINDOW_KEY_OPACITY: f32 = 0.65;
const WINDOW_OUTSETS: EdgeInsets = EdgeInsets::new(11.0, 6.0, 11.0, 16.0);

const OVERLAY_AMBIENT_OFFSET: Offset = Offset::new(0.0, 2.0);
const OVERLAY_AMBIENT_BLUR: f32 = 8.0;
const OVERLAY_AMBIENT_OPACITY: f32 = 0.65;
const OVERLAY_KEY_OFFSET: Offset = Offset::new(0.0, 12.0);
const OVERLAY_KEY_BLUR: f32 = 24.0;
const OVERLAY_KEY_OPACITY: f32 = 0.85;
const OVERLAY_OUTSETS: EdgeInsets = EdgeInsets::new(24.0, 12.0, 24.0, 36.0);

/// Visual metrics shared by built-in widgets for one interaction density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VisualMetrics {
    pub(crate) window_radius: f32,
    pub(crate) control_radius: f32,
    pub(crate) item_radius: f32,
    pub(crate) popover_radius: f32,
    pub(crate) border_width: f32,
    pub(crate) focus_stroke_width: f32,
    pub(crate) keyboard_focus_stroke_width: f32,
    pub(crate) minimum_control_height: f32,
    pub(crate) navigation_indicator_width: f32,
    pub(crate) navigation_item_height: f32,
    pub(crate) tab_indicator_height: f32,
    pub(crate) tab_bar_height: f32,
    pub(crate) scrollbar_thickness: f32,
    pub(crate) scrollbar_inset: f32,
    pub(crate) scrollbar_min_thumb_length: f32,
    pub(crate) slider_height: f32,
    pub(crate) slider_thumb_diameter: f32,
    pub(crate) slider_track_thickness: f32,
    pub(crate) toggle_width: f32,
    pub(crate) toggle_height: f32,
    pub(crate) toggle_thumb_diameter: f32,
    pub(crate) toggle_thumb_inset: f32,
    pub(crate) chrome_title_font_size: f32,
    pub(crate) chrome_titlebar_height: f32,
    pub(crate) chrome_control_size: f32,
    pub(crate) chrome_control_margin: f32,
}

const DESKTOP_VISUAL_METRICS: VisualMetrics = VisualMetrics {
    window_radius: 10.0,
    control_radius: 12.0,
    item_radius: 4.0,
    popover_radius: 8.0,
    border_width: 1.0,
    focus_stroke_width: 1.5,
    keyboard_focus_stroke_width: 2.0,
    minimum_control_height: 24.0,
    navigation_indicator_width: 3.0,
    navigation_item_height: 40.0,
    tab_indicator_height: 0.0,
    tab_bar_height: 36.0,
    scrollbar_thickness: 6.0,
    scrollbar_inset: 3.0,
    scrollbar_min_thumb_length: 24.0,
    slider_height: 20.0,
    slider_thumb_diameter: 16.0,
    slider_track_thickness: 4.0,
    toggle_width: 36.0,
    toggle_height: 20.0,
    toggle_thumb_diameter: 16.0,
    toggle_thumb_inset: 2.0,
    chrome_title_font_size: 14.0,
    chrome_titlebar_height: 32.0,
    chrome_control_size: 18.0,
    chrome_control_margin: 8.0,
};

/// Tonal surface hierarchy shared by built-in widgets and containers.
///
/// The hierarchy describes containment, not interaction state or elevation.
/// Raised and floating effects are applied separately so selected navigation
/// rows and tabs never accidentally acquire depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceRole {
    /// The application's base content plane.
    Canvas,
    /// Persistent structural chrome such as sidebars and tab bars.
    Structural,
    /// A grouped region within the current content plane.
    Section,
    /// Transient content such as menus and popovers.
    Floating,
    /// Modal content such as dialogs and sheets.
    Overlay,
}

/// Visual elevation independent from a surface's tonal role.
///
/// `Flat` is the default for structural and section surfaces. Applications
/// opt into depth only where the interaction model requires it: raised cards,
/// transient floating content, or modal overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ElevationRole {
    /// No shadow. Used by canvas, structural, and ordinary section surfaces.
    #[default]
    Flat,
    /// A card-like surface resting just above its parent plane.
    Raised,
    /// An ordinary top-level application window.
    Window,
    /// Menus, popovers, and expanded selects.
    Floating,
    /// Dialogs and modal sheets.
    Overlay,
}

/// Shared appearance policy for navigation, tab bars and application headers.
/// Geometry and content-safe-area reservations remain owned by each component.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChromeStyle {
    /// Shared glass material and inset navigation/selection treatment.
    #[default]
    BubbleGlass,
    /// Original solid surfaces and edge-to-edge navigation treatment.
    Simple,
}

/// An in-app backdrop material shared by controls and surfaces.
///
/// The renderer samples content already painted behind the shape, blurs it,
/// and applies a uniform tint. Refractive quality also displaces backdrop
/// samples near curved edges and adds a directional rim reflection. Foreground
/// content remains sharp. This does not sample the operating-system desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassMaterial {
    /// Logical blur kernel support radius, not Gaussian sigma.
    pub blur_radius: f32,
    /// Uniform translucent color applied after the backdrop is filtered.
    pub tint: Color,
}

impl GlassMaterial {
    /// Change diffusion in logical pixels (not Gaussian sigma).
    /// Refractive quality uses a shorter kernel to preserve background detail.
    /// Negative or non-finite input disables blur; renderers bound large kernels.
    pub fn blur_radius(mut self, radius: f32) -> Self {
        self.blur_radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Replace the tint, including its alpha. Foreground content stays sharp.
    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = tint;
        self
    }

    /// Set tint opacity in 0..=1, without fading the foreground or the rim.
    /// Zero leaves clear glass; one hides the backdrop under an opaque tint.
    /// TintOnly quality retains its readability floor of 0.88.
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.tint.a = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }

    /// A readable light/dark semantic material for buttons and menus.
    pub fn regular() -> Self {
        Self {
            blur_radius: 18.0,
            tint: ColorPalette::current().surface().with_opacity(0.64),
        }
    }

    /// Neutral button face that stays visible on a plain canvas while retaining
    /// the shared backdrop blur. This does not change menu or thumb materials.
    pub fn button() -> Self {
        let palette = ColorPalette::current();
        let tint = match palette.scheme() {
            crate::color::ColorScheme::Light => palette.button_background().darken(0.035),
            crate::color::ColorScheme::Dark => palette.button_background().lighten(0.035),
        };
        Self {
            tint: tint.with_opacity(0.78),
            ..Self::regular()
        }
    }

    /// Denser, softly toned editing surface. The neutral tint keeps its bounds
    /// legible even over a plain white canvas without adding an outline.
    pub fn editing() -> Self {
        Self {
            tint: ColorPalette::current()
                .button_background()
                .with_opacity(0.78),
            ..Self::regular()
        }
    }

    /// Small interactive face; a shorter kernel keeps thumb work bounded.
    ///
    /// It is light in both schemes: a dark one is lost on a dark track, where
    /// no shadow shows its edge either.
    pub fn thumb() -> Self {
        let palette = ColorPalette::current();
        let tint = match palette.scheme() {
            crate::color::ColorScheme::Light => palette.surface().with_opacity(0.72),
            // Less of the track shows through, which would darken it.
            crate::color::ColorScheme::Dark => palette.text_primary().with_opacity(0.9),
        };
        Self {
            blur_radius: 6.0,
            tint,
        }
    }

    /// Floating menu or popover: retain background structure near the rim
    /// while keeping a neutral wash behind its text.
    pub fn floating() -> Self {
        Self {
            blur_radius: 8.0,
            tint: ColorPalette::current().surface().with_opacity(0.52),
        }
    }

    /// Reading surface for menus and selection lists. A denser neutral tint
    /// separates short labels from text and controls behind the popup.
    pub fn menu() -> Self {
        let panel = Self::panel();
        Self {
            tint: panel.tint.with_opacity(panel.tint.a + 0.06),
            ..panel
        }
    }

    /// Reading surface for alerts, sheets, popovers and toasts: what is behind
    /// shows as soft shapes and colors.
    pub fn panel() -> Self {
        Self {
            blur_radius: 24.0,
            tint: ColorPalette::current().surface().with_opacity(0.6),
        }
    }

    /// Keep the editing face stable while focus is painted as a separate ring.
    /// Retained for source compatibility with material customization code.
    pub fn focused_editor(self) -> Self {
        self
    }

    /// Construct an explicitly configured material.
    pub const fn new(blur_radius: f32, tint: Color) -> Self {
        Self { blur_radius, tint }
    }
}

/// The material of a view. The presets are colored by the palette around the
/// view, so they are looked up where it is shown and not where it is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Glass {
    Regular,
    Button,
    Editing,
    Floating,
    Panel,
    Custom(GlassMaterial),
}

impl Glass {
    pub(crate) fn current(self) -> GlassMaterial {
        match self {
            Self::Regular => GlassMaterial::regular(),
            Self::Button => GlassMaterial::button(),
            Self::Editing => GlassMaterial::editing(),
            Self::Floating => GlassMaterial::floating(),
            Self::Panel => GlassMaterial::panel(),
            Self::Custom(material) => material,
        }
    }
}

impl From<GlassMaterial> for Glass {
    fn from(material: GlassMaterial) -> Self {
        Self::Custom(material)
    }
}

impl Default for GlassMaterial {
    fn default() -> Self {
        Self::regular()
    }
}

/// The accent of a control that is disabled: the same, but faint.
pub(crate) fn disabled_accent(color: Color) -> Color {
    color.with_opacity(color.a * 0.4)
}

pub(crate) fn paint_glass_material(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    material: GlassMaterial,
) {
    paint_glass_material_with_blur(ctx, rect, radius, material, material.blur_radius * 0.14);
}

/// Menus and lists of options, in the look that the views around them ask for.
pub(crate) fn paint_menu_material(ctx: &mut PaintContext<'_>, rect: Rect, radius: f32) {
    match PanelStyle::current().map(|style| style.face) {
        None => paint_reading_material(ctx, rect, radius, GlassMaterial::menu()),
        Some(Face::Glass(glass)) => paint_reading_material(ctx, rect, radius, glass.current()),
        Some(Face::Solid(color)) => {
            ctx.fill_rounded_rect(rect, radius_for(rect, radius), color.current());
        }
    }
}

/// What the menus of a separate window, which cannot be seen through, are
/// filled with.
pub(crate) fn opaque_menu_fill() -> Color {
    let color = match PanelStyle::current().map(|style| style.face) {
        None => GlassMaterial::menu().tint,
        Some(Face::Glass(glass)) => glass.current().tint,
        Some(Face::Solid(color)) => color.current(),
    };
    color.with_opacity(1.0)
}

/// Text on it covers arbitrary other text, so retain more diffusion than a
/// navigation lens even in Refractive quality. The rim is the shared one.
pub(crate) fn paint_reading_material(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    material: GlassMaterial,
) {
    paint_glass_material_with_blur(ctx, rect, radius, material, material.blur_radius * 0.75);
}

fn paint_glass_material_with_blur(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    material: GlassMaterial,
    refractive_blur_radius: f32,
) {
    match crate::glass::glass_quality() {
        crate::glass::GlassQuality::TintOnly => ctx.fill_rounded_rect(
            rect,
            radius_for(rect, radius),
            material.tint.with_opacity(material.tint.a.max(0.88)),
        ),
        crate::glass::GlassQuality::Frosted => ctx.backdrop_filter_rounded_rect(
            rect,
            radius_for(rect, radius),
            material.blur_radius,
            material.tint,
        ),
        crate::glass::GlassQuality::Refractive => ctx.refractive_glass_rounded_rect(
            rect,
            radius_for(rect, radius),
            refractive_blur_radius,
            material.tint,
            1.0,
        ),
    }
}

impl ElevationRole {
    /// Return the paint space required outside an elevated surface's layout
    /// bounds.
    ///
    /// Top-level transparent windows can add these insets around their visible
    /// surface so the semantic shadow is not clipped by the platform surface.
    ///
    /// # Returns
    ///
    /// The conservative logical-pixel outsets for this elevation role.
    pub const fn paint_outsets(self) -> EdgeInsets {
        elevation_outsets(self)
    }
}

pub(crate) fn metrics() -> VisualMetrics {
    metrics_for_mode(current_input_environment().interaction_mode())
}

const fn metrics_for_mode(mode: InteractionMode) -> VisualMetrics {
    match mode {
        InteractionMode::Pointer => DESKTOP_VISUAL_METRICS,
        // Posture changes structure, not the visual scale of every control.
        // Touch hit regions can be expanded by individual interactive views
        // without changing titlebar, tab, scrollbar, or content geometry.
        InteractionMode::Touch => DESKTOP_VISUAL_METRICS,
    }
}

pub(crate) fn surface_color(palette: &ColorPalette, role: SurfaceRole) -> Color {
    match role {
        SurfaceRole::Canvas => palette.background(),
        SurfaceRole::Structural => palette.background_secondary(),
        SurfaceRole::Section => palette.background_tertiary(),
        SurfaceRole::Floating | SurfaceRole::Overlay => palette.surface(),
    }
}

pub(crate) fn surface_radius(role: SurfaceRole) -> f32 {
    match role {
        SurfaceRole::Canvas | SurfaceRole::Structural => 0.0,
        SurfaceRole::Section | SurfaceRole::Floating => metrics().popover_radius,
        SurfaceRole::Overlay => 10.0,
    }
}

/// Shared control typography and spacing. Keep chrome density independent.
pub(crate) const CONTROL_FONT_SIZE: f32 = 14.0;
/// Natural form-control size; explicit widget padding and frames take precedence.
pub(crate) fn control_height() -> f32 {
    match current_input_environment().interaction_mode() {
        InteractionMode::Pointer => 28.0,
        InteractionMode::Touch => 36.0,
    }
}

/// Room for a finger in touch mode, around something that can look smaller.
pub(crate) fn touch_target(size: f32) -> f32 {
    match current_input_environment().interaction_mode() {
        InteractionMode::Pointer => size,
        InteractionMode::Touch => size.max(44.0),
    }
}

pub(crate) fn control_padding(explicit: Option<f32>) -> EdgeInsets {
    if let Some(padding) = explicit {
        return EdgeInsets::new(padding, padding, padding, padding);
    }
    match current_input_environment().interaction_mode() {
        InteractionMode::Pointer => EdgeInsets::new(8.0, 4.0, 8.0, 4.0),
        InteractionMode::Touch => EdgeInsets::new(10.0, 8.0, 10.0, 8.0),
    }
}
pub(crate) const CONTROL_GAP: f32 = 8.0;

pub(crate) fn control_text_y(height: f32, font_size: f32) -> f32 {
    // Like Qt's single-line AlignVCenter: center ascent + descent, then place
    // the baseline. Leading belongs between lines, not around a control label.
    let metrics = crate::graphics::font_metrics_sized(font_size);
    metrics.centered_baseline(height) - metrics.ascent
}

pub(crate) fn control_fill(palette: &ColorPalette, hovered: bool, pressed: bool) -> Color {
    let fill = palette.button_background();
    if pressed {
        fill.darken(0.08)
    } else if hovered {
        fill.darken(0.035)
    } else {
        fill
    }
}

pub(crate) fn control_focus(ctx: &mut PaintContext<'_>, rect: Rect, palette: &ColorPalette) {
    let color = match palette.scheme() {
        crate::color::ColorScheme::Light => focus_highlight(palette).with_opacity(0.40),
        crate::color::ColorScheme::Dark => {
            focus_highlight(palette).lighten(0.22).with_opacity(0.52)
        }
    };
    focus_indicator(ctx, rect, color);
}

/// An inset, rounded focus ring. It follows the material contour without
/// changing layout, painting outside the hit box, or tinting the face.
pub(crate) fn focus_indicator(ctx: &mut PaintContext<'_>, rect: Rect, tint: Color) {
    let radius = radius_for(rect, metrics().control_radius);
    ctx.stroke_rounded_rect(rect, radius, metrics().focus_stroke_width, tint);
}

/// Show where Tab has moved to: on the edge of a control with this `face`, or
/// around one that leaves the color of the window visible.
pub(crate) fn keyboard_focus(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    face: Option<Color>,
) {
    let palette = ColorPalette::current();
    let primary = palette.primary();
    let width = metrics().keyboard_focus_stroke_width;
    let radius = radius_for(rect, radius);
    let is_primary = face.is_some_and(|face| {
        face.a > 0.5
            && (face.r - primary.r).abs() + (face.g - primary.g).abs() + (face.b - primary.b).abs()
                < 0.6
    });
    if is_primary {
        // Inside, since the window may be as light as this line.
        let inset = 2.0;
        let rect = Rect::from_xywh(
            rect.left() + inset,
            rect.top() + inset,
            (rect.size.width - 2.0 * inset).max(0.0),
            (rect.size.height - 2.0 * inset).max(0.0),
        );
        let color = Color::WHITE.with_opacity(0.9);
        ctx.stroke_rounded_rect(rect, (radius - inset).max(0.0), width, color);
    } else {
        ctx.stroke_rounded_rect(rect, radius, width, primary);
    }
}

/// Match focus contrast to an explicitly supplied light or dark glass face.
pub(crate) fn glass_control_focus(ctx: &mut PaintContext<'_>, rect: Rect, material: GlassMaterial) {
    let luminance = material.tint.r * 0.2126 + material.tint.g * 0.7152 + material.tint.b * 0.0722;
    let palette = if luminance < 0.5 {
        ColorPalette::dark()
    } else {
        ColorPalette::light()
    };
    control_focus(ctx, rect, &palette);
}

/// Explicit-color compatibility surface. It is a uniform fill, not simulated glass.
/// Built-in default materials use `paint_glass_material` instead.
pub(crate) fn glass_control_surface(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    fill: Color,
    border: Color,
    pressed: bool,
) {
    let radius = radius_for(rect, metrics().control_radius);
    ctx.fill_rounded_rect(
        rect,
        radius,
        if pressed { fill.darken(0.035) } else { fill },
    );
    if border.a > 0.0 {
        ctx.stroke_rounded_rect(
            rect,
            radius,
            metrics().border_width,
            border.with_opacity(border.a * 0.7),
        );
    }
}

pub(crate) fn focus_highlight(palette: &ColorPalette) -> Color {
    palette.primary()
}

pub(crate) fn radius_for(rect: Rect, radius: f32) -> f32 {
    radius
        .max(0.0)
        .min(rect.size.width.max(0.0) * 0.5)
        .min(rect.size.height.max(0.0) * 0.5)
}

pub(crate) fn fill_control(ctx: &mut PaintContext<'_>, rect: Rect, color: Color) {
    ctx.fill_rounded_rect(rect, radius_for(rect, metrics().control_radius), color);
}

pub(crate) fn stroke_control(ctx: &mut PaintContext<'_>, rect: Rect, width: f32, color: Color) {
    ctx.stroke_rounded_rect(
        rect,
        radius_for(rect, metrics().control_radius),
        width,
        color,
    );
}

pub(crate) fn raised_control_surface(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    fill: Color,
    border: Color,
    pressed: bool,
) {
    glass_control_surface(ctx, rect, fill, border, pressed);
}

pub(crate) fn fill_raised_surface(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    fill: Color,
    pressed: bool,
) {
    ctx.fill_rounded_rect(
        rect,
        radius_for(rect, radius),
        if pressed { fill.darken(0.035) } else { fill },
    );
}

pub(crate) fn chrome_surface(ctx: &mut PaintContext<'_>, rect: Rect, fill: Color) {
    ctx.fill_rect(rect, fill);
}

pub(crate) fn text_selection_highlight(accent: Color, surface: Color) -> Color {
    accent
        .lighten(TEXT_SELECTION_TINT_LIFT)
        .with_opacity(TEXT_SELECTION_MIX)
        .blend_over(surface)
}

/// The highlight of a selected item. It is translucent, since the items do not
/// know what they are on: a window is not as dark as the background color.
pub(crate) fn selected_item_tint(accent: Color) -> Color {
    accent
        .lighten(SELECTED_ITEM_TINT_LIFT)
        .with_opacity(SELECTED_ITEM_MIX)
}

#[cfg(test)]
fn selected_item_surface(accent: Color, surface: Color) -> Color {
    selected_item_tint(accent).blend_over(surface)
}

pub(crate) const fn elevation_outsets(elevation: ElevationRole) -> EdgeInsets {
    match elevation {
        ElevationRole::Flat => EdgeInsets::ZERO,
        ElevationRole::Raised => RAISED_OUTSETS,
        ElevationRole::Window => WINDOW_OUTSETS,
        ElevationRole::Floating => FLOATING_OUTSETS,
        ElevationRole::Overlay => OVERLAY_OUTSETS,
    }
}

pub(crate) fn elevation_shadow(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    shadow: Color,
    elevation: ElevationRole,
) {
    let radius = radius_for(rect, radius);
    for_each_elevation_shadow(shadow, elevation, |offset, blur, spread, color| {
        ctx.draw_rounded_rect_shadow(rect, radius, offset, blur, spread, color);
    });
}

/// The shadow of something that is seen through. Its middle would show as gray.
pub(crate) fn glass_shadow(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    shadow: Color,
    elevation: ElevationRole,
) {
    // The corners of the hole have to stay below the rounded ones.
    let inset = radius_for(rect, radius) * 0.3 + 1.0;
    let hole = rect.inset(EdgeInsets::all(inset));
    if elevation == ElevationRole::Flat || hole.size.width <= 0.0 || hole.size.height <= 0.0 {
        return elevation_shadow(ctx, rect, radius, shadow, elevation);
    }
    let outsets = elevation_outsets(elevation);
    let (left, right) = (rect.left() - outsets.left, rect.right() + outsets.right);
    let (top, bottom) = (rect.top() - outsets.top, rect.bottom() + outsets.bottom);
    for (x, y, end_x, end_y) in [
        (left, top, right, hole.top()),
        (left, hole.top(), hole.left(), hole.bottom()),
        (hole.right(), hole.top(), right, hole.bottom()),
        (left, hole.bottom(), right, bottom),
    ] {
        ctx.push_clip(Rect::from_xywh(x, y, end_x - x, end_y - y));
        elevation_shadow(ctx, rect, radius, shadow, elevation);
        ctx.pop_clip();
    }
}

pub(crate) fn cached_elevation_shadow(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    radius: f32,
    shadow: Color,
    elevation: ElevationRole,
) {
    let radius = radius_for(rect, radius);
    for_each_elevation_shadow(shadow, elevation, |offset, blur, spread, color| {
        for (index, weight) in CACHED_SHADOW_LAYER_WEIGHTS.iter().enumerate() {
            let distance = (CACHED_SHADOW_LAYER_WEIGHTS.len() - index - 1) as f32
                / (CACHED_SHADOW_LAYER_WEIGHTS.len() - 1) as f32;
            let expansion = spread + blur.max(0.0) * distance;
            let shadow_rect = Rect::from_xywh(
                rect.origin.x + offset.dx - expansion,
                rect.origin.y + offset.dy - expansion,
                rect.size.width + expansion * 2.0,
                rect.size.height + expansion * 2.0,
            );
            ctx.fill_rounded_rect(
                shadow_rect,
                (radius + expansion).max(0.0),
                color.with_opacity(color.a * *weight),
            );
        }
    });
}

fn for_each_elevation_shadow(
    shadow: Color,
    elevation: ElevationRole,
    mut draw: impl FnMut(Offset, f32, f32, Color),
) {
    match elevation {
        ElevationRole::Flat => {}
        ElevationRole::Raised => {
            draw(
                RAISED_SHADOW_OFFSET,
                RAISED_SHADOW_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * RAISED_SHADOW_OPACITY),
            );
        }
        ElevationRole::Window => {
            draw(
                WINDOW_AMBIENT_OFFSET,
                WINDOW_AMBIENT_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * WINDOW_AMBIENT_OPACITY),
            );
            draw(
                WINDOW_KEY_OFFSET,
                WINDOW_KEY_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * WINDOW_KEY_OPACITY),
            );
        }
        ElevationRole::Floating => {
            draw(
                FLOATING_AMBIENT_OFFSET,
                FLOATING_AMBIENT_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * FLOATING_AMBIENT_OPACITY),
            );
            draw(
                FLOATING_KEY_OFFSET,
                FLOATING_KEY_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * FLOATING_KEY_OPACITY),
            );
        }
        ElevationRole::Overlay => {
            draw(
                OVERLAY_AMBIENT_OFFSET,
                OVERLAY_AMBIENT_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * OVERLAY_AMBIENT_OPACITY),
            );
            draw(
                OVERLAY_KEY_OFFSET,
                OVERLAY_KEY_BLUR,
                0.0,
                shadow.with_opacity(shadow.a * OVERLAY_KEY_OPACITY),
            );
        }
    }
}

pub(crate) fn floating_shadow(ctx: &mut PaintContext<'_>, rect: Rect, radius: f32, shadow: Color) {
    glass_shadow(ctx, rect, radius, shadow, ElevationRole::Floating);
}

pub(crate) fn popover_surface(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    fill: Color,
    border: Color,
    shadow: Color,
) {
    let metrics = metrics();
    let radius = radius_for(rect, metrics.popover_radius);
    elevation_shadow(ctx, rect, radius, shadow, ElevationRole::Floating);
    ctx.fill_rounded_rect(rect, radius, fill);
    ctx.stroke_rounded_rect(rect, radius, metrics.border_width, border);
}

pub(crate) fn item_highlight(ctx: &mut PaintContext<'_>, rect: Rect, color: Color) {
    ctx.fill_rounded_rect(rect, radius_for(rect, metrics().item_radius), color);
}

/// The part of a slider or progress bar that is not filled.
pub(crate) fn track_color(palette: &ColorPalette) -> Color {
    palette
        .text_primary()
        .with_opacity(0.13)
        .blend_over(surface_color(palette, SurfaceRole::Section))
}

pub(crate) fn track(ctx: &mut PaintContext<'_>, rect: Rect, color: Color) {
    ctx.fill_rounded_rect(
        rect,
        radius_for(rect, rect.size.height.max(0.0) * 0.5),
        color,
    );
}

pub(crate) fn control_thumb(
    ctx: &mut PaintContext<'_>,
    center: crate::geometry::Point,
    radius: f32,
    fill: Color,
    border: Color,
) {
    let radius = radius.max(0.0);
    if border.a > 0.0 {
        ctx.fill_circle(center, radius, border);
    }
    ctx.fill_circle(center, (radius - metrics().border_width).max(0.0), fill);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;
    use crate::renderer::PaintCommand;

    #[test]
    fn tablet_posture_does_not_blanket_scale_visual_metrics() {
        let desktop = metrics_for_mode(InteractionMode::Pointer);
        let touch = metrics_for_mode(InteractionMode::Touch);

        assert_eq!(touch, desktop);
        assert_eq!(touch.chrome_titlebar_height, 32.0);
        assert_eq!(touch.minimum_control_height, 24.0);
    }

    #[test]
    fn inline_control_primitives_use_shared_radius_and_hairline() {
        let rect = Rect::from_xywh(0.0, 0.0, 80.0, 28.0);
        let mut ctx = PaintContext::new();
        fill_control(&mut ctx, rect, Color::WHITE);
        stroke_control(&mut ctx, rect, metrics().border_width, Color::BLACK);
        let expected = metrics();

        let [
            PaintCommand::FillRoundedRect { corner_radius, .. },
            PaintCommand::StrokeRoundedRect {
                corner_radius: stroke_radius,
                stroke_width,
                ..
            },
        ] = ctx.commands()
        else {
            panic!("expected rounded fill and stroke");
        };
        assert_eq!(*corner_radius, expected.control_radius);
        assert_eq!(*stroke_radius, expected.control_radius);
        assert_eq!(*stroke_width, expected.border_width);
    }

    #[test]
    fn track_is_a_capsule_even_when_short() {
        let rect = Rect::from_xywh(0.0, 0.0, 100.0, 4.0);
        let mut ctx = PaintContext::new();
        track(&mut ctx, rect, Color::BLACK);

        let [PaintCommand::FillRoundedRect { corner_radius, .. }] = ctx.commands() else {
            panic!("expected rounded track fill");
        };
        assert_eq!(*corner_radius, 2.0);
    }

    #[test]
    fn standard_control_uses_a_single_surface_edge_without_drawn_highlights() {
        let rect = Rect::from_xywh(0.0, 0.0, 100.0, 36.0);
        let fill = Color::gray(0.9);
        let mut ctx = PaintContext::new();
        raised_control_surface(&mut ctx, rect, fill, Color::BLACK, false);
        assert!(matches!(
            ctx.commands()[0],
            PaintCommand::FillRoundedRect { .. }
        ));
        assert_eq!(ctx.commands().len(), 2);
        assert!(
            matches!(ctx.commands()[1], PaintCommand::StrokeRoundedRect { color, .. } if color.r == 0.0)
        );
    }

    #[test]
    fn focus_ring_follows_control_contour_without_changing_face_or_bounds() {
        let rect = Rect::from_xywh(0.0, 0.0, 120.0, 36.0);
        let mut ctx = PaintContext::new();
        control_focus(&mut ctx, rect, &ColorPalette::light());
        let [
            PaintCommand::StrokeRoundedRect {
                rect: bounds,
                corner_radius,
                stroke_width,
                color,
            },
        ] = ctx.commands()
        else {
            panic!("focus must be a rounded ring, not a face fill or underline");
        };
        assert_eq!(*bounds, rect);
        assert_eq!(*corner_radius, metrics().control_radius);
        assert_eq!(*stroke_width, 1.5);
        assert_eq!(color.a, 0.40);
        assert_eq!(
            GlassMaterial::editing().focused_editor(),
            GlassMaterial::editing()
        );
    }

    #[test]
    fn floating_surface_uses_shared_shadow_stack_and_outsets() {
        let rect = Rect::from_xywh(20.0, 20.0, 180.0, 120.0);
        let mut ctx = PaintContext::new();
        popover_surface(
            &mut ctx,
            rect,
            Color::WHITE,
            Color::gray(0.8),
            Color::rgba_f32(0.0, 0.0, 0.0, 0.1),
        );

        assert!(matches!(
            ctx.commands()[0],
            PaintCommand::DrawRoundedRectShadow { .. }
        ));
        assert!(matches!(
            ctx.commands()[1],
            PaintCommand::DrawRoundedRectShadow { .. }
        ));
        assert!(matches!(
            ctx.commands()[2],
            PaintCommand::FillRoundedRect { .. }
        ));
        assert!(matches!(
            ctx.commands()[3],
            PaintCommand::StrokeRoundedRect { .. }
        ));
        assert_eq!(
            elevation_outsets(ElevationRole::Floating),
            EdgeInsets::new(10.0, 6.0, 10.0, 14.0)
        );
    }

    #[test]
    fn cached_window_shadow_flattens_the_gpu_stack_once() {
        let rect = Rect::from_xywh(20.0, 20.0, 180.0, 120.0);
        let mut ctx = PaintContext::new();
        cached_elevation_shadow(
            &mut ctx,
            rect,
            10.0,
            Color::rgba_f32(0.0, 0.0, 0.0, 0.2),
            ElevationRole::Window,
        );

        assert_eq!(ctx.commands().len(), CACHED_SHADOW_LAYER_WEIGHTS.len() * 2);
        assert!(
            ctx.commands()
                .iter()
                .all(|command| matches!(command, PaintCommand::FillRoundedRect { .. }))
        );
    }

    #[test]
    fn text_selection_uses_a_light_accent_wash() {
        let accent = Color::rgb_f32(0.82, 0.15, 0.15);
        let selection = text_selection_highlight(accent, Color::WHITE);
        let expected = accent
            .lighten(0.12)
            .with_opacity(0.24)
            .blend_over(Color::WHITE);

        assert_eq!(selection, expected);
        assert_eq!(selection.a, 1.0);
        assert!(selection.r - selection.g > 0.15);
    }

    #[test]
    fn surface_levels_follow_the_semantic_tonal_hierarchy() {
        let palette = ColorPalette::default();

        assert_eq!(
            surface_color(&palette, SurfaceRole::Canvas),
            palette.background()
        );
        assert_eq!(
            surface_color(&palette, SurfaceRole::Structural),
            palette.background_secondary()
        );
        assert_eq!(
            surface_color(&palette, SurfaceRole::Section),
            palette.background_tertiary()
        );
        assert_eq!(
            surface_color(&palette, SurfaceRole::Floating),
            palette.surface()
        );
    }

    #[test]
    fn sections_and_tracks_differ_from_the_window_around_them() {
        for palette in [ColorPalette::light(), ColorPalette::dark()] {
            let apart = |color: Color, from: Color| {
                [(color.r, from.r), (color.g, from.g), (color.b, from.b)]
                    .into_iter()
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f32::max)
            };
            let window = palette.color(crate::color::SystemColor::WindowBackground);
            let section = surface_color(&palette, SurfaceRole::Section);
            assert!(apart(section, window) > 0.03, "{section:?} on {window:?}");
            for ground in [window, section, palette.surface()] {
                assert!(apart(track_color(&palette), ground) > 0.08, "{ground:?}");
            }
        }
    }

    #[test]
    fn selected_item_surface_is_lighter_than_text_selection() {
        let palette = ColorPalette::default();
        let surface = surface_color(&palette, SurfaceRole::Floating);
        let item = selected_item_surface(palette.primary(), surface);
        let text = text_selection_highlight(palette.primary(), surface);

        assert_eq!(item.a, 1.0);
        assert!(item.g > text.g);
        assert!(item.r - item.g > 0.08);
    }

    #[test]
    fn compact_controls_share_a_twenty_pixel_visual_height() {
        let metrics = metrics();

        assert_eq!(metrics.toggle_height, metrics.slider_height);
        assert!(metrics.toggle_width > metrics.toggle_height);
        assert!(metrics.toggle_thumb_diameter < metrics.toggle_height);
        assert!(metrics.slider_thumb_diameter < metrics.slider_height);
    }

    #[test]
    fn focus_highlight_is_a_light_opaque_primary_tint() {
        let palette = ColorPalette::default();
        let highlight = focus_highlight(&palette);

        assert_eq!(highlight, palette.primary());
        assert_eq!(highlight.a, 1.0);
        assert!(highlight.r > highlight.g);
    }
}
