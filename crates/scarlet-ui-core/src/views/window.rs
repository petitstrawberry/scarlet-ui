//! Window View - Top-level window container with decorations
//!
//! Window is a View that provides window-level decorations including:
//! - Title bar with close, maximize, minimize buttons
//! - Window border
//! - Proper event handling for window controls
//! - Content area for child views

#![allow(deprecated)]

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use super::modal::LayerKind;
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRole,
};
use crate::buffer::Buffer;
use crate::color::{AdaptiveColor, Color, ColorPalette, ColorScheme, SystemColor};
use crate::element::{
    Element, ElementId, ElementRenderObject, LayoutConstraints, UpdateResult, WindowSizeLimits,
};
use crate::environment::{self, Values};
use crate::geometry::{EdgeInsets, Point, Rect, SafeAreaEdges, Size};
use crate::menu_model::MenuBarModel;
use crate::pipeline::{MountContext, PipelineId};
use crate::platform::{WindowDecoration, WindowFrame, WindowPlacement, WindowTitleBar};
use crate::renderer::{DisplayList, PaintContext};
use crate::state::Listenable;
use crate::view::View;
use crate::views::style::{self, ElevationRole};

/// Window types (matching sws_protocol::window_types)
pub mod window_type {
    pub const NORMAL: u32 = 0;
    pub const ALWAYS_ON_TOP: u32 = 1;
    pub const TASKBAR: u32 = 2;
    pub const DESKTOP: u32 = 3;
    pub const IME_POPUP: u32 = 4;
}

/// Window information
#[derive(Clone)]
pub struct WindowInfo {
    pub output_id: Option<u32>,
    pub app_id: String,
    pub title: String,
    pub size: Size,
    pub window_type: u32,
    pub menu_bar: Option<MenuBarModel>,
    pub focus_on_create: bool,
    pub active_on_focus: bool,
    pub background_color: Color,
    /// The colors that the content of the window is drawn with.
    pub palette: ColorPalette,
    pub opaque: bool,
    pub decoration: WindowDecoration,
    pub corner_radius: f32,
    pub placement: WindowPlacement,
    /// Non-interactive decoration between the surface and managed window geometry.
    pub window_geometry_insets: EdgeInsets,
    /// Shadow drawn around the managed window geometry.
    pub shadow_elevation: ElevationRole,
}

fn normalized_window_geometry_insets(insets: EdgeInsets) -> EdgeInsets {
    EdgeInsets::new(
        insets.left.max(0.0),
        insets.top.max(0.0),
        insets.right.max(0.0),
        insets.bottom.max(0.0),
    )
}

fn size_with_outsets(size: Size, outsets: EdgeInsets) -> Size {
    Size::new(
        size.width + outsets.left + outsets.right,
        size.height + outsets.top + outsets.bottom,
    )
}

impl WindowInfo {
    pub fn new(
        app_id: String,
        title: String,
        size: Size,
        window_type: u32,
        menu_bar: Option<MenuBarModel>,
        focus_on_create: bool,
        active_on_focus: bool,
        background_color: Color,
        opaque: bool,
        placement: WindowPlacement,
    ) -> Self {
        Self {
            output_id: None,
            app_id,
            title,
            size,
            window_type,
            menu_bar,
            focus_on_create,
            active_on_focus,
            background_color,
            palette: ColorPalette::current(),
            opaque,
            decoration: WindowDecoration::DEFAULT.resolved(),
            corner_radius: style::metrics().window_radius,
            placement,
            window_geometry_insets: EdgeInsets::ZERO,
            shadow_elevation: ElevationRole::Flat,
        }
    }

    pub const fn with_output(mut self, output: Option<u32>) -> Self {
        self.output_id = output;
        self
    }

    /// Override who owns the visible frame around this window.
    pub const fn with_decoration(mut self, decoration: WindowDecoration) -> Self {
        self.decoration = decoration;
        self
    }

    /// Override the radius used by ScarletUI's custom outer frame.
    pub fn with_corner_radius(mut self, corner_radius: f32) -> Self {
        self.corner_radius = corner_radius.max(0.0);
        self
    }

    /// Set non-interactive decoration around the managed window geometry.
    ///
    /// # Arguments
    ///
    /// * `insets` - Logical pixels reserved for effects such as a drop shadow.
    ///
    /// # Returns
    ///
    /// The updated window metadata.
    pub fn with_window_geometry_insets(mut self, insets: EdgeInsets) -> Self {
        self.window_geometry_insets = normalized_window_geometry_insets(insets);
        self
    }

    /// Set the semantic shadow drawn around the managed window geometry.
    ///
    /// # Arguments
    ///
    /// * `elevation` - Shadow role resolved by the window declaration.
    ///
    /// # Returns
    ///
    /// The updated window metadata.
    pub const fn with_shadow_elevation(mut self, elevation: ElevationRole) -> Self {
        self.shadow_elevation = elevation;
        self
    }

    /// Return the radius that applies to the rendered window surface.
    pub fn effective_corner_radius(&self) -> f32 {
        if self.decoration.frame.is_custom() || self.shadow_elevation != ElevationRole::Flat {
            self.corner_radius.max(0.0)
        } else {
            0.0
        }
    }

    /// Return whether the platform surface can be advertised as fully opaque.
    pub fn platform_surface_is_opaque(&self) -> bool {
        self.opaque
            && self.effective_corner_radius() <= 0.0
            && self.window_geometry_insets == EdgeInsets::ZERO
            && self.shadow_elevation == ElevationRole::Flat
    }

    /// Return the clear color behind the window's explicitly painted shape.
    pub fn surface_clear_color(&self) -> Color {
        if self.platform_surface_is_opaque() {
            self.background_color
        } else {
            Color::TRANSPARENT
        }
    }
}

/// Policy for a top-level ScarletUI window shadow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowShadow {
    /// Follow the selected platform backend's normal-window policy.
    #[default]
    PlatformDefault,
    /// Always draw ScarletUI's standard top-level window shadow.
    Enabled,
    /// Draw the supplied semantic elevation around the top-level body.
    Elevation(ElevationRole),
    /// Never add a standard top-level window shadow.
    Disabled,
}

/// Constants for window decorations (matching Scarlet_old design)
const TITLEBAR_CONTROL_COUNT: u32 = 3;
const WINDOW_BORDER_WIDTH: u32 = 1;

fn titlebar_height() -> u32 {
    style::metrics().chrome_titlebar_height as u32
}

fn close_button_size() -> u32 {
    style::metrics().chrome_control_size as u32
}

fn close_button_margin() -> u32 {
    style::metrics().chrome_control_margin as u32
}

fn title_text_top() -> f32 {
    let metrics = style::metrics();
    let text_height = crate::graphics::measure_text_sized("Mg", metrics.chrome_title_font_size).1;
    libm::floorf(((metrics.chrome_titlebar_height - text_height as f32) / 2.0).max(0.0))
}

/// Layout metrics for the content area inside a top-level window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowContentLayout {
    offset: Point,
    decoration_size: Size,
}

impl WindowContentLayout {
    /// Create content layout metrics for a window decoration mode.
    ///
    /// # Arguments
    ///
    /// * `decorated` - Whether the window has a titlebar and border.
    ///
    /// # Returns
    ///
    /// Content offset and total decoration size in ScarletUI logical pixels.
    pub fn new(decorated: bool) -> Self {
        if decorated {
            Self::for_decoration(WindowDecoration::CUSTOM)
        } else {
            Self::for_decoration(WindowDecoration::NONE)
        }
    }

    /// Create layout metrics for an explicit window decoration mode.
    pub fn for_decoration(decoration: WindowDecoration) -> Self {
        let border_width = if decoration.frame.is_custom() {
            WINDOW_BORDER_WIDTH as f32
        } else {
            0.0
        };
        let titlebar_height = if decoration.title_bar.is_custom() {
            style::metrics().chrome_titlebar_height
        } else {
            0.0
        };
        let top_border = if decoration.frame.is_custom() && !decoration.title_bar.is_custom() {
            border_width
        } else {
            0.0
        };
        Self {
            offset: Point::new(border_width, titlebar_height + top_border),
            decoration_size: Size::new(
                border_width * 2.0,
                titlebar_height + top_border + border_width,
            ),
        }
    }

    /// Get the content area's origin relative to the window origin.
    ///
    /// # Returns
    ///
    /// Content origin in ScarletUI logical pixels.
    pub const fn offset(&self) -> Point {
        self.offset
    }

    /// Get the total non-content size contributed by decorations.
    ///
    /// # Returns
    ///
    /// Horizontal and vertical decoration size in ScarletUI logical pixels.
    pub const fn decoration_size(&self) -> Size {
        self.decoration_size
    }
}

/// Window View - top-level window container
///
/// Window provides window-level properties like title, size, and decorations.
/// The content is a single View (use VStack/HStack for multiple children).
pub struct Window<V: View> {
    output_id: Option<u32>,
    content_safe_area_edges: SafeAreaEdges,
    app_id: String,
    title: String,
    size: Size,
    min_size: Option<Size>,
    max_size: Option<Size>,
    resizable: bool,
    movable: bool,
    decoration: WindowDecoration,
    corner_radius: f32,
    background_color: AdaptiveColor,
    colors: Vec<WindowColors>,
    opaque: bool,
    window_type: u32,
    menu_bar: Option<MenuBarModel>,
    focus_on_create: bool,
    active_on_focus: bool,
    placement: WindowPlacement,
    window_geometry_insets: EdgeInsets,
    shadow: WindowShadow,
    scene_key: Option<String>,
    remembered_frame: Option<String>,
    opens_at_launch: bool,
    content: V,
}

/// A change of the colors in a window.
#[derive(Clone)]
enum WindowColors {
    Scheme(ColorScheme),
    SystemScheme,
    Palette(Rc<ColorPalette>),
    Palettes(Rc<(ColorPalette, ColorPalette)>),
    Tint(AdaptiveColor),
    Panels(crate::views::SurfaceStyle),
}

pub trait WindowViewInfo {
    /// Edges handled by Window before laying out its content.
    fn content_safe_area_edges(&self) -> SafeAreaEdges {
        SafeAreaEdges::ALL
    }
    /// What surrounds the content and the frame of the window, given what
    /// surrounds the window.
    #[doc(hidden)]
    fn environment(&self, outer: Values) -> Values {
        outer
    }

    /// Return window metadata used by the platform window.
    ///
    /// # Returns
    ///
    /// Window metadata such as title, size, type, menu bar, and background color.
    fn window_info(&self) -> WindowInfo;

    /// Return size limits advertised for the platform window.
    ///
    /// # Returns
    ///
    /// Minimum and maximum window sizes plus the resizable flag.
    fn window_size_limits(&self) -> WindowSizeLimits;

    /// The key under which the window keeps its size and position.
    fn remembered_frame(&self) -> Option<&str> {
        None
    }

    /// Return the selected owner of the visible window frame.
    ///
    /// # Returns
    ///
    /// The frame mode used by the platform and ScarletUI render tree.
    fn window_decoration(&self) -> WindowDecoration {
        WindowDecoration::DEFAULT.resolved()
    }

    /// Return whether ScarletUI draws the titlebar.
    fn uses_custom_title_bar(&self) -> bool {
        self.window_decoration().title_bar.is_custom()
    }

    /// Return whether ScarletUI draws the outer frame.
    fn uses_custom_frame(&self) -> bool {
        self.window_decoration().frame.is_custom()
    }

    /// Return whether the window has either custom or system decorations.
    fn is_decorated(&self) -> bool {
        self.window_decoration().is_visible()
    }

    /// Return the content view hosted by this window.
    ///
    /// # Returns
    ///
    /// The content view when this value represents an actual `Window`.
    fn content_view(&self) -> Option<&dyn View> {
        None
    }

    /// Return whether the window can be resized.
    ///
    /// # Returns
    ///
    /// `true` when resize actions should be accepted.
    fn is_resizable(&self) -> bool {
        false
    }

    /// Return whether the window can be moved.
    ///
    /// # Returns
    ///
    /// `true` when titlebar drag actions should be accepted.
    fn is_movable(&self) -> bool {
        true
    }
}

impl<V: View> Window<V> {
    /// Create a new Window with content
    pub fn new(title: impl Into<String>, content: V) -> Self {
        let title_str = title.into();
        Self {
            content_safe_area_edges: SafeAreaEdges::ALL,
            app_id: String::from("com.example.scarletui"),
            title: title_str,
            size: Size::new(800.0, 600.0),
            min_size: None,
            max_size: None,
            resizable: true,
            movable: true,
            decoration: WindowDecoration::DEFAULT,
            corner_radius: style::metrics().window_radius,
            background_color: SystemColor::WindowBackground.into(),
            colors: Vec::new(),
            opaque: true,
            window_type: window_type::NORMAL,
            menu_bar: None,
            focus_on_create: true,
            active_on_focus: true,
            placement: WindowPlacement::Default,
            output_id: None,
            window_geometry_insets: EdgeInsets::ZERO,
            shadow: WindowShadow::PlatformDefault,
            scene_key: None,
            remembered_frame: None,
            opens_at_launch: true,
            content,
        }
    }

    /// Set the application ID
    pub fn app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = app_id.into();
        self
    }

    /// Set the window size
    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// Set the minimum window size
    pub fn min_size(mut self, size: Size) -> Self {
        self.min_size = Some(size);
        self
    }

    /// Set the maximum window size
    pub fn max_size(mut self, size: Size) -> Self {
        self.max_size = Some(size);
        self
    }

    /// Set both minimum and maximum window sizes
    pub fn size_limits(mut self, min: Size, max: Size) -> Self {
        self.min_size = Some(min);
        self.max_size = Some(max);
        self
    }

    /// Set whether the window is resizable
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Set whether the window is movable
    pub fn movable(mut self, movable: bool) -> Self {
        self.movable = movable;
        self
    }

    /// Select who owns the visible window frame.
    pub fn decoration(mut self, decoration: WindowDecoration) -> Self {
        self.decoration = decoration;
        self
    }

    /// Select who owns the outer window frame.
    pub fn window_frame(mut self, frame: WindowFrame) -> Self {
        self.decoration.frame = frame;
        self
    }

    /// Select who owns the window titlebar.
    pub fn window_title_bar(mut self, title_bar: WindowTitleBar) -> Self {
        self.decoration.title_bar = title_bar;
        self
    }

    /// Choose which platform safe-area edges Window handles for its content.
    /// Defaults to ALL. Use NONE to let NavigationView, ScrollView or SafeArea
    /// handle reservations while their backgrounds/viewports extend edge to edge.
    pub fn content_safe_area(mut self, edges: SafeAreaEdges) -> Self {
        self.content_safe_area_edges = edges;
        self
    }

    /// Set the radius used by ScarletUI's custom outer frame.
    pub fn corner_radius(mut self, corner_radius: f32) -> Self {
        self.corner_radius = corner_radius.max(0.0);
        self
    }

    /// Set whether ScarletUI draws its custom titlebar and border.
    ///
    /// This compatibility API maps `true` to [`WindowDecoration::CUSTOM`]
    /// and `false` to [`WindowDecoration::NONE`]. Use [`Self::decoration`]
    /// to request the platform's standard window frame.
    pub fn decorated(mut self, decorated: bool) -> Self {
        self.decoration = if decorated {
            WindowDecoration::CUSTOM
        } else {
            WindowDecoration::NONE
        };
        self
    }

    /// Set the background color.
    pub fn background_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.background_color = color.into();
        self
    }

    /// Show the window in light or dark colors, with everything in it.
    ///
    /// Give it a value that a state of the application decides to switch while
    /// the window is open. It is light unless this is called. See
    /// [`ViewExt::color_scheme`](crate::ViewExt::color_scheme) for a part of a
    /// window.
    pub fn color_scheme(self, scheme: ColorScheme) -> Self {
        self.changing_colors(WindowColors::Scheme(scheme))
    }

    /// Show the window in the scheme of the operating system or browser, and
    /// switch with it. It is light where the platform does not tell.
    ///
    /// Use [`palettes`](Self::palettes) to choose the colors of both schemes.
    /// Of this, [`color_scheme`](Self::color_scheme) and
    /// [`palette`](Self::palette), the one called last chooses the scheme.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let window = Window::new("Notes", Text::new("Hello")).follow_system_color_scheme();
    /// ```
    pub fn follow_system_color_scheme(self) -> Self {
        self.changing_colors(WindowColors::SystemScheme)
    }

    /// Show the window with the colors of a palette, and in the scheme it is
    /// for. See [`ViewExt::palette`](crate::ViewExt::palette).
    pub fn palette(self, palette: ColorPalette) -> Self {
        self.changing_colors(WindowColors::Palette(Rc::new(palette)))
    }

    /// Set the palettes for the light and the dark scheme, without choosing
    /// between the two.
    pub fn palettes(self, light: ColorPalette, dark: ColorPalette) -> Self {
        self.changing_colors(WindowColors::Palettes(Rc::new((light, dark))))
    }

    /// Change the color that marks selections, values and the focus. See
    /// [`ViewExt::tint`](crate::ViewExt::tint).
    pub fn tint(self, color: impl Into<AdaptiveColor>) -> Self {
        self.changing_colors(WindowColors::Tint(color.into()))
    }

    /// Change the look of alerts, sheets, popovers, tooltips, menus and the
    /// options of a select. See
    /// [`ViewExt::panel_style`](crate::ViewExt::panel_style).
    pub fn panel_style(self, style: crate::views::SurfaceStyle) -> Self {
        self.changing_colors(WindowColors::Panels(style))
    }

    fn changing_colors(mut self, change: WindowColors) -> Self {
        self.colors.push(change);
        self
    }

    /// Set whether this window is fully opaque.
    pub fn opaque(mut self, opaque: bool) -> Self {
        self.opaque = opaque;
        self
    }

    /// Set the window type (NORMAL, TASKBAR, ALWAYS_ON_TOP)
    pub fn window_type(mut self, window_type: u32) -> Self {
        self.window_type = window_type;
        self
    }

    /// Set whether the window should request focus when created
    pub fn focus_on_create(mut self, focus_on_create: bool) -> Self {
        self.focus_on_create = focus_on_create;
        self
    }

    /// Set whether focusing this window should change the active app
    pub fn active_on_focus(mut self, active_on_focus: bool) -> Self {
        self.active_on_focus = active_on_focus;
        self
    }

    /// Set the initial placement hint passed to the window manager.
    pub fn output(mut self, output: u32) -> Self {
        self.output_id = Some(output);
        self
    }

    pub fn placement(mut self, placement: WindowPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Open the window next time with the size and position it was left with,
    /// and maximized if it was.
    ///
    /// They are kept in a small file of the user under the
    /// [`app_id`](Self::app_id) and `key`, which is a different one for each
    /// window. [`size`](Self::size) and [`placement`](Self::placement) are for
    /// the first time. A window is never placed where no monitor is any more.
    ///
    /// Has no effect in browsers and on Scarlet, where the application does not
    /// place its windows. On Wayland only the size is kept.
    ///
    /// ```no_run
    /// # use scarlet_ui_core::prelude::*;
    /// let window = Window::new("Notes", Text::new("Hello"))
    ///     .app_id("org.example.notes")
    ///     .remember_frame("main");
    /// ```
    pub fn remember_frame(mut self, key: impl Into<String>) -> Self {
        self.remembered_frame = Some(key.into());
        self
    }

    /// Set non-interactive decoration around the managed window geometry.
    ///
    /// This is intended for pixels such as client-rendered drop shadows. The
    /// complete surface still includes these pixels, while supported window
    /// managers use the inset rectangle for placement and input targeting.
    ///
    /// # Arguments
    ///
    /// * `insets` - Logical pixels excluded from managed window geometry.
    ///
    /// # Returns
    ///
    /// The updated window declaration.
    pub fn window_geometry_insets(mut self, insets: EdgeInsets) -> Self {
        self.window_geometry_insets = normalized_window_geometry_insets(insets);
        self
    }

    /// Override the platform's standard top-level window shadow policy.
    ///
    /// # Arguments
    ///
    /// * `enabled` - `true` to force a shadow, `false` to suppress it.
    ///
    /// # Returns
    ///
    /// The updated window declaration.
    pub fn shadow(mut self, enabled: bool) -> Self {
        self.shadow = if enabled {
            WindowShadow::Enabled
        } else {
            WindowShadow::Disabled
        };
        self
    }

    /// Set the full top-level window shadow policy.
    ///
    /// # Arguments
    ///
    /// * `shadow` - Platform-default, forced-on, or forced-off policy.
    ///
    /// # Returns
    ///
    /// The updated window declaration.
    pub fn shadow_policy(mut self, shadow: WindowShadow) -> Self {
        self.shadow = shadow;
        self
    }

    /// Set the semantic elevation drawn outside the managed window body.
    ///
    /// The platform surface and managed geometry are resolved automatically
    /// from the selected elevation's paint outsets.
    ///
    /// # Arguments
    ///
    /// * `elevation` - Semantic shadow strength for this top-level surface.
    ///
    /// # Returns
    ///
    /// The updated window declaration.
    pub fn shadow_elevation(mut self, elevation: ElevationRole) -> Self {
        self.shadow = WindowShadow::Elevation(elevation);
        self
    }

    fn resolved_shadow_elevation(&self) -> ElevationRole {
        match self.shadow {
            WindowShadow::Enabled => ElevationRole::Window,
            WindowShadow::Elevation(elevation) => elevation,
            WindowShadow::Disabled => ElevationRole::Flat,
            WindowShadow::PlatformDefault => {
                if self.window_type == window_type::NORMAL
                    && self.decoration.frame.is_custom()
                    && crate::platform::platform_standard_window_shadow()
                {
                    ElevationRole::Window
                } else {
                    ElevationRole::Flat
                }
            }
        }
    }

    fn resolved_surface_presentation(&self) -> (Size, EdgeInsets, ElevationRole, bool) {
        let shadow_elevation = self.resolved_shadow_elevation();
        if self.window_geometry_insets != EdgeInsets::ZERO {
            return (
                self.size,
                self.window_geometry_insets,
                shadow_elevation,
                false,
            );
        }
        if shadow_elevation == ElevationRole::Flat {
            return (self.size, EdgeInsets::ZERO, shadow_elevation, false);
        }
        let outsets = shadow_elevation.paint_outsets();
        (
            size_with_outsets(self.size, outsets),
            outsets,
            shadow_elevation,
            true,
        )
    }

    /// Set menu bar model for the window
    pub fn menu_bar(mut self, menu_bar: MenuBarModel) -> Self {
        self.menu_bar = Some(menu_bar);
        self
    }

    /// Set the scene key used when this window is declared directly as a scene.
    pub fn scene_key(mut self, key: impl Into<String>) -> Self {
        self.scene_key = Some(key.into());
        self
    }

    /// Set whether this direct window scene is eligible to open at launch.
    ///
    /// Only the first eligible declaration is opened automatically. A
    /// `WindowGroup` supplies its own launch policy for the wrapped window.
    ///
    /// # Arguments
    ///
    /// * `opens_at_launch` - Whether startup may select this direct scene.
    ///
    /// # Returns
    ///
    /// The window description with the updated launch policy.
    pub fn open_at_launch(mut self, opens_at_launch: bool) -> Self {
        self.opens_at_launch = opens_at_launch;
        self
    }

    pub(crate) fn scene_key_value(&self) -> Option<&str> {
        self.scene_key.as_deref()
    }

    pub(crate) fn opens_at_launch_value(&self) -> bool {
        self.opens_at_launch
    }

    /// Get the application ID
    pub fn get_app_id(&self) -> &str {
        &self.app_id
    }

    /// Get the window title
    pub fn get_title(&self) -> &str {
        &self.title
    }

    /// Get the window size
    pub fn get_window_size(&self) -> Size {
        self.size
    }

    /// Get the minimum window size
    pub fn get_min_size(&self) -> Option<Size> {
        self.min_size
    }

    /// Get the maximum window size
    pub fn get_max_size(&self) -> Option<Size> {
        self.max_size
    }

    /// Check if the window is resizable
    pub fn is_resizable(&self) -> bool {
        self.resizable
    }

    /// Check if the window is decorated
    pub fn is_decorated(&self) -> bool {
        self.decoration.is_visible()
    }

    /// Return the selected owner of the visible window frame.
    pub fn get_decoration(&self) -> WindowDecoration {
        self.decoration.resolved()
    }

    /// Return the configured custom-frame corner radius.
    pub fn get_corner_radius(&self) -> f32 {
        self.corner_radius
    }

    /// Check if the window is fully opaque.
    pub fn is_opaque(&self) -> bool {
        self.opaque
    }
}

impl<V: View + Clone> Clone for Window<V> {
    fn clone(&self) -> Self {
        Self {
            app_id: self.app_id.clone(),
            title: self.title.clone(),
            size: self.size,
            min_size: self.min_size,
            max_size: self.max_size,
            resizable: self.resizable,
            movable: self.movable,
            decoration: self.decoration,
            corner_radius: self.corner_radius,
            background_color: self.background_color,
            colors: self.colors.clone(),
            opaque: self.opaque,
            window_type: self.window_type,
            menu_bar: self.menu_bar.clone(),
            focus_on_create: self.focus_on_create,
            active_on_focus: self.active_on_focus,
            placement: self.placement,
            output_id: self.output_id,
            window_geometry_insets: self.window_geometry_insets,
            shadow: self.shadow,
            scene_key: self.scene_key.clone(),
            remembered_frame: self.remembered_frame.clone(),
            opens_at_launch: self.opens_at_launch,
            content: self.content.clone(),
            content_safe_area_edges: self.content_safe_area_edges,
        }
    }
}

impl<V: View + Clone> WindowViewInfo for Window<V> {
    fn content_safe_area_edges(&self) -> SafeAreaEdges {
        self.content_safe_area_edges
    }

    // The first one is the outermost, as for the modifiers of a view.
    fn environment(&self, outer: Values) -> Values {
        (self.colors.iter()).fold(outer, |values, change| match change {
            WindowColors::Scheme(scheme) => values.with_color_scheme(*scheme),
            WindowColors::SystemScheme => {
                let system = crate::SystemPreferences::current().color_scheme;
                values.with_color_scheme(system.unwrap_or_default())
            }
            WindowColors::Palette(palette) => values.with_palette((**palette).clone()),
            WindowColors::Palettes(both) => values.with_palettes(both.0.clone(), both.1.clone()),
            WindowColors::Tint(tint) => values.with_tint(*tint),
            WindowColors::Panels(style) => values.with_panel_style(*style),
        })
    }

    fn window_info(&self) -> WindowInfo {
        let _environment = self.environment(environment::current()).enter();
        let (surface_size, insets, shadow_elevation, _) = self.resolved_surface_presentation();
        WindowInfo::new(
            self.app_id.clone(),
            self.title.clone(),
            surface_size,
            self.window_type,
            self.menu_bar.clone(),
            self.focus_on_create,
            self.active_on_focus,
            self.background_color.current(),
            self.opaque,
            self.placement,
        )
        .with_output(self.output_id)
        .with_decoration(self.decoration.resolved())
        .with_corner_radius(self.corner_radius)
        .with_window_geometry_insets(insets)
        .with_shadow_elevation(shadow_elevation)
    }

    fn remembered_frame(&self) -> Option<&str> {
        self.remembered_frame.as_deref()
    }

    fn window_size_limits(&self) -> WindowSizeLimits {
        let (_, insets, _, adds_outsets) = self.resolved_surface_presentation();
        WindowSizeLimits {
            min: self.min_size.map(|size| {
                if adds_outsets {
                    size_with_outsets(size, insets)
                } else {
                    size
                }
            }),
            max: self.max_size.map(|size| {
                if adds_outsets {
                    size_with_outsets(size, insets)
                } else {
                    size
                }
            }),
            resizable: self.resizable,
        }
    }

    fn window_decoration(&self) -> WindowDecoration {
        self.decoration.resolved()
    }

    fn content_view(&self) -> Option<&dyn View> {
        Some(&self.content)
    }

    fn is_resizable(&self) -> bool {
        self.resizable
    }

    fn is_movable(&self) -> bool {
        self.movable
    }
}

impl<V: View + Clone + 'static> View for Window<V> {
    fn create_element(&self) -> Box<dyn Element> {
        // Create WindowRenderObject for the background and border.
        let window_info = self.window_info();
        let inner = self.environment(environment::current());
        let scope = inner.enter();
        let mut render_object =
            WindowRenderObject::from_window_info(&window_info).with_deferred_backdrop();
        render_object.content_safe_area_edges = self.content_safe_area_edges;

        // Create child elements. The titlebar is a separate render element so
        // content repaints do not repaint window decorations.
        let mut children = Vec::new();
        if self.decoration.title_bar.is_custom() {
            children.push(
                WindowTitleBarView::new(self.title.clone(), self.decoration.frame.is_custom())
                    .create_element(),
            );
        }
        children.push(self.content.create_element());
        drop(scope);

        let mut element = WindowRenderElement::new(self.clone(), render_object, children);
        // The children were made in this one, not in its equal.
        element.inner = inner;
        Box::new(element)
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.content.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct WindowTitleBarView {
    title: String,
    focused: bool,
    draw_frame_edges: bool,
}

impl WindowTitleBarView {
    fn new(title: String, draw_frame_edges: bool) -> Self {
        Self {
            title,
            focused: true,
            draw_frame_edges,
        }
    }
}

impl View for WindowTitleBarView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::RenderElement::new(
            self.clone(),
            WindowTitleBarRenderObject::new(
                self.title.clone(),
                self.focused,
                self.draw_frame_edges,
            ),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct WindowTitleBarRenderObject {
    title: String,
    focused: bool,
    draw_frame_edges: bool,
    size: Size,
    buffer: Option<Buffer>,
    // Button hover states (0=none, 1=hover, 2=pressed)
    close_button_state: u8,
    maximize_button_state: u8,
    minimize_button_state: u8,
}

impl WindowTitleBarRenderObject {
    fn new(title: String, focused: bool, draw_frame_edges: bool) -> Self {
        Self {
            title,
            focused,
            draw_frame_edges,
            size: Size::new(0.0, titlebar_height() as f32),
            buffer: None,
            close_button_state: 0,
            maximize_button_state: 0,
            minimize_button_state: 0,
        }
    }

    fn update_button_states(&mut self, mouse_x: i32, mouse_y: i32, mouse_pressed: bool) -> bool {
        let old_close_state = self.close_button_state;
        let old_maximize_state = self.maximize_button_state;
        let old_minimize_state = self.minimize_button_state;

        let width = self.size.width as u32;
        self.close_button_state = Self::button_state(width, 0, mouse_x, mouse_y, mouse_pressed);
        self.maximize_button_state = Self::button_state(width, 1, mouse_x, mouse_y, mouse_pressed);
        self.minimize_button_state = Self::button_state(width, 2, mouse_x, mouse_y, mouse_pressed);

        old_close_state != self.close_button_state
            || old_maximize_state != self.maximize_button_state
            || old_minimize_state != self.minimize_button_state
    }

    fn button_state(
        width: u32,
        index_from_right: u32,
        mouse_x: i32,
        mouse_y: i32,
        mouse_pressed: bool,
    ) -> u8 {
        let rect = WindowRenderObject::control_button_rect_static(width, index_from_right);
        if rect.contains(Point::new(mouse_x as f32, mouse_y as f32)) {
            if mouse_pressed { 2 } else { 1 }
        } else {
            0
        }
    }
}

impl ElementRenderObject for WindowTitleBarRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let width = if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
            constraints.max_width.max(constraints.min_width)
        } else {
            self.size.width.max(constraints.min_width)
        };
        self.size = Size::new(width, titlebar_height() as f32);

        let w = libm::ceilf(self.size.width) as u32;
        let h = libm::ceilf(self.size.height) as u32;
        let needs_resize = self
            .buffer
            .as_ref()
            .map_or(true, |b| b.logical_width() != w || b.logical_height() != h);
        if needs_resize {
            self.buffer = Some(Buffer::from_logical_dimensions(w, h));
        }

        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {
        if let Some(ref mut buffer) = self.buffer {
            use crate::graphics::Canvas;

            let mut canvas = Canvas::for_buffer(buffer);
            let width = canvas.width();
            let height = canvas.height();
            WindowRenderObject::draw_titlebar_canvas_with_states(
                &self.title,
                self.focused,
                &mut canvas,
                width,
                height,
                self.close_button_state,
                self.maximize_button_state,
                self.minimize_button_state,
                self.draw_frame_edges,
            );
        }
    }

    fn get_buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    fn clear_buffer(&mut self) {
        self.buffer = None;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let width_px = libm::ceilf(self.size.width.max(0.0)) as u32;
        let width = width_px as f32;
        let titlebar_rect = Rect::from_xywh(origin.x, origin.y, width, titlebar_height() as f32);
        let palette = ColorPalette::current();
        let base_color = palette.window_titlebar_background();
        style::chrome_surface(ctx, titlebar_rect, base_color);

        let close_rect = WindowRenderObject::control_button_rect_static(width_px, 0);
        let maximize_rect = WindowRenderObject::control_button_rect_static(width_px, 1);
        let minimize_rect = WindowRenderObject::control_button_rect_static(width_px, 2);
        let close_color = WindowRenderObject::button_color(&palette, self.close_button_state);
        let maximize_color = WindowRenderObject::button_color(&palette, self.maximize_button_state);
        let minimize_color = WindowRenderObject::button_color(&palette, self.minimize_button_state);

        for (rect, color) in [
            (close_rect, close_color),
            (maximize_rect, maximize_color),
            (minimize_rect, minimize_color),
        ] {
            ctx.fill_rect(
                Rect::from_xywh(
                    origin.x + rect.origin.x,
                    origin.y + rect.origin.y,
                    rect.size.width,
                    rect.size.height,
                ),
                color,
            );
        }

        let title_x = 10.0;
        let title_y = title_text_top();
        let title_font_size = style::metrics().chrome_title_font_size;
        let title_color = if self.focused {
            palette.window_titlebar_text_active()
        } else {
            palette.window_titlebar_text_inactive()
        };
        let available_width = if minimize_rect.origin.x > title_x {
            (minimize_rect.origin.x - title_x - 4.0).max(0.0) as u32
        } else {
            0
        };
        let display_title = if available_width == 0 {
            String::new()
        } else {
            let full_width = crate::graphics::measure_text_sized(&self.title, title_font_size).0;
            if full_width <= available_width {
                self.title.clone()
            } else {
                let ellipsis = "...";
                let ellipsis_width =
                    crate::graphics::measure_text_sized(ellipsis, title_font_size).0;
                let max_text_width = available_width.saturating_sub(ellipsis_width);
                let chars: Vec<char> = self.title.chars().collect();
                let mut lo = 0usize;
                let mut hi = chars.len();
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    let prefix: String = chars[..mid].iter().collect();
                    let pw = crate::graphics::measure_text_sized(&prefix, title_font_size).0;
                    if pw <= max_text_width {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                let cut = lo.min(chars.len());
                let mut result: String = chars[..cut].iter().collect();
                result.push_str(ellipsis);
                result
            }
        };
        ctx.draw_text(
            Point::new(origin.x + title_x, origin.y + title_y),
            display_title,
            title_color,
            title_font_size,
        );

        let icon_color = WindowRenderObject::button_icon_color(&palette);
        let cx = origin.x + close_rect.origin.x + close_rect.size.width / 2.0;
        let cy = origin.y + close_rect.origin.y + close_rect.size.height / 2.0;
        ctx.draw_line(
            Point::new(cx - 5.0, cy - 5.0),
            Point::new(cx + 4.0, cy + 4.0),
            1.0,
            icon_color,
        );
        ctx.draw_line(
            Point::new(cx + 4.0, cy - 5.0),
            Point::new(cx - 5.0, cy + 4.0),
            1.0,
            icon_color,
        );

        let mx = origin.x + maximize_rect.origin.x + maximize_rect.size.width / 2.0;
        let my = origin.y + maximize_rect.origin.y + maximize_rect.size.height / 2.0;
        ctx.stroke_rect(
            Rect::from_xywh(mx - 5.0, my - 5.0, 10.0, 10.0),
            1.0,
            icon_color,
        );

        let nx = origin.x + minimize_rect.origin.x + minimize_rect.size.width / 2.0;
        let ny = origin.y + minimize_rect.origin.y + minimize_rect.size.height / 2.0 + 3.0;
        ctx.draw_line(
            Point::new(nx - 6.0, ny),
            Point::new(nx + 6.0, ny),
            1.0,
            icon_color,
        );

        let titlebar_border = palette.window_titlebar_border();
        // Chrome lines are pixel strips, not centered strokes. This keeps the
        // retained paint path aligned with the Canvas-backed window renderer.
        ctx.fill_rect(
            Rect::from_xywh(
                origin.x,
                origin.y + titlebar_height() as f32 - 1.0,
                width,
                1.0,
            ),
            titlebar_border,
        );
        true
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(titlebar) = new_view.as_any().downcast_ref::<WindowTitleBarView>() else {
            return UpdateResult::Replaced;
        };

        if self.title == titlebar.title
            && self.focused == titlebar.focused
            && self.draw_frame_edges == titlebar.draw_frame_edges
        {
            return UpdateResult::NoChange;
        }

        self.title = titlebar.title.clone();
        self.focused = titlebar.focused;
        self.draw_frame_edges = titlebar.draw_frame_edges;
        UpdateResult::Updated
    }
}

/// WindowRenderElement - Element for top-level Window behavior
///
/// This Element handles Window-specific rendering logic:
/// - Renders the window background and border
/// - Positions the titlebar and content elements
/// - Handles titlebar window-control events
pub struct WindowRenderElement<C: View + Clone + WindowViewInfo> {
    id: ElementId,
    view: C,
    // Preferred declaration size is independent of the platform allocation.
    // Layout can change the latter without changing application configuration.
    /// What surrounds the window.
    outer: Values,
    /// What the window surrounds its content and frame with. Kept as long as it
    /// is the same.
    inner: Values,
    declared_size: Size,
    // Authoritative platform state, independent of the application's declaration.
    tablet_presented: bool,
    // Presentation-only translation for fixed-layout content above an input panel.
    content_pan_y: f32,
    render_object: WindowRenderObject,
    // The drawn title bar if there is one, the content, then the modal layers.
    children: Vec<Box<dyn Element>>,
    modal_layers: usize,
    layout_reuse: bool,
    position: Point,
    pending_window_action: Option<crate::event::WindowEvent>,
    // Track which button is currently pressed (0=none, 1=close, 2=maximize, 3=minimize, 4=titlebar)
    pressed_button: u8,
    touch_pressed_button: Option<(u64, u8, i32, i32)>,
    // Track last mouse position to detect changes
    last_mouse_x: i32,
    last_mouse_y: i32,
    last_mouse_pressed: bool,
    // Track maximized state for toggle
    maximized: bool,
    pipeline_id: PipelineId,
    mounted: bool,
}

impl<C: View + Clone + WindowViewInfo> WindowRenderElement<C> {
    /// Create a new WindowRenderElement
    pub fn new(
        view: C,
        render_object: WindowRenderObject,
        children: Vec<Box<dyn Element>>,
    ) -> Self {
        let declared_size = view.window_info().size;
        let outer = environment::current();
        let inner = view.environment(outer.clone());
        Self {
            id: ElementId::generate(),
            view,
            outer,
            inner,
            declared_size,
            tablet_presented: false,
            content_pan_y: 0.0,
            render_object,
            children,
            modal_layers: 0,
            layout_reuse: false,
            position: Point::ZERO,
            pending_window_action: None,
            pressed_button: 0,
            touch_pressed_button: None,
            last_mouse_x: -1,
            last_mouse_y: -1,
            last_mouse_pressed: false,
            maximized: false,
            pipeline_id: PipelineId::default(),
            mounted: false,
        }
    }

    /// Get the Window view
    pub fn view(&self) -> &C {
        &self.view
    }

    /// Get mutable reference to the view
    pub fn view_mut(&mut self) -> &mut C {
        &mut self.view
    }

    /// Get the WindowRenderObject
    pub fn render_object(&self) -> &WindowRenderObject {
        &self.render_object
    }

    /// Get mutable reference to the WindowRenderObject
    pub fn render_object_mut(&mut self) -> &mut WindowRenderObject {
        &mut self.render_object
    }

    fn effective_window_info(&self) -> WindowInfo {
        let scope = self.outer.enter();
        let mut info = self.view.window_info();
        drop(scope);
        if self.tablet_presented {
            info.decoration = WindowDecoration::NONE;
            info.corner_radius = 0.0;
            info.window_geometry_insets = EdgeInsets::ZERO;
            info.shadow_elevation = ElevationRole::Flat;
        }
        info
    }

    // Reconcile chrome separately: positional reconciliation of an unkeyed
    // titlebar against unkeyed content would replace the mounted content.
    fn reconcile_titlebar_presence(&mut self, info: &WindowInfo) -> bool {
        let had_titlebar = self.titlebar_child_index().is_some();
        let needs_titlebar = info.decoration.title_bar.is_custom();
        if had_titlebar == needs_titlebar {
            return false;
        }
        if had_titlebar {
            let mut titlebar = self.children.remove(0);
            if self.mounted {
                titlebar.unmount();
            }
        } else {
            let _environment = self.inner.enter();
            let mut titlebar =
                WindowTitleBarView::new(info.title.clone(), info.decoration.frame.is_custom())
                    .create_element();
            if self.mounted {
                titlebar.mount(&MountContext::new(self.pipeline_id));
            }
            self.children.insert(0, titlebar);
        }
        if self.mounted {
            crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id);
        }
        true
    }

    fn set_tablet_presented(&mut self, active: bool) {
        if self.tablet_presented == active {
            return;
        }
        self.tablet_presented = active;
        if !active {
            self.set_content_pan(0.0);
        }
        let mut info = self.effective_window_info();
        // Presentation changes do not resize the platform surface. Its current
        // layout size remains authoritative until the platform sends a resize.
        info.size = self.render_object.size;
        self.reconcile_titlebar_presence(&info);
        self.render_object.update_from_window_info(&info);
        self.render_object.clear_buffer();
        // Platform presentation is also replayed after the pipeline's layout
        // phase when a rebuild creates a new Window. Refresh child geometry
        // now so this frame's caret avoidance, hit testing and paint all use
        // the effective chrome, without changing the allocated surface size.
        self.layout(LayoutConstraints::tight(info.size.width, info.size.height));

        // A gesture begun on desktop chrome must not activate after a mode
        // transition, including a subsequent return to desktop presentation.
        self.pressed_button = 0;
        self.touch_pressed_button = None;
        self.last_mouse_x = -1;
        self.last_mouse_y = -1;
        self.last_mouse_pressed = false;
        self.pending_window_action = None;
        if self.mounted {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
        }
    }

    fn set_content_pan(&mut self, pan: f32) -> bool {
        let pan = pan.max(0.0);
        if self.content_pan_y == pan {
            return false;
        }
        self.move_content(self.content_pan_y - pan);
        self.content_pan_y = pan;
        if self.mounted {
            // Only the child's placement changed. Its immutable paint and
            // the Window background remain valid through keyboard avoidance.
            crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
        }
        true
    }

    /// Move everything that can hold a text field, but not the dimming.
    fn move_content(&mut self, by: f32) {
        let content = (self.children.len() - self.modal_layers).saturating_sub(1);
        for (index, child) in self.children.iter_mut().enumerate().skip(content) {
            if index == content || LayerKind::of(child.as_ref()) != Some(LayerKind::Scrim) {
                let position = child.position();
                child.set_position(Point::new(position.x, position.y + by));
            }
        }
    }

    fn update_modal_layers(&mut self, views: Vec<Box<dyn View>>) -> UpdateResult {
        let mut layers = self
            .children
            .split_off(self.children.len() - self.modal_layers);
        let mount_context = self.mounted.then(|| MountContext::new(self.pipeline_id));
        let _environment = self.inner.enter();
        let result = crate::element::update_children(&mut layers, &views, mount_context, true);
        self.modal_layers = layers.len();
        self.children.append(&mut layers);
        result
    }

    fn titlebar_child_index(&self) -> Option<usize> {
        self.render_object
            .decoration
            .title_bar
            .is_custom()
            .then_some(0)
    }

    fn managed_event_position(&self, x: i32, y: i32) -> (i32, i32) {
        let origin = self.render_object.safe_window_geometry_rect().origin;
        (
            x.saturating_sub(origin.x as i32),
            y.saturating_sub(origin.y as i32),
        )
    }

    fn titlebar_render_object_mut(&mut self) -> Option<&mut WindowTitleBarRenderObject> {
        let index = self.titlebar_child_index()?;
        self.children
            .get_mut(index)?
            .render_object_mut()?
            .as_any_mut()
            .downcast_mut::<WindowTitleBarRenderObject>()
    }

    fn update_titlebar_button_states(
        &mut self,
        mouse_x: i32,
        mouse_y: i32,
        mouse_pressed: bool,
    ) -> bool {
        let (mouse_x, mouse_y, mouse_pressed) = self
            .touch_pressed_button
            .map(|(_, _, x, y)| (x, y, true))
            .unwrap_or((mouse_x, mouse_y, mouse_pressed));
        self.titlebar_render_object_mut()
            .is_some_and(|titlebar| titlebar.update_button_states(mouse_x, mouse_y, mouse_pressed))
    }

    fn titlebar_button_at(&self, x: i32, y: i32) -> Option<u8> {
        if !self.render_object.decoration.title_bar.is_custom()
            || y < 0
            || y >= titlebar_height() as i32
        {
            return None;
        }
        let width = self.render_object.safe_window_geometry_rect().size.width as u32;
        let point = Point::new(x as f32, y as f32);
        [
            self.render_object.close_button_rect(width),
            self.render_object.maximize_button_rect(width),
            self.render_object.minimize_button_rect(width),
        ]
        .iter()
        .position(|rect| rect.contains(point))
        .map(|index| index as u8 + 1)
    }

    fn activate_titlebar_button(&mut self, button: u8) {
        self.pending_window_action = match button {
            1 => Some(crate::event::WindowEvent::CloseRequested),
            2 => {
                let action = if self.maximized {
                    crate::event::WindowEvent::RestoreRequested
                } else {
                    crate::event::WindowEvent::MaximizeRequested
                };
                self.maximized = !self.maximized;
                Some(action)
            }
            3 => Some(crate::event::WindowEvent::MinimizeRequested),
            _ => None,
        };
    }

    fn clear_touch_titlebar_press(&mut self) {
        self.touch_pressed_button = None;
        if self.update_titlebar_button_states(
            self.last_mouse_x,
            self.last_mouse_y,
            self.last_mouse_pressed,
        ) {
            self.mark_titlebar_needs_paint();
        }
    }

    fn handle_touch_titlebar_event(
        &mut self,
        event: &crate::event::Event,
        phase: crate::event::Phase,
    ) -> Option<bool> {
        if !matches!(
            phase,
            crate::event::Phase::Target | crate::event::Phase::Capture
        ) || !self.render_object.decoration.title_bar.is_custom()
        {
            return None;
        }
        match event {
            crate::event::Event::Touch(change) => {
                let (x, y) = self.managed_event_position(change.x, change.y);
                match change.phase {
                    crate::event::TouchPhase::Down if self.touch_pressed_button.is_none() => {
                        let Some(button) = self.titlebar_button_at(x, y) else {
                            return None;
                        };
                        self.touch_pressed_button = Some((change.id, button, x, y));
                        if self.update_titlebar_button_states(x, y, true) {
                            self.mark_titlebar_needs_paint();
                        }
                        Some(true)
                    }
                    crate::event::TouchPhase::Move | crate::event::TouchPhase::Up => {
                        let Some((id, button, _, _)) = self.touch_pressed_button else {
                            return None;
                        };
                        if id != change.id {
                            return None;
                        }
                        self.touch_pressed_button = Some((id, button, x, y));
                        if self.update_titlebar_button_states(x, y, true) {
                            self.mark_titlebar_needs_paint();
                        }
                        Some(true)
                    }
                    crate::event::TouchPhase::Cancel => {
                        if self
                            .touch_pressed_button
                            .is_some_and(|(id, ..)| id == change.id)
                        {
                            self.clear_touch_titlebar_press();
                            Some(true)
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            }
            crate::event::Event::TouchGesture(crate::event::TouchGesture::Tap { id, x, y }) => {
                let Some((pressed_id, button, _, _)) = self.touch_pressed_button else {
                    return None;
                };
                if pressed_id != *id {
                    return None;
                }
                let (x, y) = self.managed_event_position(*x, *y);
                if self.titlebar_button_at(x, y) == Some(button) {
                    self.activate_titlebar_button(button);
                }
                self.clear_touch_titlebar_press();
                Some(true)
            }
            crate::event::Event::TouchGesture(
                crate::event::TouchGesture::CancelPress { id }
                | crate::event::TouchGesture::LongPress { id, .. },
            ) => {
                if self
                    .touch_pressed_button
                    .is_some_and(|(pressed_id, ..)| pressed_id == *id)
                {
                    self.clear_touch_titlebar_press();
                    Some(true)
                } else {
                    None
                }
            }
            crate::event::Event::TouchGesture(crate::event::TouchGesture::Drag {
                phase: crate::event::GesturePhase::Started,
                x,
                y,
                delta_x,
                delta_y,
                ..
            }) => {
                let (start_x, start_y) = self
                    .managed_event_position(x.saturating_sub(*delta_x), y.saturating_sub(*delta_y));
                if start_y >= 0
                    && start_y < titlebar_height() as i32
                    && self.titlebar_button_at(start_x, start_y).is_none()
                {
                    self.pending_window_action = Some(crate::event::WindowEvent::MoveRequested);
                    Some(true)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn mark_titlebar_needs_paint(&self) {
        if let Some(index) = self.titlebar_child_index()
            && let Some(titlebar) = self.children.get(index)
        {
            crate::pipeline::mark_element_needs_paint(self.pipeline_id, titlebar.id());
        }
    }
}

impl<C: View + Clone + WindowViewInfo> Element for WindowRenderElement<C> {
    fn environment(&self) -> Option<&Values> {
        Some(&self.inner)
    }

    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "WindowRenderElement"
    }

    fn view_key(&self) -> Option<&crate::view::ViewKey> {
        self.view.key()
    }

    fn type_name_debug(&self) -> alloc::string::String {
        alloc::format!("WindowRenderElement<{}>", core::any::type_name::<C>())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn children(&self) -> &[Box<dyn Element>] {
        &self.children
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        &mut self.children
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(typed_view) = new_view.as_any().downcast_ref::<C>() else {
            return UpdateResult::Replaced;
        };
        self.view = typed_view.clone();
        self.outer = environment::current();
        let inner = self.view.environment(self.outer.clone());
        let recolored = !inner.has_look_of(&self.inner);
        if !inner.is_same_as(&self.inner) {
            self.inner = inner;
        }
        let mut window_info = self.effective_window_info();
        if self.declared_size == window_info.size {
            // A tiled/resized allocation must survive unrelated declarations.
            window_info.size = self.render_object.size;
        } else {
            // A genuine preferred-size change still follows normal layout.
            self.declared_size = window_info.size;
        }
        let chrome_changed = self.reconcile_titlebar_presence(&window_info);
        let mut child_views: Vec<Box<dyn View>> = Vec::new();
        if window_info.decoration.title_bar.is_custom() {
            child_views.push(Box::new(WindowTitleBarView::new(
                window_info.title.clone(),
                window_info.decoration.frame.is_custom(),
            )));
        }
        if let Some(content) = typed_view.content_view() {
            child_views.push(content.clone_view());
        }

        self.view = typed_view.clone();
        let safe_area_changed =
            self.render_object.content_safe_area_edges != typed_view.content_safe_area_edges();
        self.render_object.content_safe_area_edges = typed_view.content_safe_area_edges();
        let render_result = self.render_object.update_from_window_info(&window_info);
        let mount_context = self.mounted.then(|| MountContext::new(self.pipeline_id));
        // Modals belong to presenters in the content, not to this description.
        let mut layers = self
            .children
            .split_off(self.children.len() - self.modal_layers);
        let scope = self.inner.enter();
        let child_result =
            crate::element::update_children(&mut self.children, &child_views, mount_context, false);
        drop(scope);
        self.children.append(&mut layers);

        // The shadow and the frame are not a part of the window information.
        if recolored && self.mounted {
            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
        }
        if safe_area_changed
            || chrome_changed
            || matches!(render_result, UpdateResult::Updated)
            || matches!(child_result, UpdateResult::Updated)
        {
            if self.mounted {
                crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
            }
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    fn rebuild(&mut self) -> UpdateResult {
        UpdateResult::NoChange
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.pipeline_id = ctx.pipeline_id();
        self.mounted = true;
        // Mount children
        for child in &mut self.children {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        // Unmount children
        for child in &mut self.children {
            child.unmount();
        }
        self.mounted = false;
    }

    fn set_layout_reuse(&mut self, reuse: bool) {
        self.layout_reuse = reuse && self.mounted;
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        for child in &mut self.children {
            child.set_layout_reuse(self.layout_reuse);
            child.begin_layout();
        }
        let size = self
            .render_object
            .layout_with_children(constraints, &mut self.children);
        self.render_object
            .layout_modals(&mut self.children, self.modal_layers);
        self.move_content(-self.content_pan_y);
        size
    }

    fn avoid_input_occlusion(
        &mut self,
        occlusion: Option<Rect>,
        caret: Option<Rect>,
        reveal: bool,
    ) -> bool {
        let (Some(occlusion), Some(caret)) = (occlusion, caret) else {
            return self.set_content_pan(0.0);
        };
        if !self.tablet_presented {
            return self.set_content_pan(0.0);
        }
        if !reveal {
            return false;
        }
        // The caret already includes our current pan and any adjustment made
        // by inner scroll views. Compute the absolute pan from its unpanned
        // position so repeated reveal passes never accumulate translation.
        let overlaps_x = caret.origin.x < occlusion.origin.x + occlusion.size.width
            && caret.origin.x + caret.size.width > occlusion.origin.x;
        let unpanned_top = caret.origin.y + self.content_pan_y;
        let pan = if overlaps_x
            && occlusion.size.width > 0.0
            && occlusion.size.height > 0.0
            && unpanned_top < occlusion.origin.y + occlusion.size.height
        {
            (unpanned_top + caret.size.height - occlusion.origin.y).max(0.0)
        } else {
            0.0
        };
        self.set_content_pan(pan)
    }

    fn position(&self) -> Point {
        self.position
    }

    fn set_position(&mut self, position: Point) {
        self.position = position;
    }

    fn bounds(&self) -> Rect {
        Rect {
            origin: self.position,
            size: self.render_object.size(),
        }
    }

    fn hit_test(&self, point: Point) -> bool {
        let local_point = Point {
            x: point.x - self.position.x,
            y: point.y - self.position.y,
        };
        self.render_object.hit_test(local_point)
    }

    fn render(&mut self) {
        // Render the window background and border. The titlebar and content are
        // independent children so their paint invalidation stays separate.
        let _scope = self.inner.enter();
        self.render_object.render();
    }

    fn get_buffer(&self) -> Option<&Buffer> {
        self.render_object.get_buffer()
    }

    fn clear_buffers(&mut self) {
        self.render_object.clear_buffer();
        for child in self.children.iter_mut() {
            child.clear_buffers();
        }
    }

    fn render_object(&self) -> Option<&dyn ElementRenderObject> {
        Some(&self.render_object)
    }

    fn render_object_mut(&mut self) -> Option<&mut dyn ElementRenderObject> {
        Some(&mut self.render_object)
    }

    fn handle_event(&mut self, event: &crate::event::Event, phase: crate::event::Phase) -> bool {
        if let crate::event::Event::TabletPresentationChanged { active } = event {
            self.set_tablet_presented(*active);
            return true;
        }
        if let Some(handled) = self.handle_touch_titlebar_event(event, phase) {
            return handled;
        }
        if !matches!(event, crate::event::Event::Mouse(_)) {
            if phase == crate::event::Phase::Capture {
                return false;
            }
            // Unrouted keys must not reach what a modal covers.
            let start = if matches!(
                event,
                crate::event::Event::Keyboard(_) | crate::event::Event::Gamepad(_)
            ) {
                self.modal_start()
            } else {
                0
            };
            for child in self.children[start..].iter_mut() {
                if child.handle_event(event, phase) {
                    return true;
                }
            }
            return false;
        }

        // Titlebar children are separate elements, so the parent window accepts
        // all dispatch phases and handles controls whenever the event is in
        // the titlebar band.
        if phase != crate::event::Phase::Target
            && phase != crate::event::Phase::Capture
            && phase != crate::event::Phase::Bubble
        {
            return false;
        }

        // System-owned and frameless windows have no ScarletUI titlebar controls.
        if !self.render_object.decoration.title_bar.is_custom() {
            return false;
        }

        let mut needs_repaint = false;
        let mut handled = false;

        match event {
            crate::event::Event::Mouse(crate::event::MouseEvent::Moved { x, y }) => {
                let (local_x, local_y) = self.managed_event_position(*x, *y);

                // Only update if position or pressed state changed
                if local_x != self.last_mouse_x || local_y != self.last_mouse_y {
                    let mouse_pressed = self.pressed_button != 0;

                    if self.update_titlebar_button_states(local_x, local_y, mouse_pressed) {
                        needs_repaint = true;
                    }

                    self.last_mouse_x = local_x;
                    self.last_mouse_y = local_y;
                }
            }
            crate::event::Event::Mouse(crate::event::MouseEvent::ButtonPressed {
                x,
                y,
                button: crate::event::MouseButton::Left,
                ..
            }) => {
                let (local_x, local_y) = self.managed_event_position(*x, *y);

                // Check if click is in titlebar
                let titlebar_height = titlebar_height() as i32;

                if local_y >= 0 && local_y < titlebar_height {
                    // Determine which button was pressed
                    if let Some(button) = self.titlebar_button_at(local_x, local_y) {
                        self.pressed_button = button;
                    } else {
                        // Clicked on titlebar (not buttons) - request interactive move immediately
                        self.pressed_button = 0;
                        self.pending_window_action = Some(crate::event::WindowEvent::MoveRequested);
                        handled = true;

                        // Update last mouse position
                        self.last_mouse_x = local_x;
                        self.last_mouse_y = local_y;
                        self.last_mouse_pressed = true;

                        // Don't update button states for titlebar clicks
                        return handled;
                    }

                    // Update button states (pressed = true)
                    self.update_titlebar_button_states(local_x, local_y, true);
                    needs_repaint = true;
                    handled = true;

                    // Update last mouse position
                    self.last_mouse_x = local_x;
                    self.last_mouse_y = local_y;
                    self.last_mouse_pressed = true;
                }
            }
            crate::event::Event::Mouse(crate::event::MouseEvent::ButtonReleased {
                x,
                y,
                button: crate::event::MouseButton::Left,
                ..
            }) => {
                // Only handle if we had a button pressed
                if self.pressed_button != 0 {
                    let (local_x, local_y) = self.managed_event_position(*x, *y);
                    if self.titlebar_button_at(local_x, local_y) == Some(self.pressed_button) {
                        self.activate_titlebar_button(self.pressed_button);
                    }

                    // Reset pressed state
                    self.pressed_button = 0;
                    self.update_titlebar_button_states(local_x, local_y, false);
                    needs_repaint = true;

                    // Update last mouse position
                    self.last_mouse_x = local_x;
                    self.last_mouse_y = local_y;
                    self.last_mouse_pressed = false;
                    handled = true;
                }
            }
            crate::event::Event::Mouse(crate::event::MouseEvent::ButtonCancelled {
                button: crate::event::MouseButton::Left,
                ..
            }) => {
                if self.pressed_button != 0 || self.last_mouse_pressed {
                    self.pressed_button = 0;
                    self.last_mouse_pressed = false;
                    self.update_titlebar_button_states(self.last_mouse_x, self.last_mouse_y, false);
                    needs_repaint = true;
                    handled = true;
                }
            }
            _ => {}
        }

        // Mark for repaint if button states changed
        if needs_repaint {
            self.mark_titlebar_needs_paint();
        }

        handled
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        if !self.render_object.decoration.title_bar.is_custom() {
            return None;
        }
        // Where the title bar buttons are for the pointer.
        let managed = self.render_object.safe_window_geometry_rect();
        let width = managed.size.width as u32;
        let buttons = [
            (
                3,
                "Minimize",
                self.render_object.minimize_button_rect(width),
            ),
            (
                2,
                if self.maximized {
                    "Restore"
                } else {
                    "Maximize"
                },
                self.render_object.maximize_button_rect(width),
            ),
            (1, "Close", self.render_object.close_button_rect(width)),
        ];
        Some(
            AccessibilityInfo::default().parts(
                buttons
                    .into_iter()
                    .map(|(button, label, rect)| {
                        let rect = Rect::from_xywh(
                            managed.origin.x + rect.origin.x,
                            managed.origin.y + rect.origin.y,
                            rect.size.width,
                            rect.size.height,
                        );
                        AccessibilityPart::new(
                            button,
                            rect,
                            AccessibilityProperties::new(AccessibilityRole::Button)
                                .label(label)
                                .actions(AccessibilityActions::ACTIVATE),
                        )
                    })
                    .collect(),
            ),
        )
    }

    fn perform_accessibility_action(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        if *action != AccessibilityAction::Activate || !(1..=3).contains(&part) {
            return false;
        }
        self.activate_titlebar_button(part as u8);
        true
    }

    fn take_window_action(&mut self) -> Option<crate::event::WindowEvent> {
        core::mem::take(&mut self.pending_window_action)
    }

    fn get_window_info(&self) -> Option<WindowInfo> {
        Some(self.effective_window_info())
    }

    fn is_window(&self) -> bool {
        true
    }

    fn get_window_size_limits(&self) -> Option<WindowSizeLimits> {
        Some(self.view.window_size_limits())
    }

    fn remembered_frame(&self) -> Option<String> {
        self.view.remembered_frame().map(String::from)
    }

    fn set_modal_views(&mut self, views: &mut Vec<Box<dyn View>>) -> bool {
        let result = self.update_modal_layers(core::mem::take(views));
        if self.mounted && matches!(result, UpdateResult::Updated) {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
        }
        true
    }

    fn modal_layers_mut(&mut self) -> &mut [Box<dyn Element>] {
        let first = self.children.len() - self.modal_layers;
        &mut self.children[first..]
    }

    fn modal_start(&self) -> usize {
        let first = self.children.len() - self.modal_layers;
        self.children[first..]
            .iter()
            .rposition(|layer| {
                LayerKind::of(layer.as_ref()).is_some_and(LayerKind::is_modal)
                    && !layer.is_leaving()
            })
            .map_or(0, |index| first + index)
    }

    fn release_removed_children(&mut self) -> bool {
        let mut layers = self
            .children
            .split_off(self.children.len() - self.modal_layers);
        let released = crate::element::release_removed(&mut layers);
        self.modal_layers = layers.len();
        self.children.append(&mut layers);
        if released && self.mounted {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
        }
        released
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct WindowBackdrop {
    size: Size,
    corner_radius: f32,
    background_color: Color,
    window_geometry_insets: EdgeInsets,
    shadow_elevation: ElevationRole,
    shadow_color: Color,
}

impl WindowBackdrop {
    pub(crate) const fn size(self) -> Size {
        self.size
    }

    pub(crate) fn window_geometry_rect(self, origin: Point) -> Rect {
        let insets = self.window_geometry_insets;
        Rect::from_xywh(
            origin.x + insets.left,
            origin.y + insets.top,
            (self.size.width - insets.left - insets.right).max(1.0),
            (self.size.height - insets.top - insets.bottom).max(1.0),
        )
    }

    pub(crate) fn paint(self, ctx: &mut PaintContext<'_>, origin: Point) {
        let rect = self.window_geometry_rect(origin);
        self.paint_shadow(ctx, rect);
        self.paint_body(ctx, origin);
    }

    pub(crate) fn paint_retained(
        self,
        ctx: &mut PaintContext<'_>,
        origin: Point,
        damage: Option<&[Rect]>,
        shadows: &[Arc<DisplayList>],
        body: &Arc<DisplayList>,
    ) {
        if self.background_color.a == 1.0 {
            // Only the body interior is guaranteed to conceal the shadow.
            // Keep corners and exterior, with clips outside the recordings so
            // every shadow mesh remains bounded and reusable.
            for region in self.shadow_visible_regions() {
                if region.size.width <= 0.0 || region.size.height <= 0.0 {
                    continue;
                }
                let destination = Rect::new(
                    Point::new(origin.x + region.origin.x, origin.y + region.origin.y),
                    region.size,
                );
                if damage
                    .is_some_and(|damage| !damage.iter().any(|rect| destination.overlaps(rect)))
                {
                    continue;
                }
                ctx.push_clip(destination);
                for shadow in shadows {
                    ctx.draw_display_list(origin, Arc::clone(shadow));
                }
                ctx.pop_clip();
            }
        } else {
            for shadow in shadows {
                ctx.draw_display_list(origin, Arc::clone(shadow));
            }
        }
        ctx.draw_display_list(origin, Arc::clone(body));
    }

    pub(crate) fn retained_shadow_lists(self) -> Vec<Arc<DisplayList>> {
        let mut shadow = PaintContext::new();
        self.paint_shadow(&mut shadow, self.window_geometry_rect(Point::ZERO));
        let black = shadow.commands().iter().all(|command| {
            matches!(command, crate::renderer::PaintCommand::DrawRoundedRectShadow { color, .. }
                if color.r == 0. && color.g == 0. && color.b == 0.)
        });
        if !black {
            // Preserve individual bounded meshes for colored themes.
            return (0..shadow.commands().len())
                .map(|index| shadow.command_context(index).into_display_list())
                .collect();
        }
        if self.background_color.a == 1. {
            // The GPU raster cache must not shade the hidden body even on its
            // first frame. These disjoint clips preserve exterior and corners.
            let mut visible = PaintContext::new();
            for region in self.shadow_visible_regions() {
                if region.size.width <= 0. || region.size.height <= 0. {
                    continue;
                }
                visible.push_clip(region);
                visible.append(&shadow);
                visible.pop_clip();
            }
            alloc::vec![visible.into_display_list()]
        } else {
            alloc::vec![shadow.into_display_list()]
        }
    }

    pub(crate) fn paint_shadow(self, ctx: &mut PaintContext<'_>, rect: Rect) {
        style::elevation_shadow(
            ctx,
            rect,
            self.effective_corner_radius(rect),
            self.shadow_color,
            self.shadow_elevation,
        );
    }

    pub(crate) fn paint_cached_shadow(self, ctx: &mut PaintContext<'_>, origin: Point) {
        let rect = self.window_geometry_rect(origin);
        style::cached_elevation_shadow(
            ctx,
            rect,
            self.effective_corner_radius(rect),
            self.shadow_color,
            self.shadow_elevation,
        );
    }

    pub(crate) fn paint_body(self, ctx: &mut PaintContext<'_>, origin: Point) {
        let rect = self.window_geometry_rect(origin);
        let radius = self.effective_corner_radius(rect);
        if radius > 0.0 {
            ctx.fill_rounded_rect(rect, radius, self.background_color);
        } else {
            ctx.fill_rect(rect, self.background_color);
        }
    }

    /// Where the body is of one color.
    pub(crate) fn ground(self, origin: Point) -> crate::pipeline::backing::Ground {
        let rect = self.window_geometry_rect(origin);
        crate::pipeline::backing::Ground {
            rect,
            corner_radius: self.effective_corner_radius(rect),
            color: self.background_color,
        }
    }

    pub(crate) fn shadow_visible_regions(self) -> [Rect; 8] {
        let outer_body = self.window_geometry_rect(Point::ZERO);
        // The body's AA edge is not fully opaque. Keep a conservative logical
        // pixel of shadow underneath it, including at fractional window origins.
        let inset = 1.0f32
            .min(outer_body.size.width * 0.5)
            .min(outer_body.size.height * 0.5);
        let body = Rect::from_xywh(
            outer_body.left() + inset,
            outer_body.top() + inset,
            (outer_body.size.width - 2.0 * inset).max(0.0),
            (outer_body.size.height - 2.0 * inset).max(0.0),
        );
        let radius = (self.effective_corner_radius(outer_body) - inset).max(0.0);
        let corner = radius
            .min(body.size.width * 0.5)
            .min(body.size.height * 0.5);
        let right = body.right();
        let bottom = body.bottom();
        let outsets = style::elevation_outsets(self.shadow_elevation);
        let outer_left = (outer_body.left() - outsets.left).min(0.0);
        let outer_top = (outer_body.top() - outsets.top).min(0.0);
        let outer_right = (outer_body.right() + outsets.right).max(self.size.width);
        let outer_bottom = (outer_body.bottom() + outsets.bottom).max(self.size.height);
        let outer_width = outer_right - outer_left;
        [
            Rect::from_xywh(outer_left, outer_top, outer_width, body.top() - outer_top),
            Rect::from_xywh(outer_left, bottom, outer_width, outer_bottom - bottom),
            Rect::from_xywh(
                outer_left,
                body.top(),
                body.left() - outer_left,
                body.size.height,
            ),
            Rect::from_xywh(right, body.top(), outer_right - right, body.size.height),
            Rect::from_xywh(body.left(), body.top(), corner, corner),
            Rect::from_xywh(right - corner, body.top(), corner, corner),
            Rect::from_xywh(body.left(), bottom - corner, corner, corner),
            Rect::from_xywh(right - corner, bottom - corner, corner, corner),
        ]
    }

    pub(crate) fn shadow_fits_cache_bounds(self) -> bool {
        self.shadow_visible_regions().iter().all(|rect| {
            rect.left() >= 0.0
                && rect.top() >= 0.0
                && rect.right() <= self.size.width
                && rect.bottom() <= self.size.height
        })
    }

    fn effective_corner_radius(self, rect: Rect) -> f32 {
        self.corner_radius
            .max(0.0)
            .min(rect.size.width.max(0.0) * 0.5)
            .min(rect.size.height.max(0.0) * 0.5)
    }
}

/// WindowRenderObject - renders window with titlebar and background
///
/// This RenderObject owns a single buffer that contains:
/// - Window background (WHITE or custom)
/// - Window border (if decorated)
pub struct WindowRenderObject {
    content_safe_area_edges: SafeAreaEdges,
    size: Size,
    decoration: WindowDecoration,
    corner_radius: f32,
    background_color: Color,
    window_geometry_insets: EdgeInsets,
    safe_area_insets: EdgeInsets,
    shadow_elevation: ElevationRole,
    deferred_backdrop: bool,
    buffer: Option<Buffer>,
}

impl WindowRenderObject {
    pub fn new(
        _title: String,
        size: Size,
        decoration: WindowDecoration,
        corner_radius: f32,
        background_color: Color,
    ) -> Self {
        Self {
            size,
            decoration: decoration.resolved(),
            corner_radius: corner_radius.max(0.0),
            background_color,
            window_geometry_insets: EdgeInsets::ZERO,
            safe_area_insets: EdgeInsets::ZERO,
            content_safe_area_edges: SafeAreaEdges::ALL,
            shadow_elevation: ElevationRole::Flat,
            deferred_backdrop: false,
            buffer: None,
        }
    }

    /// Create a render object from resolved top-level window metadata.
    ///
    /// # Arguments
    ///
    /// * `info` - Resolved surface size, geometry, decoration, and shadow.
    ///
    /// # Returns
    ///
    /// A render object whose body is inset inside the complete surface.
    pub fn from_window_info(info: &WindowInfo) -> Self {
        Self {
            size: info.size,
            decoration: info.decoration.resolved(),
            corner_radius: info.corner_radius.max(0.0),
            background_color: info.background_color,
            window_geometry_insets: info.window_geometry_insets,
            safe_area_insets: EdgeInsets::ZERO,
            content_safe_area_edges: SafeAreaEdges::ALL,
            shadow_elevation: info.shadow_elevation,
            deferred_backdrop: false,
            buffer: None,
        }
    }

    fn with_deferred_backdrop(mut self) -> Self {
        self.deferred_backdrop = true;
        self.buffer = None;
        self
    }

    /// Update the platform-reserved edges. The window background and backing
    /// size stay full-size; only interactive chrome and content are inset.
    pub fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        self.safe_area_insets = crate::geometry::normalized_safe_area_insets(insets);
    }

    fn safe_window_geometry_rect(&self) -> Rect {
        self.window_geometry_respecting_safe_area(self.safe_area_insets)
    }

    /// Lay the modal layers out below a drawn title bar, which stays usable.
    fn layout_modals(&self, children: &mut [Box<dyn Element>], layers: usize) {
        let first = children.len() - layers;
        for layer in &mut children[first..] {
            let safe = self.safe_window_geometry_rect();
            // Dimming covers the reserved edges as well; panels avoid them.
            let area = if LayerKind::of(layer.as_ref()) == Some(LayerKind::Scrim) {
                self.window_geometry_rect(Point::ZERO)
            } else {
                safe
            };
            let top = if self.decoration.title_bar.is_custom() {
                safe.top() + titlebar_height() as f32
            } else {
                area.top()
            };
            layer.layout(LayoutConstraints::tight(
                area.size.width,
                (area.bottom() - top).max(0.0),
            ));
            layer.set_position(Point::new(area.left(), top));
        }
    }

    fn window_geometry_respecting_safe_area(&self, insets: EdgeInsets) -> Rect {
        let geometry = self.window_geometry_rect(Point::ZERO);
        let safe = crate::geometry::safe_area_rect(self.size, insets);
        let x = geometry.left().max(safe.left());
        let y = geometry.top().max(safe.top());
        Rect::from_xywh(
            x,
            y,
            (geometry.right().min(safe.right()) - x).max(0.0),
            (geometry.bottom().min(safe.bottom()) - y).max(0.0),
        )
    }

    pub(crate) fn deferred_backdrop(&self) -> Option<WindowBackdrop> {
        self.should_defer_backdrop().then(|| self.backdrop())
    }

    fn should_defer_backdrop(&self) -> bool {
        self.deferred_backdrop && self.shadow_elevation != ElevationRole::Flat
    }

    fn backdrop(&self) -> WindowBackdrop {
        WindowBackdrop {
            size: self.size,
            corner_radius: self.effective_corner_radius(),
            background_color: self.background_color,
            window_geometry_insets: self.window_geometry_insets,
            shadow_elevation: self.shadow_elevation,
            shadow_color: ColorPalette::current().window_shadow(),
        }
    }

    fn window_geometry_rect(&self, origin: Point) -> Rect {
        let insets = self.window_geometry_insets;
        Rect::from_xywh(
            origin.x + insets.left,
            origin.y + insets.top,
            (self.size.width - insets.left - insets.right).max(1.0),
            (self.size.height - insets.top - insets.bottom).max(1.0),
        )
    }

    fn window_geometry_size(&self) -> Size {
        self.window_geometry_rect(Point::ZERO).size
    }

    /// Get the window background color.
    pub fn background_color(&self) -> Color {
        self.background_color
    }

    /// Return the radius currently applied to the outer surface.
    pub fn effective_corner_radius(&self) -> f32 {
        if self.decoration.frame.is_custom() || self.shadow_elevation != ElevationRole::Flat {
            self.corner_radius.max(0.0)
        } else {
            0.0
        }
    }

    fn update_from_window_info(&mut self, info: &WindowInfo) -> UpdateResult {
        let changed = self.size != info.size
            || self.decoration != info.decoration
            || self.corner_radius != info.corner_radius
            || self.background_color != info.background_color
            || self.window_geometry_insets != info.window_geometry_insets
            || self.shadow_elevation != info.shadow_elevation;

        self.size = info.size;
        self.decoration = info.decoration;
        self.corner_radius = info.corner_radius.max(0.0);
        self.background_color = info.background_color;
        self.window_geometry_insets = info.window_geometry_insets;
        self.shadow_elevation = info.shadow_elevation;

        if changed {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    /// Get close button rect (matching Scarlet_old)
    fn close_button_rect(&self, width: u32) -> Rect {
        self.control_button_rect(width, 0)
    }

    fn maximize_button_rect(&self, width: u32) -> Rect {
        self.control_button_rect(width, 1)
    }

    fn minimize_button_rect(&self, width: u32) -> Rect {
        self.control_button_rect(width, 2)
    }

    /// Get control button rects (matching Scarlet_old)
    fn control_button_rect(&self, width: u32, index_from_right: u32) -> Rect {
        if width < TITLEBAR_CONTROL_COUNT {
            return Rect::zero();
        }

        let base_seg_w = close_button_size() + close_button_margin() * 2;
        let seg_w = if width >= base_seg_w * TITLEBAR_CONTROL_COUNT {
            base_seg_w
        } else {
            (width / TITLEBAR_CONTROL_COUNT).max(1)
        };
        let total_w = seg_w.saturating_mul(TITLEBAR_CONTROL_COUNT).min(width);
        let right_x0 = (width - total_w) as i32;
        let x = right_x0 + (total_w as i32) - (seg_w as i32) * (index_from_right as i32 + 1);
        Rect::from_xywh(x as f32, 0.0, seg_w as f32, titlebar_height() as f32)
    }

    /// Fill of a titlebar button: that of the titlebar, with some of its text
    /// color while the pointer is over the button or presses it.
    fn button_color(palette: &ColorPalette, state: u8) -> Color {
        let opacity = match state {
            1 => 0.11,
            2 => 0.19,
            _ => 0.0,
        };
        Self::over_titlebar(palette, opacity)
    }

    fn button_icon_color(palette: &ColorPalette) -> Color {
        Self::over_titlebar(palette, 0.88)
    }

    /// The titlebar with its text color above it.
    fn over_titlebar(palette: &ColorPalette, opacity: f32) -> Color {
        palette
            .window_titlebar_text_active()
            .with_opacity(opacity)
            .blend_over(palette.window_titlebar_background())
    }

    /// Draw the window background and titlebar using Canvas
    fn draw(&mut self) {
        let width = libm::ceilf(self.size.width) as usize;
        let height = libm::ceilf(self.size.height) as usize;
        let custom_frame = self.decoration.frame.is_custom();
        let geometry = self.window_geometry_rect(Point::ZERO);

        // Create or resize buffer
        let w = width as u32;
        let h = height as u32;
        let needs_resize = self
            .buffer
            .as_ref()
            .map_or(true, |b| b.logical_width() != w || b.logical_height() != h);
        if needs_resize {
            if crate::debug::is_enabled() {
                crate::logln!("[WindowRenderObject] Creating buffer: {}x{}", width, height);
            }
            self.buffer = Some(Buffer::from_logical_dimensions(w, h));
        }

        if let Some(ref mut buffer) = self.buffer {
            use crate::graphics::Canvas;
            let mut canvas = Canvas::for_buffer(buffer);
            let w = canvas.width();
            let h = canvas.height();

            // Shadow outsets remain transparent in the legacy buffer path.
            // Retained rendering below supplies the real blurred shadow.
            canvas.fill_rect(0, 0, w, h, Color::TRANSPARENT);
            let geometry_x = geometry.origin.x.max(0.0) as i32;
            let geometry_y = geometry.origin.y.max(0.0) as i32;
            let geometry_width = geometry.size.width.max(1.0) as u32;
            let geometry_height = geometry.size.height.max(1.0) as u32;
            canvas.fill_rect(
                geometry_x,
                geometry_y,
                geometry_width,
                geometry_height,
                self.background_color,
            );

            // Draw border
            if custom_frame {
                Self::draw_border_canvas(
                    &mut canvas,
                    geometry_x,
                    geometry_y,
                    geometry_width,
                    geometry_height,
                );
            }
        }
    }

    /// Draw the simplified titlebar fallback using the Canvas API.
    fn draw_titlebar_canvas_with_states(
        title: &str,
        focused: bool,
        canvas: &mut crate::graphics::Canvas,
        width: u32,
        _height: u32,
        close_button_state: u8,
        maximize_button_state: u8,
        minimize_button_state: u8,
        draw_frame_edges: bool,
    ) {
        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject] draw_titlebar_canvas: width={}, title='{}'",
                width,
                title
            );
        }

        let palette = ColorPalette::current();
        let base_color = palette.window_titlebar_background();

        let close_rect = Self::control_button_rect_static(width, 0);
        let maximize_rect = Self::control_button_rect_static(width, 1);
        let minimize_rect = Self::control_button_rect_static(width, 2);

        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject] close_rect: origin={:?}, size={:?}",
                close_rect.origin,
                close_rect.size
            );
        }

        // Button colors based on hover/pressed state
        let close_color = Self::button_color(&palette, close_button_state);
        let maximize_color = Self::button_color(&palette, maximize_button_state);
        let minimize_color = Self::button_color(&palette, minimize_button_state);

        // Draw titlebar with button colors
        for y in 0..titlebar_height() {
            // No corner rounding (WINDOW_CORNER_RADIUS = 0)
            canvas.fill_rect(0, y as i32, width, 1, base_color);
            canvas.fill_rect(
                close_rect.origin.x as i32,
                y as i32,
                close_rect.size.width as u32,
                1,
                close_color,
            );
            canvas.fill_rect(
                maximize_rect.origin.x as i32,
                y as i32,
                maximize_rect.size.width as u32,
                1,
                maximize_color,
            );
            canvas.fill_rect(
                minimize_rect.origin.x as i32,
                y as i32,
                minimize_rect.size.width as u32,
                1,
                minimize_color,
            );
        }

        let title_x: i32 = 10;
        let title_y = title_text_top() as i32;
        let title_font_size = style::metrics().chrome_title_font_size;
        let title_color = if focused {
            palette.window_titlebar_text_active()
        } else {
            palette.window_titlebar_text_inactive()
        };
        let title_padding_right: f32 = 4.0;

        // minimize is the leftmost control button (index_from_right=2)
        let available_width = if minimize_rect.origin.x > title_x as f32 {
            (minimize_rect.origin.x - title_x as f32 - title_padding_right).max(0.0) as u32
        } else {
            0
        };

        let display_title = if available_width == 0 {
            alloc::string::String::new()
        } else {
            let full_width = crate::graphics::measure_text_sized(title, title_font_size).0;
            if full_width <= available_width {
                alloc::string::String::from(title)
            } else {
                let ellipsis = "...";
                let ellipsis_width =
                    crate::graphics::measure_text_sized(ellipsis, title_font_size).0;
                let max_text_width = available_width.saturating_sub(ellipsis_width);

                // binary search: find longest char prefix that fits within max_text_width
                let chars: Vec<char> = title.chars().collect();
                let mut lo = 0usize;
                let mut hi = chars.len();
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    let prefix: String = chars[..mid].iter().collect();
                    let pw = crate::graphics::measure_text_sized(&prefix, title_font_size).0;
                    if pw <= max_text_width {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                // lo is the first index where prefix doesn't fit; lo chars fit
                let cut = lo.min(chars.len());
                let mut result: alloc::string::String = chars[..cut].iter().collect();
                result.push_str(ellipsis);
                result
            }
        };

        canvas.draw_text_sized(
            title_x,
            title_y,
            &display_title,
            title_color,
            title_font_size,
        );

        // Draw button icons (exact Scarlet_old design)
        let icon_color = Self::button_icon_color(&palette);

        // Close button: X mark (double-stroke lines)
        let cx = close_rect.origin.x + close_rect.size.width / 2.0;
        let cy = close_rect.origin.y + close_rect.size.height / 2.0;
        let size: i32 = 10;
        let half = size / 2;
        let x0 = cx as i32 - half;
        let x1 = cx as i32 + half - 1;
        let y0 = cy as i32 - half;
        let y1 = cy as i32 + half - 1;
        canvas.draw_line(x0, y0, x1, y1, icon_color);
        canvas.draw_line(x1, y0, x0, y1, icon_color);

        // Maximize button: square outline
        let mx = maximize_rect.origin.x + maximize_rect.size.width / 2.0;
        let my = maximize_rect.origin.y + maximize_rect.size.height / 2.0;
        let msize: i32 = 10;
        let mhalf = msize / 2;
        let mx0 = mx as i32 - mhalf;
        let my0 = my as i32 - mhalf;
        canvas.draw_rect(mx0, my0, msize as u32, msize as u32, icon_color);

        // Minimize button: horizontal line
        let nx = minimize_rect.origin.x + minimize_rect.size.width / 2.0;
        let ny = minimize_rect.origin.y + minimize_rect.size.height / 2.0 + 3.0;
        let nsize: i32 = 12;
        let nhalf = nsize / 2;
        canvas.draw_line(
            nx as i32 - nhalf,
            ny as i32,
            nx as i32 + nhalf,
            ny as i32,
            icon_color,
        );

        // Draw border at bottom of titlebar (matching slint-scarlet)
        let border_color = palette.window_titlebar_border();
        canvas.draw_line(
            0,
            titlebar_height() as i32 - 1,
            width as i32 - 1,
            titlebar_height() as i32 - 1,
            border_color,
        );

        // The titlebar is composited above the window background, so it must
        // carry the border segments that overlap its own bounds.
        if draw_frame_edges && width > 0 {
            let outer_border_color = palette.window_border();
            canvas.draw_line(0, 0, width as i32 - 1, 0, outer_border_color);
            canvas.draw_line(0, 0, 0, titlebar_height() as i32 - 1, outer_border_color);
            canvas.draw_line(
                width as i32 - 1,
                0,
                width as i32 - 1,
                titlebar_height() as i32 - 1,
                outer_border_color,
            );
        }
    }

    /// Static helper for button rect calculation
    fn control_button_rect_static(width: u32, index_from_right: u32) -> Rect {
        if width < TITLEBAR_CONTROL_COUNT {
            return Rect::zero();
        }

        let base_seg_w = close_button_size() + close_button_margin() * 2;
        let seg_w = if width >= base_seg_w * TITLEBAR_CONTROL_COUNT {
            base_seg_w
        } else {
            (width / TITLEBAR_CONTROL_COUNT).max(1)
        };
        let total_w = seg_w.saturating_mul(TITLEBAR_CONTROL_COUNT).min(width);
        let right_x0 = (width - total_w) as i32;
        let x = right_x0 + (total_w as i32) - (seg_w as i32) * (index_from_right as i32 + 1);
        Rect::from_xywh(x as f32, 0.0, seg_w as f32, titlebar_height() as f32)
    }

    /// Draw window border (exact Scarlet_old design)
    fn draw_border_canvas(
        canvas: &mut crate::graphics::Canvas,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) {
        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject] draw_border_canvas: {}x{}",
                width,
                height
            );
        }

        // Match the titlebar outline: one physical-looking stroke, no extra inner highlight.
        let border_color = ColorPalette::current().window_border();
        if width == 0 || height == 0 {
            return;
        }

        canvas.draw_rect(x, y, width, height, border_color);
    }
}

impl ElementRenderObject for WindowRenderObject {
    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        WindowRenderObject::set_safe_area_insets(self, insets);
    }

    fn child_safe_area_insets(&self, insets: EdgeInsets) -> EdgeInsets {
        self.content_safe_area_edges.remaining(insets)
    }
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let width = if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
            constraints.max_width.max(constraints.min_width)
        } else {
            self.size.width
        };

        let height = if constraints.max_height.is_finite() && constraints.max_height > 0.0 {
            constraints.max_height.max(constraints.min_height)
        } else {
            self.size.height
        };

        self.size = Size { width, height };
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject::layout] START: constraints=({:?}, {:?}) -> ({:?}, {:?})",
                constraints.min_width,
                constraints.min_height,
                constraints.max_width,
                constraints.max_height
            );
        }

        let size = self.layout(constraints);
        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject::layout] size={}x{}",
                size.width,
                size.height
            );
        }

        let content_layout = WindowContentLayout::for_decoration(self.decoration);
        let content_offset = content_layout.offset();
        let decoration_size = content_layout.decoration_size();
        let window_geometry = self.safe_window_geometry_rect();
        let content_geometry = self.window_geometry_respecting_safe_area(
            self.content_safe_area_edges.select(self.safe_area_insets),
        );
        let content_x = content_geometry.origin.x + content_offset.x;
        let content_y = content_geometry.origin.y + content_offset.y;
        let content_width =
            libm::ceilf(content_geometry.size.width - decoration_size.width).max(1.0);
        let content_height =
            libm::ceilf(content_geometry.size.height - decoration_size.height).max(1.0);

        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject::layout] content_area: x={}, y={}, size={}x{}",
                content_x,
                content_y,
                content_width,
                content_height
            );
        }

        if self.decoration.title_bar.is_custom()
            && let Some(titlebar) = children.get_mut(0)
        {
            titlebar.set_safe_area_insets(EdgeInsets::ZERO);
            titlebar.layout(LayoutConstraints::tight(
                window_geometry.size.width,
                titlebar_height() as f32,
            ));
            titlebar.set_position(window_geometry.origin);
        }

        let content_index = if self.decoration.title_bar.is_custom() {
            1
        } else {
            0
        };
        if let Some(child) = children.get_mut(content_index) {
            child.set_safe_area_insets(
                self.content_safe_area_edges
                    .remaining(self.safe_area_insets),
            );
            let child_constraints = LayoutConstraints::loose(content_width, content_height);
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[WindowRenderObject::layout] child_constraints=({:?}, {:?}) -> ({:?}, {:?})",
                    child_constraints.min_width,
                    child_constraints.min_height,
                    child_constraints.max_width,
                    child_constraints.max_height
                );
            }
            let child_size = child.layout(child_constraints);
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[WindowRenderObject::layout] child size={}x{}",
                    child_size.width,
                    child_size.height
                );
            }
            child.set_position(Point::new(content_x, content_y));
        }

        size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        self.window_geometry_rect(Point::ZERO).contains(point)
    }

    fn render(&mut self) {
        if self.should_defer_backdrop() {
            self.buffer = None;
            return;
        }
        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject] render: size={}x{}, decoration={:?}",
                self.size.width,
                self.size.height,
                self.decoration
            );
        }
        self.draw();
        if crate::debug::is_enabled() {
            crate::logln!(
                "[WindowRenderObject] render: complete, buffer={}",
                self.buffer.is_some()
            );
        }
    }

    fn get_buffer(&self) -> Option<&Buffer> {
        if self.should_defer_backdrop() {
            None
        } else {
            self.buffer.as_ref()
        }
    }

    fn clear_buffer(&mut self) {
        self.buffer = None;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        if self.should_defer_backdrop() {
            return false;
        }
        self.backdrop().paint(ctx, origin);
        true
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let border_rect = self.window_geometry_rect(origin);
        if self.decoration.frame.is_custom()
            && border_rect.size.width > 0.0
            && border_rect.size.height > 0.0
        {
            let border_color = ColorPalette::current().window_border();
            let stroke_width = WINDOW_BORDER_WIDTH as f32;
            ctx.stroke_rounded_rect(
                border_rect,
                self.effective_corner_radius(),
                stroke_width,
                border_color,
            );
            return true;
        }
        false
    }

    fn clip_bounds(&self, origin: Point) -> Option<(Rect, f32)> {
        Some((
            self.window_geometry_rect(origin),
            self.effective_corner_radius(),
        ))
    }

    fn update(&mut self, _new_view: &dyn View) -> UpdateResult {
        UpdateResult::NoChange
    }
}

#[cfg(test)]
#[path = "window_tablet_tests.rs"]
mod tablet_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_preference_keeps_allocated_size_and_real_preference_changes_still_update() {
        let view = Window::new("Allocated", crate::views::Spacer::new())
            .decorated(false)
            .shadow(false)
            .size(Size::new(860., 560.));
        let mut element = view.create_element();
        element.layout(LayoutConstraints::tight(540., 680.));
        assert!(matches!(element.update(&view), UpdateResult::NoChange));
        assert_eq!(
            element.render_object().unwrap().size(),
            Size::new(540., 680.)
        );
        let changed = Window::new("Allocated", crate::views::Spacer::new())
            .decorated(false)
            .shadow(false)
            .size(Size::new(900., 600.));
        assert!(matches!(element.update(&changed), UpdateResult::Updated));
        assert_eq!(
            element.render_object().unwrap().size(),
            Size::new(900., 600.)
        );
        // The platform can retain a tiled allocation after a new preference.
        element.layout(LayoutConstraints::tight(540., 680.));
        assert!(matches!(element.update(&changed), UpdateResult::NoChange));
        element.layout(LayoutConstraints::tight(600., 700.));
        assert!(matches!(element.update(&changed), UpdateResult::NoChange));
        assert_eq!(
            element.render_object().unwrap().size(),
            Size::new(600., 700.)
        );
        let restyled = changed.background_color(Color::RED);
        assert!(matches!(element.update(&restyled), UpdateResult::Updated));
        assert_eq!(
            element.render_object().unwrap().size(),
            Size::new(600., 700.)
        );
    }
    use crate::event::{
        Event, GesturePhase, Phase, TouchChange, TouchGesture, TouchPhase, WindowEvent,
    };
    use crate::input_environment::{InputEnvironment, install_test_input_environment};
    use crate::views::Text;

    #[test]
    fn system_overlay_does_not_reserve_a_custom_titlebar_or_border() {
        let decoration = WindowDecoration::SYSTEM_OVERLAY;
        assert!(decoration.frame.is_system());
        assert!(decoration.title_bar.is_system());
        assert!(!decoration.has_custom_chrome());
        let layout = WindowContentLayout::for_decoration(decoration);
        assert_eq!(layout.decoration_size(), Size::ZERO);
        let window =
            Window::new("Overlay", crate::views::Text::new("Content")).decoration(decoration);
        assert_eq!(window.window_decoration(), decoration);
    }

    #[test]
    fn opaque_backdrop_culls_only_fully_hidden_shadow_pixels() {
        use crate::renderer::CpuPaintRenderer;

        for scale in [1_000, 1_250, 2_000] {
            for alpha in [1.0, 0.6] {
                for origin in [Point::ZERO, Point::new(2.25, 3.5)] {
                    let backdrop = WindowBackdrop {
                        size: Size::new(100.0, 80.0),
                        corner_radius: 12.0,
                        background_color: Color::rgb(70u8, 110u8, 160u8).with_opacity(alpha),
                        window_geometry_insets: EdgeInsets::new(12.0, 10.0, 12.0, 14.0),
                        shadow_elevation: ElevationRole::Window,
                        shadow_color: Color::BLACK.with_opacity(0.4),
                    };
                    let mut reference = PaintContext::new();
                    backdrop.paint_shadow(&mut reference, backdrop.window_geometry_rect(origin));
                    backdrop.paint_body(&mut reference, origin);
                    let mut actual = PaintContext::new();
                    let shadows = backdrop.retained_shadow_lists();
                    let mut body = PaintContext::new();
                    backdrop.paint_body(&mut body, Point::ZERO);
                    backdrop.paint_retained(
                        &mut actual,
                        origin,
                        None,
                        &shadows,
                        &body.into_display_list(),
                    );
                    let render = |context: &PaintContext<'_>| {
                        let mut buffer = Buffer::from_logical_dimensions_with_scale(104, 86, scale);
                        let mut renderer = CpuPaintRenderer::new(
                            Size::new(104.0, 86.0),
                            scale,
                            Color::TRANSPARENT,
                        );
                        renderer.execute_into_external_buffer(
                            &mut buffer,
                            Color::TRANSPARENT,
                            context,
                            None,
                        );
                        buffer
                    };
                    let expected = render(&reference);
                    let rendered = render(&actual);
                    for y in 0..expected.height() {
                        for x in 0..expected.width() {
                            assert_eq!(
                                rendered.get_pixel(x, y),
                                expected.get_pixel(x, y),
                                "scale={scale} alpha={alpha} pixel=({x},{y})"
                            );
                        }
                    }
                    if alpha < 1.0 {
                        assert_eq!(
                            actual.flattened().commands().len(),
                            reference.commands().len()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn window_decoration_defers_to_backend_and_legacy_api_remains_explicit() {
        let default_window = Window::new("Default", Text::new("Content"));
        assert_eq!(default_window.decoration, WindowDecoration::DEFAULT);
        assert_eq!(default_window.get_decoration(), WindowDecoration::CUSTOM);
        assert!(default_window.is_decorated());

        let frameless = default_window.clone().decorated(false);
        assert_eq!(frameless.get_decoration(), WindowDecoration::NONE);
        assert!(!frameless.is_decorated());

        let custom = frameless.decorated(true);
        assert_eq!(custom.get_decoration(), WindowDecoration::CUSTOM);
    }

    #[test]
    fn window_geometry_insets_reach_platform_metadata_and_clamp_negative_edges() {
        let window = Window::new("Shadowed", Text::new("Content"))
            .window_geometry_insets(EdgeInsets::new(10.0, 6.0, -4.0, 14.0));

        assert_eq!(
            window.window_info().window_geometry_insets,
            EdgeInsets::new(10.0, 6.0, 0.0, 14.0)
        );
    }

    #[test]
    fn forced_standard_shadow_expands_surface_without_shrinking_managed_size() {
        let managed_size = Size::new(800.0, 600.0);
        let window = Window::new("Shadowed", Text::new("Content"))
            .size(managed_size)
            .shadow(true);
        let info = window.window_info();
        let outsets = ElevationRole::Window.paint_outsets();

        assert_eq!(info.shadow_elevation, ElevationRole::Window);
        assert_eq!(info.window_geometry_insets, outsets);
        assert_eq!(info.size, size_with_outsets(managed_size, outsets));
        assert!(!info.platform_surface_is_opaque());

        let render = WindowRenderObject::from_window_info(&info);
        assert_eq!(render.window_geometry_size(), managed_size);
        assert!(!render.hit_test(Point::new(0.0, 0.0)));
        assert!(render.hit_test(Point::new(outsets.left, outsets.top)));
    }

    #[test]
    fn explicit_shadow_disable_preserves_legacy_surface_geometry() {
        let size = Size::new(800.0, 600.0);
        let info = Window::new("Flat", Text::new("Content"))
            .size(size)
            .shadow(false)
            .window_info();

        assert_eq!(info.size, size);
        assert_eq!(info.window_geometry_insets, EdgeInsets::ZERO);
        assert_eq!(info.shadow_elevation, ElevationRole::Flat);
    }

    #[test]
    fn frameless_floating_window_expands_around_the_managed_body_once() {
        let body_size = Size::new(304.0, 240.0);
        let window = Window::new("Popover", Text::new("Content"))
            .size(body_size)
            .decorated(false)
            .corner_radius(8.0)
            .shadow_elevation(ElevationRole::Floating);
        let info = window.window_info();
        let outsets = ElevationRole::Floating.paint_outsets();

        assert_eq!(info.size, size_with_outsets(body_size, outsets));
        assert_eq!(info.window_geometry_insets, outsets);
        assert_eq!(info.effective_corner_radius(), 8.0);

        let render = WindowRenderObject::from_window_info(&info);
        assert_eq!(render.window_geometry_size(), body_size);
        assert_eq!(render.effective_corner_radius(), 8.0);
    }

    #[test]
    fn frame_and_titlebar_contribute_layout_independently() {
        let custom = WindowContentLayout::for_decoration(WindowDecoration::CUSTOM);
        assert_eq!(custom.offset(), Point::new(1.0, titlebar_height() as f32));
        assert_eq!(
            custom.decoration_size(),
            Size::new(2.0, titlebar_height() as f32 + 1.0)
        );

        let system_frame_custom_titlebar = WindowContentLayout::for_decoration(
            WindowDecoration::new(WindowFrame::System, WindowTitleBar::Custom),
        );
        assert_eq!(
            system_frame_custom_titlebar.offset(),
            Point::new(0.0, titlebar_height() as f32)
        );
        assert_eq!(
            system_frame_custom_titlebar.decoration_size(),
            Size::new(0.0, titlebar_height() as f32)
        );

        let custom_frame_no_titlebar = WindowContentLayout::for_decoration(WindowDecoration::new(
            WindowFrame::Custom,
            WindowTitleBar::None,
        ));
        assert_eq!(custom_frame_no_titlebar.offset(), Point::new(1.0, 1.0));
        assert_eq!(
            custom_frame_no_titlebar.decoration_size(),
            Size::new(2.0, 2.0)
        );

        for decoration in [WindowDecoration::SYSTEM, WindowDecoration::NONE] {
            let layout = WindowContentLayout::for_decoration(decoration);
            assert_eq!(layout.offset(), Point::ZERO);
            assert_eq!(layout.decoration_size(), Size::ZERO);
        }
    }

    #[test]
    fn csd_visual_geometry_stays_stable_across_posture_changes() {
        let desktop = InputEnvironment::desktop();
        let _environment_guard = install_test_input_environment(desktop);
        let desktop_offset = WindowContentLayout::for_decoration(WindowDecoration::CUSTOM).offset();
        let desktop_title_top = title_text_top();
        let render_object = WindowRenderObject::new(
            String::from("Test"),
            Size::new(400.0, 300.0),
            WindowDecoration::CUSTOM,
            10.0,
            Color::WHITE,
        );
        let desktop_control = render_object.close_button_rect(400);

        let touch = InputEnvironment::new(1, Some(true), None, true, false, false, false);
        crate::input_environment::install_input_environment(touch);
        let touch_offset = WindowContentLayout::for_decoration(WindowDecoration::CUSTOM).offset();
        let touch_title_top = title_text_top();
        let touch_control = render_object.close_button_rect(400);

        assert_eq!(touch_offset, desktop_offset);
        assert_eq!(touch_title_top, desktop_title_top);
        assert_eq!(touch_control, desktop_control);
    }

    #[test]
    fn titlebar_touch_tap_activates_only_the_button_pressed() {
        let window = Window::new("Touch", Text::new("Content"))
            .size(Size::new(400.0, 300.0))
            .shadow(false);
        let mut element = window.create_element();
        element.layout(LayoutConstraints::tight(400.0, 300.0));
        let close = element
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<WindowRenderObject>()
            .unwrap()
            .close_button_rect(400);
        let x = (close.origin.x + close.size.width / 2.0) as i32;
        let y = (close.origin.y + close.size.height / 2.0) as i32;
        let change = TouchChange {
            seat_id: 1,
            serial: 1,
            time_ns: 1,
            id: 9,
            phase: TouchPhase::Down,
            x,
            y,
            pressure: None,
            touch_major: None,
        };

        assert!(element.handle_event(&Event::Touch(change), Phase::Capture));
        assert!(element.handle_event(
            &Event::Touch(TouchChange {
                phase: TouchPhase::Up,
                ..change
            }),
            Phase::Capture,
        ));
        assert_eq!(element.take_window_action(), None);
        assert!(element.handle_event(
            &Event::TouchGesture(TouchGesture::Tap { id: 9, x, y }),
            Phase::Capture,
        ));
        assert_eq!(
            element.take_window_action(),
            Some(WindowEvent::CloseRequested)
        );

        assert!(element.handle_event(&Event::Touch(change), Phase::Capture));
        assert!(element.handle_event(
            &Event::TouchGesture(TouchGesture::CancelPress { id: 9 }),
            Phase::Capture,
        ));
        assert!(!element.handle_event(
            &Event::TouchGesture(TouchGesture::Tap { id: 9, x, y }),
            Phase::Capture,
        ));
        assert_eq!(element.take_window_action(), None);
    }

    #[test]
    fn inset_custom_titlebar_uses_the_same_origin_and_width_for_touch_input() {
        let window = Window::new("Inset chrome", Text::new("Content"))
            .size(Size::new(400., 300.))
            .decoration(WindowDecoration::CUSTOM)
            .shadow(false);
        let mut element = window.create_element();
        element
            .render_object_mut()
            .unwrap()
            .as_any_mut()
            .downcast_mut::<WindowRenderObject>()
            .unwrap()
            .set_safe_area_insets(EdgeInsets::new(13., 47., 17., 29.));
        element.layout(LayoutConstraints::tight(400., 300.));
        let render = element
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<WindowRenderObject>()
            .unwrap();
        let geometry = render.safe_window_geometry_rect();
        let close = render.close_button_rect(geometry.size.width as u32);
        let x = (geometry.origin.x + close.center().x) as i32;
        let y = (geometry.origin.y + close.center().y) as i32;
        let change = TouchChange {
            seat_id: 1,
            serial: 1,
            time_ns: 1,
            id: 91,
            phase: TouchPhase::Down,
            x,
            y,
            pressure: None,
            touch_major: None,
        };
        assert!(!element.handle_event(
            &Event::Touch(TouchChange { y: 10, ..change }),
            Phase::Capture
        ));
        assert!(element.handle_event(&Event::Touch(change), Phase::Capture));
        assert!(element.handle_event(
            &Event::TouchGesture(TouchGesture::Tap { id: 91, x, y }),
            Phase::Capture
        ));
        assert_eq!(
            element.take_window_action(),
            Some(WindowEvent::CloseRequested)
        );
    }

    #[test]
    fn dragging_the_titlebar_by_touch_requests_a_window_move() {
        let window = Window::new("Touch", Text::new("Content"))
            .size(Size::new(400.0, 300.0))
            .shadow(false);
        let mut element = window.create_element();
        element.layout(LayoutConstraints::tight(400.0, 300.0));

        assert!(element.handle_event(
            &Event::TouchGesture(TouchGesture::Drag {
                id: 7,
                phase: GesturePhase::Started,
                x: 150,
                y: 16,
                delta_x: 30,
                delta_y: 0,
            }),
            Phase::Capture,
        ));
        assert_eq!(
            element.take_window_action(),
            Some(WindowEvent::MoveRequested)
        );
    }

    #[test]
    fn system_decoration_omits_scarletui_titlebar_and_reaches_window_info() {
        let window =
            Window::new("System", Text::new("Content")).decoration(WindowDecoration::SYSTEM);
        assert_eq!(window.get_decoration(), WindowDecoration::SYSTEM);
        assert!(window.is_decorated());
        assert_eq!(window.window_info().decoration, WindowDecoration::SYSTEM);

        let element = window.create_element();
        assert_eq!(element.children().len(), 1);
    }

    #[test]
    fn geometry_observes_content_viewport_for_every_decoration_and_resize() {
        use crate::{element::ElementTree, view::ViewExt};
        use alloc::rc::Rc;
        use core::cell::RefCell;
        for decoration in [
            WindowDecoration::SYSTEM,
            WindowDecoration::CUSTOM,
            WindowDecoration::NONE,
            WindowDecoration::new(WindowFrame::System, WindowTitleBar::Custom),
        ] {
            for shadow in [false, true] {
                let observed = Rc::new(RefCell::new(Vec::new()));
                let values = observed.clone();
                let content = Text::new("Small content")
                    .frame(f32::INFINITY, f32::INFINITY)
                    .on_geometry_change(
                        |geometry| geometry.size(),
                        move |size| values.borrow_mut().push(size),
                    );
                let window = Window::new("Geometry", content)
                    .decoration(decoration)
                    .shadow(shadow);
                let mut tree = ElementTree::new();
                tree.set_root(window.create_element());
                let insets = window.window_info().window_geometry_insets;
                let chrome = WindowContentLayout::for_decoration(decoration).decoration_size();
                for surface in [
                    Size::new(800., 600.),
                    Size::new(430., 270.),
                    Size::new(1024., 768.),
                ] {
                    let expected = Size::new(
                        surface.width - insets.left - insets.right - chrome.width,
                        surface.height - insets.top - insets.bottom - chrome.height,
                    );
                    tree.layout(LayoutConstraints::tight(surface.width, surface.height));
                    assert_eq!(observed.borrow().last(), Some(&expected));
                    let notifications = observed.borrow().len();
                    tree.layout(LayoutConstraints::tight(surface.width, surface.height));
                    assert_eq!(observed.borrow().len(), notifications);
                }
            }
        }
    }

    #[test]
    fn platform_default_resolves_without_overwriting_explicit_ownership() {
        for backend in [WindowDecoration::SYSTEM, WindowDecoration::CUSTOM] {
            assert_eq!(WindowDecoration::DEFAULT.resolve_with(backend), backend);
            for explicit in [
                WindowDecoration::CUSTOM,
                WindowDecoration::SYSTEM,
                WindowDecoration::NONE,
            ] {
                assert_eq!(explicit.resolve_with(backend), explicit);
            }
            assert_eq!(
                WindowDecoration::new(WindowFrame::PlatformDefault, WindowTitleBar::None)
                    .resolve_with(backend),
                WindowDecoration::new(backend.frame, WindowTitleBar::None)
            );
            assert_eq!(
                WindowDecoration::new(WindowFrame::None, WindowTitleBar::PlatformDefault)
                    .resolve_with(backend),
                WindowDecoration::new(WindowFrame::None, backend.title_bar)
            );
        }
        assert_eq!(WindowDecoration::default(), WindowDecoration::DEFAULT);
    }

    #[test]
    fn frame_and_titlebar_builder_methods_do_not_overwrite_each_other() {
        let window = Window::new("Mixed", Text::new("Content"))
            .window_frame(WindowFrame::System)
            .window_title_bar(WindowTitleBar::Custom);
        assert_eq!(
            window.get_decoration(),
            WindowDecoration::new(WindowFrame::System, WindowTitleBar::Custom)
        );
        assert_eq!(window.create_element().children().len(), 2);
    }
}
