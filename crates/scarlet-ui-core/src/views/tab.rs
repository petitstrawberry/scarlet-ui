//! TabView - tabbed content container.
//!
//! `TabView` renders a tab strip and builds only the selected tab content as a
//! child element. Non-selected tab pages are not present in the element tree.

use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRole,
};
use crate::color::{Color, ColorPalette};
use crate::element::{
    ComponentElement, Element, RenderObject, LayoutConstraints, RenderElement,
};
use crate::event::{
    Event, GesturePhase, MouseButton, MouseEvent, Phase, TouchDragAxis, TouchGesture, TouchPhase,
};
use crate::geometry::{Affine, EdgeInsets, Point, Rect, Size};
use crate::graphics;
use crate::input_environment::InteractionMode;
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::reaction::{self, Mark, Slide, Span};
use crate::views::style;
use crate::views::style::Glass;
use crate::views::{Badge, HorizontalSizeClass, WindowSizeClass, badge};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::Cell;
use core::time::Duration;

/// Room between the bar and the face of the selected tab.
const FACE_INSET: f32 = 3.0;

/// How far the lens of a held tab goes beyond the glass bar on each side.
const LENS_RISE: f32 = 4.0;

/// Policy that determines where a [`TabView`] places its tab bar.
///
/// `Automatic` follows the current window width: compact windows use a bottom
/// tab bar, while regular and expanded windows keep tabs at the top. Explicit
/// placements always win over adaptive layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabBarPlacement {
    /// Resolve the placement from the current window size.
    #[default]
    Automatic,
    /// Place the tab bar above the selected content.
    Top,
    /// Place the tab bar below the selected content.
    Bottom,
}

/// Concrete tab-bar edge after resolving a [`TabBarPlacement`] policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabBarPosition {
    /// The tab bar occupies the top edge of the view.
    Top,
    /// The tab bar occupies the bottom edge of the view.
    Bottom,
}

impl TabBarPlacement {
    /// Resolve this placement policy for an interaction mode.
    ///
    /// # Arguments
    ///
    /// * `interaction_mode` - Retained for source compatibility and ignored.
    ///
    /// # Returns
    ///
    /// The concrete top or bottom tab-bar position.
    pub const fn resolve(self, _interaction_mode: InteractionMode) -> TabBarPosition {
        match self {
            Self::Automatic => TabBarPosition::Top,
            Self::Top => TabBarPosition::Top,
            Self::Bottom => TabBarPosition::Bottom,
        }
    }

    /// Resolve this placement from one window's actual logical bounds.
    ///
    /// # Arguments
    ///
    /// * `available_size` - Logical size available to the tab view.
    ///
    /// # Returns
    ///
    /// Bottom placement for compact windows and top placement otherwise.
    pub const fn resolve_for_size(self, available_size: Size) -> TabBarPosition {
        match self {
            Self::Automatic => {
                if matches!(
                    WindowSizeClass::for_size(available_size).horizontal,
                    HorizontalSizeClass::Compact
                ) {
                    TabBarPosition::Bottom
                } else {
                    TabBarPosition::Top
                }
            }
            Self::Top => TabBarPosition::Top,
            Self::Bottom => TabBarPosition::Bottom,
        }
    }
}

/// A single tab item used by [`TabView`].
#[derive(Clone)]
pub struct TabItem {
    label: String,
    badge: Option<Badge>,
    content_builder: Rc<dyn Fn() -> Box<dyn View>>,
}

impl TabItem {
    /// Create a tab item.
    ///
    /// # Arguments
    ///
    /// * `label` - Text shown in the tab strip.
    /// * `content_builder` - Closure that builds this tab's content view.
    ///
    /// # Returns
    ///
    /// New tab item.
    pub fn new<V>(label: impl Into<String>, content_builder: impl Fn() -> V + 'static) -> Self
    where
        V: View + 'static,
    {
        let builder = move || -> Box<dyn View> { Box::new(content_builder()) };
        Self {
            label: label.into(),
            badge: None,
            content_builder: Rc::new(builder),
        }
    }

    /// Show a count or a dot after the label. See [`Badge`].
    pub fn badge(mut self, badge: impl Into<Badge>) -> Self {
        self.badge = Some(badge.into()).filter(Badge::is_shown);
        self
    }

    /// Return the tab label.
    ///
    /// # Returns
    ///
    /// Label text.
    pub fn label(&self) -> &str {
        &self.label
    }

    fn build_content(&self) -> Box<dyn View> {
        (self.content_builder)()
    }
}

/// Colors and optional selected-indicator geometry for a [`TabView`] tab bar.
///
/// Defaults use inset rounded selections without separator or indicator lines.
/// Override these values to match an application's surfaces without replacing
/// the tab bar's interaction behavior.
///
/// These are plain colors: `TabStyle::default()` has those of the view that is
/// being described, see [`ColorPalette::current`]. Tabs without a style of
/// their own follow the palette around them.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TabStyle {
    /// Background of the full tab bar.
    pub background_color: Color,
    /// Background of the selected tab.
    pub selected_color: Color,
    /// Background of a hovered or pressed tab.
    pub hover_color: Color,
    /// Optional divider between the tab bar and its content. Transparent by default.
    pub border_color: Color,
    /// Label color of unselected tabs.
    pub text_color: Color,
    /// Label color of the selected tab.
    pub selected_text_color: Color,
    /// Color of the selected-tab indicator on the content edge.
    pub indicator_color: Color,
    /// Indicator thickness in logical pixels. Zero hides the indicator.
    ///
    /// Negative or non-finite values are treated as zero, and the thickness is
    /// limited to the tab-bar height when painting.
    pub indicator_height: f32,
}

impl Default for TabStyle {
    fn default() -> Self {
        let palette = ColorPalette::current();
        Self {
            background_color: style::surface_color(&palette, style::SurfaceRole::Structural),
            selected_color: palette.surface(),
            hover_color: palette.header_button_hover(),
            border_color: Color::TRANSPARENT,
            text_color: palette.text_secondary(),
            selected_text_color: palette.primary(),
            indicator_color: palette.primary(),
            indicator_height: style::metrics().tab_indicator_height,
        }
    }
}

impl TabStyle {
    /// Background of the full tab bar.
    pub const fn background(mut self, color: Color) -> Self {
        self.background_color = color;
        self
    }

    /// Background of the selected tab.
    pub const fn selected(mut self, color: Color) -> Self {
        self.selected_color = color;
        self
    }

    /// Background of a hovered or pressed tab.
    pub const fn hover(mut self, color: Color) -> Self {
        self.hover_color = color;
        self
    }

    /// Divider between the tab bar and its content.
    pub const fn border(mut self, color: Color) -> Self {
        self.border_color = color;
        self
    }

    /// Label color of unselected tabs.
    pub const fn text(mut self, color: Color) -> Self {
        self.text_color = color;
        self
    }

    /// Label color of the selected tab.
    pub const fn selected_text(mut self, color: Color) -> Self {
        self.selected_text_color = color;
        self
    }

    /// Color and thickness in logical pixels of the selected-tab indicator.
    /// Zero hides it.
    pub const fn indicator(mut self, color: Color, height: f32) -> Self {
        self.indicator_color = color;
        self.indicator_height = height;
        self
    }
}

/// Tabbed content view.
#[derive(Clone)]
pub struct TabView {
    tabs: Vec<TabItem>,
    selected_index: State<usize>,
    tab_bar_height: f32,
    tab_bar_placement: TabBarPlacement,
    tab_padding: f32,
    font_size: f32,
    /// `None` for the standard look, which depends on the palette.
    style: Option<TabStyle>,
    material: Option<Glass>,
}

impl TabView {
    /// Create a tab view with internal selected-index state.
    ///
    /// # Arguments
    ///
    /// * `tabs` - Tab items.
    ///
    /// # Returns
    ///
    /// New tab view.
    pub fn new(tabs: Vec<TabItem>) -> Self {
        Self::with_selected_index(tabs, State::initial(crate::state::generate_state_id()))
    }

    /// Create a tab view with caller-owned selected-index state.
    ///
    /// # Arguments
    ///
    /// * `tabs` - Tab items.
    /// * `selected_index` - State or binding storing the selected tab index.
    ///
    /// # Returns
    ///
    /// New tab view bound to `selected_index`.
    pub fn with_selected_index(
        tabs: Vec<TabItem>,
        selected_index: impl Into<Binding<usize>>,
    ) -> Self {
        Self {
            tabs,
            selected_index: selected_index.into().into_state(),
            tab_bar_height: style::metrics().tab_bar_height,
            tab_bar_placement: TabBarPlacement::Automatic,
            tab_padding: 16.0,
            font_size: 14.0,
            style: None,
            material: Some(Glass::Regular),
        }
    }

    fn current_style(&self) -> TabStyle {
        if let Some(style) = self.style {
            return style;
        }
        let standard = TabStyle::default();
        if self.material.is_none() {
            return standard;
        }
        let palette = ColorPalette::current();
        TabStyle {
            background_color: Color::TRANSPARENT,
            selected_color: palette.primary().with_opacity(0.075),
            hover_color: palette.text().with_opacity(0.045),
            border_color: Color::TRANSPARENT,
            indicator_height: 0.0,
            ..standard
        }
    }

    /// Select shared Bubble Glass (default) or the original solid tab strip.
    /// Resets appearance colors; placement, dimensions and selection are retained.
    /// Apply `.style(...)` afterward to customize the chosen appearance.
    pub fn chrome_style(mut self, appearance: style::ChromeStyle) -> Self {
        self.style = None;
        self.material = match appearance {
            style::ChromeStyle::BubbleGlass => Some(Glass::Regular),
            style::ChromeStyle::Simple => None,
        };
        self
    }

    /// Set the colors and selected indicator of the tab bar.
    ///
    /// # Arguments
    ///
    /// * `style` - Tab-bar appearance. Geometry and selection behavior are unchanged.
    ///
    /// # Returns
    ///
    /// Updated tab view.
    pub fn style(mut self, style: TabStyle) -> Self {
        self.style = Some(style);
        self
    }

    /// Use a centered, content-sized glass bar with an inset selection.
    /// Regular widths place it above content; compact widths use the bottom.
    /// A later `style` call can customize colors or opt into an indicator.
    /// Content layout and selection behavior are unchanged.
    pub fn material(mut self, material: style::GlassMaterial) -> Self {
        // An own label or indicator color stays, as it always did.
        if let Some(own) = self.style.take() {
            self.material = Some(material.into());
            self.style = Some(TabStyle {
                text_color: own.text_color,
                selected_text_color: own.selected_text_color,
                indicator_color: own.indicator_color,
                ..self.current_style()
            });
        }
        self.material = Some(material.into());
        self
    }

    /// Set tab bar height.
    ///
    /// # Arguments
    ///
    /// * `height` - Tab bar height in logical pixels.
    ///
    /// # Returns
    ///
    /// Updated tab view.
    pub fn tab_bar_height(mut self, height: f32) -> Self {
        self.tab_bar_height = height.max(1.0);
        self
    }

    /// Set the policy used to place the tab bar.
    ///
    /// The default [`TabBarPlacement::Automatic`] keeps the bar at the top in
    /// regular-width windows and moves it to the bottom in compact windows.
    /// Use an explicit placement when the layout requires a fixed edge.
    ///
    /// # Arguments
    ///
    /// * `placement` - Automatic or explicitly fixed tab-bar placement.
    ///
    /// # Returns
    ///
    /// Updated tab view.
    pub fn tab_bar_placement(mut self, placement: TabBarPlacement) -> Self {
        self.tab_bar_placement = placement;
        self
    }

    /// Set horizontal tab label padding.
    ///
    /// # Arguments
    ///
    /// * `padding` - Horizontal padding in logical pixels.
    ///
    /// # Returns
    ///
    /// Updated tab view.
    pub fn tab_padding(mut self, padding: f32) -> Self {
        self.tab_padding = padding.max(0.0);
        self
    }

    /// Set tab label font size.
    ///
    /// # Arguments
    ///
    /// * `font_size` - Font size in logical pixels.
    ///
    /// # Returns
    ///
    /// Updated tab view.
    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size.max(1.0);
        self
    }

    /// Return the selected-index state.
    ///
    /// # Returns
    ///
    /// State storing selected tab index.
    pub fn selected_index_state(&self) -> &State<usize> {
        &self.selected_index
    }

    /// Return the number of tabs.
    ///
    /// # Returns
    ///
    /// Tab count.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Return the configured tab-bar placement policy.
    ///
    /// # Returns
    ///
    /// The automatic or explicit placement policy.
    pub fn configured_tab_bar_placement(&self) -> TabBarPlacement {
        self.tab_bar_placement
    }

    fn selected_tab_index(&self) -> usize {
        if self.tabs.is_empty() {
            0
        } else {
            self.selected_index.get().min(self.tabs.len() - 1)
        }
    }

    fn labels(&self) -> Vec<String> {
        self.tabs
            .iter()
            .map(|tab| tab.label().to_string())
            .collect()
    }

    fn badges(&self) -> Vec<Option<Badge>> {
        // Without any, there is nothing to keep.
        if self.tabs.iter().all(|tab| tab.badge.is_none()) {
            return Vec::new();
        }
        self.tabs.iter().map(|tab| tab.badge.clone()).collect()
    }

    fn active_content(&self) -> Box<dyn View> {
        if self.tabs.is_empty() {
            Box::new(crate::views::Spacer::new())
        } else {
            let index = self.selected_tab_index();
            super::keyed::page(index, self.tabs[index].build_content())
        }
    }
}

impl View for TabView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            build_tab_view_content,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![self.selected_index_state() as &dyn Listenable]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn build_tab_view_content(view: &TabView) -> Box<dyn View> {
    Box::new(TabViewContent { tabs: view.clone() })
}

#[derive(Clone)]
struct TabViewContent {
    tabs: TabView,
}

impl View for TabViewContent {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children(
            self.clone(),
            tab_render_object,
            |view| vec![view.tabs.active_content()],
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![self.tabs.selected_index_state() as &dyn Listenable]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn tab_render_object(view: &TabViewContent) -> TabViewRenderObject {
    let style = view.tabs.current_style();
    let mut render_object = TabViewRenderObject::with_placement(
        view.tabs.labels(),
        view.tabs.selected_index_state().clone(),
        view.tabs.tab_bar_height,
        view.tabs.tab_bar_placement,
        view.tabs.tab_padding,
        view.tabs.font_size,
        style.background_color,
        style.selected_color,
        style.hover_color,
        style.border_color,
        style.text_color,
        style.selected_text_color,
    );
    render_object.badges = view.tabs.badges();
    render_object.material = view.tabs.material.map(Glass::current);
    render_object.indicator_color = style.indicator_color;
    render_object.indicator_height = style.indicator_height;
    render_object
}

/// Render object for [`TabView`].
pub struct TabViewRenderObject {
    labels: Vec<String>,
    /// Empty, or one for each label.
    badges: Vec<Option<Badge>>,
    selected_index: State<usize>,
    hovered_index: Option<usize>,
    pressed_index: Option<usize>,
    /// The button went down on a tab, wherever the pointer is now.
    mouse_down: bool,
    /// The finger that moves the selection along the bar.
    dragged_by: Option<u64>,
    touch_pressed: Option<(u64, usize)>,
    tab_bar_height: f32,
    tab_bar_placement: TabBarPlacement,
    tab_bar_position: TabBarPosition,
    tab_padding: f32,
    font_size: f32,
    background_color: Color,
    selected_color: Color,
    hover_color: Color,
    border_color: Color,
    text_color: Color,
    selected_text_color: Color,
    indicator_color: Color,
    indicator_height: f32,
    material: Option<style::GlassMaterial>,
    size: Size,
    /// The tab that was marked as selected last.
    shown_index: usize,
    slide: Slide,
    /// What the lens covered beyond the bar when it was painted last, from the
    /// origin of the view. The next paint has to clean that up.
    painted_lens: Cell<Option<Rect>>,
    /// The last update can have changed the layout, unlike a frame of motion.
    was_updated: bool,
}

impl TabViewRenderObject {
    /// Create a tab view render object with fixed top placement.
    ///
    /// This compatibility constructor preserves the legacy top-tab behavior.
    /// Use [`TabViewRenderObject::with_placement`] to select an automatic or
    /// explicitly fixed policy.
    ///
    /// # Arguments
    ///
    /// * `labels` - Labels displayed in the tab bar.
    /// * `selected_index` - State storing the selected tab index.
    /// * `tab_bar_height` - Height of the tab bar in logical pixels.
    /// * `tab_padding` - Horizontal padding around each label.
    /// * `font_size` - Label font size in logical pixels.
    /// * `background_color` - Tab-bar background color.
    /// * `selected_color` - Selected-tab background color.
    /// * `hover_color` - Hovered or pressed-tab background color.
    /// * `border_color` - Divider color between content and the tab bar.
    /// * `text_color` - Text color for unselected tabs.
    /// * `selected_text_color` - Text color for the selected tab.
    ///
    /// # Returns
    ///
    /// A render object ready for layout.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        labels: Vec<String>,
        selected_index: State<usize>,
        tab_bar_height: f32,
        tab_padding: f32,
        font_size: f32,
        background_color: Color,
        selected_color: Color,
        hover_color: Color,
        border_color: Color,
        text_color: Color,
        selected_text_color: Color,
    ) -> Self {
        Self::with_placement(
            labels,
            selected_index,
            tab_bar_height,
            TabBarPlacement::Top,
            tab_padding,
            font_size,
            background_color,
            selected_color,
            hover_color,
            border_color,
            text_color,
            selected_text_color,
        )
    }

    /// Create a tab view render object with a placement policy.
    ///
    /// # Arguments
    ///
    /// * `labels` - Labels displayed in the tab bar.
    /// * `selected_index` - State storing the selected tab index.
    /// * `tab_bar_height` - Height of the tab bar in logical pixels.
    /// * `tab_bar_placement` - Policy that selects the tab-bar edge.
    /// * `tab_padding` - Horizontal padding around each label.
    /// * `font_size` - Label font size in logical pixels.
    /// * `background_color` - Tab-bar background color.
    /// * `selected_color` - Selected-tab background color.
    /// * `hover_color` - Hovered or pressed-tab background color.
    /// * `border_color` - Divider color between content and the tab bar.
    /// * `text_color` - Text color for unselected tabs.
    /// * `selected_text_color` - Text color for the selected tab.
    ///
    /// # Returns
    ///
    /// A render object ready for layout.
    #[allow(clippy::too_many_arguments)]
    pub fn with_placement(
        labels: Vec<String>,
        selected_index: State<usize>,
        tab_bar_height: f32,
        tab_bar_placement: TabBarPlacement,
        tab_padding: f32,
        font_size: f32,
        background_color: Color,
        selected_color: Color,
        hover_color: Color,
        border_color: Color,
        text_color: Color,
        selected_text_color: Color,
    ) -> Self {
        Self {
            shown_index: selected_index.get(),
            slide: Slide::default(),
            painted_lens: Cell::new(None),
            was_updated: true,
            labels,
            badges: Vec::new(),
            selected_index,
            hovered_index: None,
            pressed_index: None,
            mouse_down: false,
            dragged_by: None,
            touch_pressed: None,
            tab_bar_height,
            tab_bar_placement,
            tab_bar_position: tab_bar_placement.resolve(InteractionMode::Pointer),
            tab_padding,
            font_size,
            background_color,
            selected_color,
            hover_color,
            border_color,
            text_color,
            selected_text_color,
            indicator_color: ColorPalette::current().primary(),
            indicator_height: style::metrics().tab_indicator_height,
            material: None,
            size: Size::ZERO,
        }
    }

    /// Return the hovered tab index.
    ///
    /// # Returns
    ///
    /// Hovered index if the pointer is over a tab.
    pub fn hovered_index(&self) -> Option<usize> {
        self.hovered_index
    }

    /// Return the pressed tab index.
    ///
    /// # Returns
    ///
    /// Pressed index if a tab is currently held down.
    pub fn pressed_index(&self) -> Option<usize> {
        self.touch_pressed
            .map(|(_, index)| index)
            .or(self.pressed_index)
    }

    /// Return the concrete tab-bar position from the latest layout.
    ///
    /// # Returns
    ///
    /// The top or bottom edge currently occupied by the tab bar.
    pub fn tab_bar_position(&self) -> TabBarPosition {
        self.tab_bar_position
    }

    fn resolve_tab_bar_position(&mut self) {
        self.tab_bar_position = self.tab_bar_placement.resolve_for_size(self.size);
    }

    fn tab_bar_origin_y(&self) -> f32 {
        match self.tab_bar_position {
            TabBarPosition::Top => 0.0,
            TabBarPosition::Bottom => (self.size.height - self.tab_bar_height).max(0.0),
        }
    }

    fn tab_width(&self, index: usize) -> f32 {
        let (text_width, _) = graphics::measure_text_sized(&self.labels[index], self.font_size);
        let badge = (self.badge(index)).map_or(0.0, |badge| badge::GAP + badge.size().width);
        text_width as f32 + badge + self.tab_padding * 2.0
    }

    fn badge(&self, index: usize) -> Option<&Badge> {
        self.badges.get(index).and_then(Option::as_ref)
    }

    /// Paint the badge of a tab, which ends where the padding begins.
    fn paint_badge(&self, ctx: &mut PaintContext, index: usize, tab: Rect) {
        if let Some(badge) = self.badge(index) {
            let left = tab.right() - self.tab_padding - badge.size().width;
            badge.paint(ctx, left, tab.top() + self.tab_bar_height / 2.0);
        }
    }

    fn bar_rect(&self) -> Rect {
        let width = if self.material.is_some() {
            (0..self.labels.len())
                .map(|index| self.tab_width(index))
                .sum::<f32>()
                .min(self.size.width)
        } else {
            self.size.width
        };
        Rect::from_xywh(
            (self.size.width - width) * 0.5,
            self.tab_bar_origin_y(),
            width,
            self.tab_bar_height,
        )
    }

    fn tab_rect(&self, index: usize) -> Rect {
        let count = self.labels.len();
        let x: f32 = (0..index.min(count)).map(|tab| self.tab_width(tab)).sum();
        let width = if index < count {
            self.tab_width(index)
        } else {
            0.0
        };
        Rect::from_xywh(
            self.bar_rect().origin.x + x,
            self.tab_bar_origin_y(),
            width,
            self.tab_bar_height,
        )
    }

    fn selected(&self) -> usize {
        self.selected_index
            .get()
            .min(self.labels.len().saturating_sub(1))
    }

    fn tab_span(&self, index: usize) -> Span {
        Span::across(self.tab_rect(index))
    }

    /// Pick up the mark of the selection.
    fn grab(&mut self, at: Point) {
        if let Some(index) = self.tab_index_at(at) {
            self.hold(index, at);
        }
    }

    fn hold(&mut self, index: usize, at: Point) {
        let home = self.tab_span(self.selected());
        self.slide.press(home, self.tab_span(index), at.x);
    }

    /// The tab for what holds the mark. Like with a slider, only the place
    /// along the bar counts, so that it can go on beside it.
    fn held_tab_at(&self, at: Point) -> Option<usize> {
        let last = self.labels.len().checked_sub(1)?;
        let is_past = |index: &usize| at.x >= self.tab_rect(*index).right();
        Some((0..last).take_while(is_past).count())
    }

    /// Let the mark follow the pointer or finger that holds it.
    fn drag(&mut self, at: Point) {
        let Some(index) = self.held_tab_at(at) else {
            return;
        };
        // A drag begins with the end of the press.
        if !self.slide.is_held() {
            self.hold(index, at);
        }
        let first = self.tab_span(0).center;
        let last = self.tab_span(self.labels.len() - 1).center;
        let target = Span {
            center: at.x.clamp(first, last.max(first)),
            length: self.tab_span(index).length,
        };
        self.slide.drag(target, at.x);
    }

    fn select_at(&mut self, at: Point) -> bool {
        self.tab_index_at(at)
            .is_some_and(|index| self.select_index(index))
    }

    fn select_index(&mut self, index: usize) -> bool {
        if self.selected_index.get() != index {
            self.selected_index.set(index);
        }
        true
    }

    /// The face of the selected tab on its way. On glass it becomes a lens that
    /// is higher than the bar when it is held. A plain one fills the bar.
    fn mark_rect(&self, bar: Rect, mark: Mark) -> Rect {
        let rise = if self.material.is_some() {
            LENS_RISE * mark.lift.max(0.0)
        } else {
            0.0
        };
        let grown = rise - FACE_INSET * (1.0 - mark.lift);
        let size = mark.stretched(
            mark.span.length + 2.0 * grown,
            self.tab_bar_height + 2.0 * grown,
        );
        // A lens needs some more room to wobble.
        let height = size.height.min(self.tab_bar_height + 4.0 * rise);
        let width = size.width.min(bar.size.width + 2.0 * rise);
        // Local positions start at the view, and the bar can be further in.
        let local = mark.span.center - self.bar_rect().origin.x;
        // Rounding must not turn the two ends around when it fills the bar.
        let last = (bar.size.width + rise - width).max(-rise);
        let left = (local - width * 0.5).clamp(-rise, last);
        Rect::from_xywh(
            bar.origin.x + left,
            bar.origin.y + (self.tab_bar_height - height) * 0.5,
            width,
            height,
        )
    }

    /// The mark while it is on glass and not at rest, which is painted above
    /// the content.
    fn lens(&self) -> Option<(style::GlassMaterial, Mark)> {
        self.material.zip(self.slide.mark())
    }

    /// All that the lens covers with its shadow, from the origin of the view.
    fn lens_bounds(&self) -> Option<Rect> {
        let (_, mark) = self.lens()?;
        let lens = self.mark_rect(self.bar_rect(), mark);
        let shadow = reaction::LENS_SHADOW;
        // And a pixel for soft edges.
        Some(Rect::from_xywh(
            lens.left() - shadow.left - 1.0,
            lens.top() - shadow.top - 1.0,
            lens.size.width + shadow.left + shadow.right + 2.0,
            lens.size.height + shadow.top + shadow.bottom + 2.0,
        ))
    }

    fn paint_labels(
        &self,
        ctx: &mut PaintContext,
        origin: Point,
        color: Color,
        is_shown: impl Fn(Rect) -> bool,
    ) {
        for (index, label) in self.labels.iter().enumerate() {
            let rect = self.tab_rect(index);
            let left = origin.x + rect.origin.x;
            if !is_shown(Rect::from_xywh(left, origin.y, rect.size.width, 0.0)) {
                continue;
            }
            let text_y = rect.origin.y + style::control_text_y(self.tab_bar_height, self.font_size);
            ctx.draw_text(
                Point::new(
                    origin.x + rect.origin.x + self.tab_padding,
                    origin.y + text_y,
                ),
                label.clone(),
                color,
                self.font_size,
            );
            let tab = Rect::from_xywh(left, origin.y + rect.top(), rect.size.width, 0.0);
            self.paint_badge(ctx, index, tab);
        }
    }

    /// The mark on glass. It is denser below a pointer, but not while it is a
    /// lens.
    fn selected_material_color(&self, tone: f32) -> Color {
        let is_hovered = self.hovered_index == Some(self.selected());
        let density = if is_hovered { 1.2 - 0.2 * tone } else { 1.0 };
        self.selected_color
            .with_opacity((self.selected_color.a * density).min(1.0))
    }

    /// The labels below the selection while that is held or on its way.
    fn paint_labels_below(&self, ctx: &mut PaintContext, origin: Point, face: Rect) {
        self.paint_labels(ctx, origin, self.text_color, |tab| {
            !reaction::covers(Span::across(face), Span::across(tab))
        });
    }

    /// The labels in the selection while that is held or on its way.
    fn paint_labels_in(
        &self,
        ctx: &mut PaintContext,
        origin: Point,
        (face, radius): (Rect, f32),
        color: Color,
        scale: f32,
    ) {
        let mut labels = PaintContext::new();
        self.paint_labels(&mut labels, origin, color, |tab| {
            tab.left() < face.right() && tab.right() > face.left()
        });
        ctx.push_rounded_clip(face, radius);
        ctx.draw_transformed(
            Affine::scale_rotate(scale, scale, 0.0, face.center()),
            labels.into_display_list(),
        );
        ctx.pop_clip();
    }

    fn bar_at(&self, origin: Point) -> Rect {
        let bar = self.bar_rect();
        Rect::new(
            Point::new(origin.x + bar.origin.x, origin.y + bar.origin.y),
            bar.size,
        )
    }

    fn push_bar_clip(&self, ctx: &mut PaintContext, bar: Rect) {
        let height = self.tab_bar_height.min(self.size.height);
        let clip = Rect::new(bar.origin, Size::new(bar.size.width, height));
        if self.material.is_some() {
            ctx.push_rounded_clip(clip, style::radius_for(clip, self.tab_bar_height * 0.5));
        } else {
            ctx.push_clip(clip);
        }
    }

    /// The selection indicator, which meets the content edge.
    fn paint_indicator(&self, ctx: &mut PaintContext, origin: Point, mark: Option<Mark>) {
        let height = if self.indicator_height.is_finite() {
            self.indicator_height.max(0.0).min(self.tab_bar_height)
        } else {
            0.0
        };
        let selected = self.selected();
        if selected >= self.labels.len() || height <= 0.0 || self.indicator_color.a <= 0.0 {
            return;
        }
        let (left, length) = mark.map_or_else(
            || {
                let tab = self.tab_rect(selected);
                (tab.origin.x, tab.size.width)
            },
            |mark| {
                let left = mark.span.center - mark.span.length * 0.5;
                (left, mark.span.length)
            },
        );
        let top = origin.y + self.tab_bar_origin_y();
        ctx.fill_rect(
            Rect::from_xywh(
                origin.x + left,
                match self.tab_bar_position {
                    TabBarPosition::Top => top + self.tab_bar_height - height,
                    TabBarPosition::Bottom => top,
                },
                length,
                height,
            ),
            self.indicator_color,
        );
    }

    fn tab_index_at(&self, point: Point) -> Option<usize> {
        if !Rect::new(Point::ZERO, self.size).contains(point) {
            return None;
        }
        for index in 0..self.labels.len() {
            if self.tab_rect(index).contains(point) {
                return Some(index);
            }
        }
        None
    }
}

impl TabViewRenderObject {
    /// A finger that began on the tabs moves along them.
    fn handle_drag(&mut self, id: u64, phase: GesturePhase, at: Point) -> bool {
        if phase == GesturePhase::Started
            && self.dragged_by.is_none()
            && self.tab_index_at(at).is_some()
        {
            self.dragged_by = Some(id);
        }
        if self.dragged_by != Some(id) {
            return false;
        }
        match phase {
            GesturePhase::Started | GesturePhase::Moved => {
                self.drag(at);
                self.touch_pressed = self.held_tab_at(at).map(|index| (id, index));
            }
            GesturePhase::Ended | GesturePhase::Cancelled => {
                self.dragged_by = None;
                self.touch_pressed = None;
                self.slide.release();
                if phase == GesturePhase::Ended
                    && let Some(index) = self.held_tab_at(at)
                {
                    self.select_index(index);
                }
            }
        }
        true
    }
}

impl RenderObject for TabViewRenderObject {
    fn takes_layout_values(&self) -> bool {
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let selected = self.selected();
        let mut bar = AccessibilityPart::new(
            1,
            self.bar_rect(),
            AccessibilityProperties::new(AccessibilityRole::TabList),
        );
        bar.children = self
            .labels
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let badge = self.badge(index).map(Badge::spoken).unwrap_or_default();
                AccessibilityPart::new(
                    index as u32 + 2,
                    self.tab_rect(index),
                    AccessibilityProperties::new(AccessibilityRole::Tab)
                        .label(label.as_str())
                        .value(badge)
                        .selected(index == selected)
                        .actions(AccessibilityActions::ACTIVATE),
                )
            })
            .collect();
        Some(AccessibilityInfo::default().parts(vec![bar]))
    }

    fn perform_accessibility_action(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let Some(index) = (part as usize).checked_sub(2) else {
            return false;
        };
        if *action != AccessibilityAction::Activate || index >= self.labels.len() {
            return false;
        }
        if self.selected_index.get() != index {
            self.selected_index.set(index);
        }
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(
            finite_tab_axis(constraints.min_width, constraints.max_width),
            finite_tab_axis(constraints.min_height, constraints.max_height),
        );
        self.resolve_tab_bar_position();
        self.was_updated = false;
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.layout(constraints);
        let content_height = (self.size.height - self.tab_bar_height).max(0.0);
        if let Some(child) = children.first_mut() {
            child.layout(LayoutConstraints::tight(self.size.width, content_height));
            let content_y = match self.tab_bar_position {
                TabBarPosition::Top => self.tab_bar_height,
                TabBarPosition::Bottom => 0.0,
            };
            child.set_position(Point::new(0.0, content_y));
        }
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        self.tab_index_at(point).is_some()
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }

        match event {
            Event::Touch(change) if phase == Phase::Target => {
                return match change.phase {
                    TouchPhase::Down => {
                        let pressed = self.tab_index_at(Point::new(change.x, change.y));
                        let next = pressed.map(|index| (change.id, index));
                        if self.touch_pressed.is_none() {
                            self.touch_pressed = next;
                            self.grab(Point::new(change.x, change.y));
                            next.is_some()
                        } else {
                            false
                        }
                    }
                    TouchPhase::Up | TouchPhase::Cancel => {
                        if self.touch_pressed.is_some_and(|(id, _)| id == change.id) {
                            self.touch_pressed = None;
                            self.slide.release();
                            true
                        } else {
                            false
                        }
                    }
                    TouchPhase::Move => false,
                };
            }
            Event::TouchGesture(TouchGesture::CancelPress { id }) => {
                if self
                    .touch_pressed
                    .is_some_and(|(pressed_id, _)| pressed_id == *id)
                {
                    self.touch_pressed = None;
                    self.slide.release();
                    return true;
                }
                return false;
            }
            Event::TouchGesture(TouchGesture::Drag {
                id,
                phase: drag,
                x,
                y,
                ..
            }) => {
                return self.handle_drag(*id, *drag, Point::new(*x, *y));
            }
            // Whoever watches the lens for a while chooses as well.
            Event::TouchGesture(
                TouchGesture::Tap { x, y, .. } | TouchGesture::LongPress { x, y, .. },
            ) => {
                return self.select_at(Point::new(*x, *y));
            }
            _ => {}
        }

        let Event::Mouse(mouse_event) = event else {
            return false;
        };

        match *mouse_event {
            MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y } => {
                if self.mouse_down {
                    self.drag(Point::new(x, y));
                }
                let hovered = self.tab_index_at(Point::new(x, y));
                let mut changed = hovered != self.hovered_index;
                self.hovered_index = hovered;
                if self.mouse_down {
                    let held = self.held_tab_at(Point::new(x, y));
                    changed |= self.pressed_index != held;
                    self.pressed_index = held;
                }
                changed
            }
            MouseEvent::Exited { .. } => {
                // A mark that is held stays so.
                self.hovered_index.take().is_some()
            }
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let pressed = self.tab_index_at(Point::new(x, y));
                let changed = pressed != self.pressed_index;
                self.pressed_index = pressed;
                self.mouse_down = pressed.is_some();
                self.grab(Point::new(x, y));
                changed
            }
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => {
                self.mouse_down = false;
                self.slide.release();
                self.pressed_index.take().is_some()
            }
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let at = Point::new(x, y);
                let was_pressed = self.pressed_index.take().is_some();
                self.slide.release();
                if core::mem::take(&mut self.mouse_down)
                    && let Some(index) = self.held_tab_at(at)
                {
                    return self.select_index(index);
                }
                self.select_at(at) || was_pressed
            }
            _ => false,
        }
    }

    fn reads_backdrop(&self) -> bool {
        self.material.is_some() && !self.labels.is_empty()
    }

    fn paint_outsets(&self) -> EdgeInsets {
        let Some(lens) = self.lens_bounds() else {
            return EdgeInsets::ZERO;
        };
        EdgeInsets::new(
            (-lens.left()).max(0.0),
            (-lens.top()).max(0.0),
            (lens.right() - self.size.width).max(0.0),
            (lens.bottom() - self.size.height).max(0.0),
        )
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let tab_bar_y = origin.y + self.tab_bar_origin_y();
        let bar = self.bar_at(origin);
        self.painted_lens.set(self.lens_bounds());
        self.push_bar_clip(ctx, bar);
        if let Some(mut material) = self.material {
            // A restrained structural tint keeps the strip legible even on a
            // white canvas. It is a uniform material tint, not a bevel.
            material.tint = ColorPalette::current()
                .text()
                .with_opacity(0.018)
                .blend_over(material.tint);
            material.tint = self.background_color.blend_over(material.tint);
            style::paint_glass_material(
                ctx,
                bar,
                style::radius_for(bar, self.tab_bar_height * 0.5),
                material,
            );
        } else if self.background_color.a > 0.0 {
            ctx.fill_rect(bar, self.background_color);
        }

        // Keep visual selection aligned with active_content when external state
        // briefly points beyond a shortened tab collection.
        let selected = self.selected();
        let mark = self.slide.mark();
        if let Some(mark) = mark {
            let face = self.mark_rect(bar, mark);
            self.paint_labels_below(ctx, origin, face);
            // On glass the rest of it comes above the content.
            if self.material.is_none() {
                let radius = style::radius_for(face, 12.0);
                ctx.fill_rounded_rect(face, radius, self.selected_color);
                self.paint_labels_in(ctx, origin, (face, radius), self.selected_text_color, 1.0);
            }
        }
        let resting = if mark.is_none() {
            &self.labels[..]
        } else {
            &[]
        };
        for (index, label) in resting.iter().enumerate() {
            let local_rect = self.tab_rect(index);
            let rect = Rect::from_xywh(
                origin.x + local_rect.origin.x,
                origin.y + local_rect.origin.y,
                local_rect.size.width,
                local_rect.size.height,
            );
            let inset = FACE_INSET;
            let inset_x = inset.min(rect.size.width * 0.5);
            let inset_y = inset.min(rect.size.height * 0.5);
            let face = Rect::from_xywh(
                rect.origin.x + inset_x,
                rect.origin.y + inset_y,
                (rect.size.width - inset_x * 2.0).max(0.0),
                (rect.size.height - inset_y * 2.0).max(0.0),
            );
            // Keep the inset face concentric with the outer glass capsule.
            let radius = style::radius_for(
                face,
                if self.material.is_some() {
                    (self.tab_bar_height * 0.5 - inset).max(0.0)
                } else {
                    12.0
                },
            );
            let pressed = self.pressed_index() == Some(index);
            if index == selected {
                let fill = if self.material.is_some() && pressed {
                    self.selected_color
                        .with_opacity((self.selected_color.a * 1.6).min(1.0))
                } else if self.material.is_some() {
                    self.selected_material_color(0.0)
                } else if pressed {
                    self.selected_color.darken(0.04)
                } else {
                    self.selected_color
                };
                ctx.fill_rounded_rect(face, radius, fill);
            } else if pressed || self.hovered_index == Some(index) {
                let fill = if pressed {
                    self.hover_color
                        .darken(0.05)
                        .with_opacity((self.hover_color.a * 1.5).min(1.0))
                } else {
                    self.hover_color
                };
                ctx.push_clip(face);
                ctx.fill_rounded_rect(face, radius, fill);
                ctx.pop_clip();
            }
            let text_color = if index == selected {
                self.selected_text_color
            } else {
                self.text_color
            };
            let text_y = rect.origin.y + style::control_text_y(self.tab_bar_height, self.font_size);
            ctx.draw_text(
                Point::new(rect.origin.x + self.tab_padding, text_y),
                label.clone(),
                text_color,
                self.font_size,
            );
            self.paint_badge(ctx, index, rect);
        }

        // Explicit custom separators and indicators remain source-compatible.
        if self.border_color.a > 0.0 {
            ctx.fill_rect(
                Rect::from_xywh(
                    origin.x,
                    match self.tab_bar_position {
                        TabBarPosition::Top => tab_bar_y + self.tab_bar_height - 1.0,
                        TabBarPosition::Bottom => tab_bar_y,
                    },
                    self.size.width,
                    1.0,
                ),
                self.border_color,
            );
        }
        if self.lens().is_none() {
            self.paint_indicator(ctx, origin, mark);
        }
        ctx.pop_clip();
        true
    }

    /// The lens rises out of the bar, so that it has to be above the content.
    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let Some((material, mark)) = self.lens() else {
            return false;
        };
        let bar = self.bar_at(origin);
        let lens = self.mark_rect(bar, mark);
        let (opacity, tone) = (mark.opacity(), mark.tone);
        let glass = (
            bar,
            style::radius_for(bar, self.tab_bar_height * 0.5),
            self.background_color.blend_over(material.tint),
        );
        let color = self.selected_material_color(tone);
        let radius = style::radius_for(lens, lens.size.height * 0.5);
        reaction::paint_lens_body(ctx, (lens, radius), (opacity, tone, 1.0), color, glass);
        let color = reaction::lens_label(self.selected_text_color, tone);
        let scale = reaction::lens_scale(mark.lift);
        self.paint_labels_in(ctx, origin, (lens, radius), color, scale);
        reaction::paint_lens(ctx, (lens, radius), opacity);
        self.push_bar_clip(ctx, bar);
        self.paint_indicator(ctx, origin, Some(mark));
        ctx.pop_clip();
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(content) = new_view.as_any().downcast_ref::<TabViewContent>() else {
            return crate::element::UpdateResult::Replaced;
        };

        let labels = content.tabs.labels();
        let from = self.tab_span(self.shown_index);
        let badges = content.tabs.badges();
        let same_tabs = self.labels == labels
            && self.badges == badges
            && self.tab_bar_height == content.tabs.tab_bar_height;
        self.labels = labels;
        self.badges = badges;
        self.selected_index = content.tabs.selected_index_state().clone();
        let selected = self.selected();
        if !same_tabs {
            self.slide.finish();
        } else if self.shown_index != selected && self.size.width > 0.0 {
            self.slide.start(from, self.tab_span(selected));
        }
        self.shown_index = selected;
        self.was_updated = true;
        self.tab_bar_height = content.tabs.tab_bar_height;
        self.tab_bar_placement = content.tabs.tab_bar_placement;
        self.tab_padding = content.tabs.tab_padding;
        self.font_size = content.tabs.font_size;
        let style = content.tabs.current_style();
        self.background_color = style.background_color;
        self.selected_color = style.selected_color;
        self.hover_color = style.hover_color;
        self.border_color = style.border_color;
        self.text_color = style.text_color;
        self.selected_text_color = style.selected_text_color;
        self.indicator_color = style.indicator_color;
        self.indicator_height = style.indicator_height;
        self.material = content.tabs.material.map(Glass::current);
        self.hovered_index = self
            .hovered_index
            .filter(|index| *index < self.labels.len());
        self.pressed_index = self
            .pressed_index
            .filter(|index| *index < self.labels.len());
        self.touch_pressed = self
            .touch_pressed
            .filter(|(_, index)| *index < self.labels.len());
        crate::element::UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        self.was_updated
    }

    // The content next to the bar stays as it is while the selection moves.
    fn update_needs_subtree_paint(&self) -> bool {
        self.was_updated
    }

    fn self_paint_bounds(&self, origin: Point) -> Option<Rect> {
        let bar = Rect::from_xywh(
            0.0,
            self.tab_bar_origin_y(),
            self.size.width,
            self.tab_bar_height,
        );
        // The lens as it is, and as it is still on the screen.
        let covered = [self.lens_bounds(), self.painted_lens.get()];
        let all = covered.into_iter().flatten().fold(bar, |all, lens| {
            let (left, top) = (all.left().min(lens.left()), all.top().min(lens.top()));
            let right = all.right().max(lens.right());
            let bottom = all.bottom().max(lens.bottom());
            Rect::from_xywh(left, top, right - left, bottom - top)
        });
        Some(Rect::new(
            Point::new(origin.x + all.origin.x, origin.y + all.origin.y),
            all.size,
        ))
    }

    fn has_visual_animation(&self) -> bool {
        self.slide.is_moving()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        self.was_updated = false;
        let home = self.tab_span(self.selected());
        self.slide.advance(elapsed, home)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.slide.finish()
    }

    fn touch_drag_axis(&self, at: Point) -> Option<TouchDragAxis> {
        self.tab_index_at(at).map(|_| TouchDragAxis::Horizontal)
    }

    fn render(&mut self) {
        // PaintCommand path handles tab strip drawing.
    }
}

fn finite_tab_axis(min: f32, max: f32) -> f32 {
    if min.is_finite() && max.is_finite() && min == max {
        max.max(0.0)
    } else if max.is_finite() {
        max.max(min).max(0.0)
    } else if min.is_finite() {
        min.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::ComponentElement;
    use crate::pipeline::RenderingPipeline;
    use crate::renderer::PaintCommand;
    use crate::state::State;
    use crate::view::ViewExt;
    use crate::views::{Rectangle, Spacer};

    #[derive(Clone)]
    struct UpdatingTabHarness {
        sample: State<u32>,
        selected_tab: State<usize>,
    }

    fn build_updating_tab_harness(view: &UpdatingTabHarness) -> Box<dyn View> {
        let content_color = if view.sample.get() == 0 {
            Color::rgb(20, 80, 180)
        } else {
            Color::rgb(20, 180, 80)
        };
        let selected_tab = view.selected_tab.clone();
        Box::new(
            crate::vstack! {
                Rectangle::new()
                    .fill(Color::rgb(180, 40, 40))
                    .frame(f32::INFINITY, 100.0),
                Spacer::new().frame_height(14.0),
                TabView::with_selected_index(
                    vec![TabItem::new("Overview", move || {
                        Rectangle::new()
                            .fill(content_color)
                            .frame(f32::INFINITY, f32::INFINITY)
                    })],
                    selected_tab,
                )
                .tab_bar_height(38.0)
                .frame(f32::INFINITY, 450.0)
                .background(Color::rgb(245, 245, 248))
                .clip_radius(12.0),
            }
            .padding(18.0)
            .frame(780.0, 600.0)
            .background(Color::WHITE),
        )
    }

    impl View for UpdatingTabHarness {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(
                self.clone(),
                build_updating_tab_harness,
            ))
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.sample]
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn click_changes_selected_index() {
        let selected = State::initial(crate::state::generate_state_id());
        let mut render_object = TabViewRenderObject::new(
            vec![String::from("Mixer"), String::from("Editor")],
            selected.clone(),
            30.0,
            12.0,
            13.0,
            ColorPalette::default().background_secondary(),
            ColorPalette::default().surface(),
            ColorPalette::default().menu_hover(),
            ColorPalette::default().border(),
            ColorPalette::default().text_secondary(),
            ColorPalette::default().text(),
        );
        render_object.layout(LayoutConstraints::tight(300.0, 180.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 80.0,
                y: 12.0,
                click_count: 1,
            }),
            Phase::Target,
        ));
        assert_eq!(selected.get(), 1);
    }

    #[test]
    fn touch_tab_selection_commits_on_tap_and_cancels_pressed_feedback() {
        let selected = State::initial(crate::state::generate_state_id());
        let palette = ColorPalette::default();
        let mut tabs = TabViewRenderObject::new(
            vec![String::from("Mixer"), String::from("Editor")],
            selected.clone(),
            30.0,
            12.0,
            13.0,
            palette.background_secondary(),
            palette.surface(),
            palette.menu_hover(),
            palette.border(),
            palette.text_secondary(),
            palette.text(),
        );
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        let touch = |phase| {
            Event::Touch(crate::event::TouchChange {
                seat_id: 0,
                serial: 1,
                time_ns: 1,
                id: 1,
                phase,
                x: 80.0,
                y: 12.0,
                pressure: None,
                touch_major: None,
            })
        };
        tabs.handle_event(&touch(TouchPhase::Down), Phase::Target);
        assert_eq!(tabs.pressed_index(), Some(1));
        tabs.handle_event(
            &Event::TouchGesture(TouchGesture::CancelPress { id: 1 }),
            Phase::Target,
        );
        assert_eq!(tabs.pressed_index(), None);
        assert_eq!(selected.get(), 0);
        tabs.handle_event(&touch(TouchPhase::Down), Phase::Target);
        tabs.handle_event(&touch(TouchPhase::Up), Phase::Target);
        assert_eq!(selected.get(), 0);
        assert!(tabs.handle_event(
            &Event::TouchGesture(TouchGesture::Tap {
                id: 1,
                x: 80.0,
                y: 12.0,
            }),
            Phase::Target,
        ));
        assert_eq!(selected.get(), 1);
    }

    #[test]
    fn a_finger_that_rests_on_a_tab_selects_it_as_well() {
        let content = TabViewContent {
            tabs: TabView::new(vec![
                TabItem::new("Mixer", Spacer::new),
                TabItem::new("Editor", Spacer::new),
            ]),
        };
        let mut tabs = tab_render_object(&content);
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        let at = tabs.tab_rect(1).center();
        let (x, y) = (at.x, at.y);
        let gesture = TouchGesture::LongPress { id: 1, x, y };
        assert!(tabs.handle_event(&Event::TouchGesture(gesture), Phase::Target));
        assert_eq!(tabs.selected(), 1);
    }

    #[test]
    fn automatic_placement_resolves_from_window_width() {
        assert_eq!(
            TabBarPlacement::Automatic.resolve(InteractionMode::Pointer),
            TabBarPosition::Top
        );
        assert_eq!(
            TabBarPlacement::Automatic.resolve(InteractionMode::Touch),
            TabBarPosition::Top
        );
        assert_eq!(
            TabBarPlacement::Automatic.resolve_for_size(Size::new(390.0, 844.0)),
            TabBarPosition::Bottom
        );
        assert_eq!(
            TabBarPlacement::Automatic.resolve_for_size(Size::new(768.0, 540.0)),
            TabBarPosition::Top
        );
        assert_eq!(
            TabBarPlacement::Top.resolve(InteractionMode::Touch),
            TabBarPosition::Top
        );
    }

    #[test]
    fn legacy_render_constructor_keeps_tabs_at_the_top_in_touch_environment() {
        let _environment = crate::input_environment::install_test_input_environment(
            crate::InputEnvironment::new(1, Some(true), None, true, false, false, false),
        );
        let selected = State::initial(crate::state::generate_state_id());
        let mut render_object = TabViewRenderObject::new(
            vec![String::from("Mixer")],
            selected,
            30.0,
            12.0,
            13.0,
            ColorPalette::default().background_secondary(),
            ColorPalette::default().surface(),
            ColorPalette::default().menu_hover(),
            ColorPalette::default().border(),
            ColorPalette::default().text_secondary(),
            ColorPalette::default().text(),
        );

        render_object.layout(LayoutConstraints::tight(300.0, 180.0));

        assert_eq!(render_object.tab_bar_position(), TabBarPosition::Top);
        assert_eq!(render_object.tab_rect(0).origin.y, 0.0);
    }

    #[test]
    fn compact_window_places_automatic_tabs_at_the_bottom_for_layout_and_hits() {
        let selected = State::initial(crate::state::generate_state_id());
        let mut render_object = TabViewRenderObject::with_placement(
            vec![String::from("Mixer"), String::from("Editor")],
            selected.clone(),
            30.0,
            TabBarPlacement::Automatic,
            12.0,
            13.0,
            ColorPalette::default().background_secondary(),
            ColorPalette::default().surface(),
            ColorPalette::default().menu_hover(),
            ColorPalette::default().border(),
            ColorPalette::default().text_secondary(),
            ColorPalette::default().text(),
        );
        let mut children = vec![Spacer::new().create_element()];
        render_object.layout_with_children(LayoutConstraints::tight(300.0, 180.0), &mut children);

        assert_eq!(render_object.tab_bar_position(), TabBarPosition::Bottom);
        assert_eq!(render_object.tab_rect(0).origin.y, 150.0);
        assert_eq!(children[0].position(), Point::ZERO);
        assert!(render_object.hit_test(Point::new(80.0, 162.0)));
        assert!(!render_object.hit_test(Point::new(80.0, 12.0)));
        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 80.0,
                y: 162.0,
                click_count: 1,
            }),
            Phase::Target,
        ));
        assert_eq!(selected.get(), 1);
    }

    #[test]
    fn pressing_selected_first_tab_sets_pressed_index() {
        let selected = State::initial(crate::state::generate_state_id());
        let mut render_object = TabViewRenderObject::new(
            vec![String::from("Mixer"), String::from("Editor")],
            selected.clone(),
            30.0,
            12.0,
            13.0,
            ColorPalette::default().background_secondary(),
            ColorPalette::default().surface(),
            ColorPalette::default().menu_hover(),
            ColorPalette::default().border(),
            ColorPalette::default().text_secondary(),
            ColorPalette::default().text(),
        );
        render_object.layout(LayoutConstraints::tight(300.0, 180.0));

        assert_eq!(selected.get(), 0);
        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 12.0,
                y: 12.0,
                click_count: 1,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.pressed_index(), Some(0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 12.0,
                y: 12.0,
                click_count: 1,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.pressed_index(), None);
        assert_eq!(selected.get(), 0);
    }

    #[test]
    fn cancelled_press_clears_tab_feedback_without_selecting() {
        let selected = State::initial(crate::state::generate_state_id());
        let mut render_object = TabViewRenderObject::new(
            vec![String::from("Mixer"), String::from("Editor")],
            selected.clone(),
            30.0,
            12.0,
            13.0,
            ColorPalette::default().background_secondary(),
            ColorPalette::default().surface(),
            ColorPalette::default().menu_hover(),
            ColorPalette::default().border(),
            ColorPalette::default().text_secondary(),
            ColorPalette::default().text(),
        );
        render_object.layout(LayoutConstraints::tight(300.0, 180.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 80.0,
                y: 12.0,
                click_count: 1,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.pressed_index(), Some(1));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 80.0,
                y: 12.0,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.pressed_index(), None);
        assert_eq!(selected.get(), 0);
    }

    fn custom_style() -> TabStyle {
        TabStyle {
            background_color: Color::rgb(10, 11, 12),
            selected_color: Color::rgb(20, 21, 22),
            hover_color: Color::rgb(30, 31, 32),
            border_color: Color::rgb(40, 41, 42),
            text_color: Color::rgb(50, 51, 52),
            selected_text_color: Color::rgb(60, 61, 62),
            indicator_color: Color::rgb(70, 71, 72),
            indicator_height: 3.0,
        }
    }

    #[test]
    fn buttons_and_tabs_share_a_label_independent_fractional_baseline() {
        use crate::views::Button;
        for font_size in [9.5, 13.0, 17.25] {
            for height in [28.0, 35.0, 40.0] {
                for label in [
                    "Kureha",
                    "Visible",
                    "Appearance",
                    "Acknowledgements",
                    "gyp",
                    "日本語",
                    "+",
                    "−",
                ] {
                    let mut button = Button::new(label)
                        .header_style()
                        .font_size(font_size)
                        .create_element();
                    button.layout(LayoutConstraints::tight(220.0, height));
                    let mut button_paint = PaintContext::new();
                    button
                        .render_object()
                        .unwrap()
                        .paint(&mut button_paint, Point::ZERO);
                    let content = TabViewContent {
                        tabs: TabView::new(vec![TabItem::new(label, Spacer::new)])
                            .font_size(font_size)
                            .tab_bar_height(height)
                            .tab_bar_placement(TabBarPlacement::Top),
                    };
                    let mut tabs = tab_render_object(&content);
                    tabs.layout(LayoutConstraints::tight(220.0, 160.0));
                    let mut tab_paint = PaintContext::new();
                    tabs.paint(&mut tab_paint, Point::ZERO);
                    let text_y = |paint: &PaintContext<'_>| {
                        paint
                            .commands()
                            .iter()
                            .find_map(|command| {
                                if let PaintCommand::DrawText { position, .. } = command {
                                    Some(position.y)
                                } else {
                                    None
                                }
                            })
                            .unwrap()
                    };
                    let metrics = graphics::font_metrics_sized(font_size);
                    let baseline = text_y(&button_paint) + metrics.ascent;
                    assert_eq!(text_y(&button_paint), text_y(&tab_paint), "{label}");
                    assert!(
                        ((baseline - metrics.ascent) - (height - baseline - metrics.descent)).abs()
                            < 0.0001,
                        "{label}: baseline={baseline}, metrics={metrics:?}"
                    );
                }
            }
        }
    }

    fn styled_tabs(style: TabStyle, placement: TabBarPlacement) -> TabViewContent {
        TabViewContent {
            tabs: TabView::new(vec![
                TabItem::new("Mixer", Spacer::new),
                TabItem::new("Editor", Spacer::new),
            ])
            .chrome_style(style::ChromeStyle::Simple)
            .tab_bar_height(30.0)
            .tab_bar_placement(placement)
            .style(style),
        }
    }

    fn glass_tabs(placement: TabBarPlacement) -> TabViewContent {
        TabViewContent {
            tabs: styled_tabs(TabStyle::default(), placement)
                .tabs
                .material(style::GlassMaterial::regular()),
        }
    }

    #[test]
    fn glass_tabs_use_one_material_and_flat_selection_at_both_edges() {
        for placement in [TabBarPlacement::Top, TabBarPlacement::Bottom] {
            let mut tabs = tab_render_object(&glass_tabs(placement));
            tabs.layout(LayoutConstraints::tight(300.0, 180.0));
            let mut ctx = PaintContext::new();
            tabs.paint(&mut ctx, Point::ZERO);
            assert_eq!(
                ctx.commands()
                    .iter()
                    .filter(|command| matches!(
                        command,
                        PaintCommand::BackdropFilterRoundedRect { .. }
                    ))
                    .count(),
                1
            );
            assert!(
                !ctx.commands().iter().any(|command| matches!(
                    command,
                    PaintCommand::DrawRoundedRectShadow { .. } | PaintCommand::FillPath { .. }
                )),
                "no contact shadow or selection rule"
            );
            assert_eq!(tabs.paint_outsets(), EdgeInsets::ZERO);
            let bar = tabs.bar_rect();
            assert!(bar.size.width < tabs.size.width);
            assert!((bar.origin.x * 2.0 + bar.size.width - tabs.size.width).abs() < 0.01);
            assert_eq!(
                tabs.tab_index_at(Point::new(1.0, bar.origin.y + 15.0)),
                None
            );
            assert_eq!(
                tabs.tab_index_at(Point::new(bar.origin.x + 15.0, bar.origin.y + 15.0)),
                Some(0)
            );
        }
    }

    #[test]
    fn glass_tab_faces_follow_the_outer_capsule_radius() {
        for placement in [TabBarPlacement::Top, TabBarPlacement::Bottom] {
            for height in [24.0, 30.0, 36.0, 40.0, 56.0] {
                for selected in 0..2 {
                    let mut view = glass_tabs(placement);
                    view.tabs = view.tabs.tab_bar_height(height);
                    view.tabs.selected_index.set(selected);
                    let mut tabs = tab_render_object(&view);
                    tabs.layout(LayoutConstraints::tight(300.0, 180.0));
                    // Exercise the selected face and the opposite end's hover
                    // and pressed feedback with the same nested geometry.
                    tabs.hovered_index = Some(1 - selected);
                    tabs.pressed_index = Some(1 - selected);
                    let mut ctx = PaintContext::new();
                    tabs.paint(&mut ctx, Point::ZERO);
                    let (bar, outer_radius) = ctx
                        .commands()
                        .iter()
                        .find_map(|command| match command {
                            PaintCommand::BackdropFilterRoundedRect {
                                rect,
                                corner_radius,
                                ..
                            } => Some((*rect, *corner_radius)),
                            _ => None,
                        })
                        .expect("glass capsule");
                    let mut faces = 0;
                    for command in ctx.commands() {
                        if let PaintCommand::FillRoundedRect {
                            rect,
                            corner_radius,
                            ..
                        } = command
                        {
                            let inset = rect.top() - bar.top();
                            assert_eq!(
                                *corner_radius + inset,
                                outer_radius,
                                "nested corner centers must match at height {height}"
                            );
                            assert_eq!(rect.top() + corner_radius, bar.top() + outer_radius);
                            assert_eq!(rect.bottom() - corner_radius, bar.bottom() - outer_radius);
                            faces += 1;
                        }
                    }
                    assert_eq!(faces, 2, "selection and interaction feedback");
                }
            }
        }
    }

    #[test]
    fn glass_tab_pressed_material_stays_translucent_and_more_distinct() {
        let mut tabs = tab_render_object(&glass_tabs(TabBarPlacement::Top));
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        let material_tint = |tabs: &TabViewRenderObject| {
            let mut ctx = PaintContext::new();
            tabs.paint(&mut ctx, Point::ZERO);
            ctx.commands()
                .iter()
                .rev()
                .find_map(|command| match command {
                    PaintCommand::FillRoundedRect { color, .. } => Some(*color),
                    _ => None,
                })
                .unwrap()
        };
        let rest = material_tint(&tabs);
        tabs.handle_event(
            &Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: tabs.tab_rect(0).origin.x + 12.0,
                y: 12.0,
                click_count: 1,
            }),
            Phase::Target,
        );
        let held = material_tint(&tabs);
        assert!(held.a > rest.a && held.a < 1.0);
        assert_eq!(tabs.selected_index.get(), 0);
        tabs.handle_event(
            &Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: tabs.tab_rect(0).origin.x + 12.0,
                y: 12.0,
            }),
            Phase::Target,
        );
        assert_eq!(material_tint(&tabs), rest);
    }

    #[test]
    fn tab_material_updates_clear_backdrop_dependency_when_removed() {
        let mut tabs = tab_render_object(&glass_tabs(TabBarPlacement::Top));
        assert!(tabs.reads_backdrop());
        tabs.update(&styled_tabs(TabStyle::default(), TabBarPlacement::Top));
        assert!(!tabs.reads_backdrop());
        tabs.update(&glass_tabs(TabBarPlacement::Top));
        assert!(tabs.reads_backdrop());
        let empty = TabViewContent {
            tabs: TabView::new(vec![]).material(style::GlassMaterial::regular()),
        };
        tabs.update(&empty);
        assert!(!tabs.reads_backdrop());
    }

    #[test]
    fn bubble_glass_is_default_for_both_tab_constructors_and_switches_live() {
        let selected = State::new(crate::state::generate_state_id(), 1);
        for tabs in [
            TabView::new(vec![TabItem::new("One", Spacer::new)]),
            TabView::with_selected_index(
                vec![
                    TabItem::new("One", Spacer::new),
                    TabItem::new("Two", Spacer::new),
                ],
                selected.clone(),
            ),
        ] {
            assert_eq!(tabs.material, Some(Glass::Regular));
            assert_eq!(tabs.current_style().background_color, Color::CLEAR);
            assert_eq!(tabs.current_style().indicator_height, 0.0);
            let mut render = tab_render_object(&TabViewContent { tabs: tabs.clone() });
            render.layout(LayoutConstraints::tight(300., 180.));
            assert!(render.reads_backdrop());
            let selection = tabs.selected_index.get();
            let simple = tabs.chrome_style(style::ChromeStyle::Simple);
            render.update(&TabViewContent {
                tabs: simple.clone(),
            });
            assert!(!render.reads_backdrop());
            assert_eq!(simple.selected_index.get(), selection);
            render.update(&TabViewContent {
                tabs: simple.chrome_style(style::ChromeStyle::BubbleGlass),
            });
            assert!(render.reads_backdrop());
        }
    }

    #[test]
    fn the_lens_of_a_single_tab_goes_around_the_whole_bar() {
        for width in 0..200 {
            let mut tabs = tab_render_object(&glass_tabs(TabBarPlacement::Top));
            tabs.labels.truncate(1);
            tabs.tab_padding = 5.0 + width as f32 * 0.37;
            tabs.layout(LayoutConstraints::tight(320.3, 120.0));
            let center = tabs.tab_rect(0).center();
            tabs.grab(center);
            for _ in 0..30 {
                tabs.advance_visual_animation(Duration::from_millis(16));
                let bar = tabs.bar_rect();
                if let Some(mark) = tabs.slide.mark() {
                    let lens = tabs.mark_rect(bar, mark);
                    assert!((lens.center().x - bar.center().x).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn only_a_moving_glass_selection_paints_beyond_the_bar() {
        for placement in [TabBarPlacement::Top, TabBarPlacement::Bottom] {
            for is_glass in [true, false] {
                let mut view = glass_tabs(placement);
                if !is_glass {
                    view.tabs = view.tabs.chrome_style(style::ChromeStyle::Simple);
                }
                let mut tabs = tab_render_object(&view);
                tabs.layout(LayoutConstraints::tight(320.0, 120.0));
                let y = tabs.tab_bar_origin_y();
                let bar = Rect::from_xywh(0.0, y, 320.0, tabs.tab_bar_height);
                let paint = |tabs: &TabViewRenderObject| {
                    tabs.paint(&mut PaintContext::new(), Point::ZERO);
                    tabs.paint_overlay(&mut PaintContext::new(), Point::ZERO)
                };
                let assert_rests = |tabs: &TabViewRenderObject| {
                    assert!(!paint(tabs));
                    assert_eq!(tabs.paint_outsets(), EdgeInsets::ZERO);
                    assert_eq!(tabs.self_paint_bounds(Point::ZERO), Some(bar));
                };
                assert_rests(&tabs);

                let center = tabs.tab_rect(0).center();
                tabs.grab(center);
                for _ in 0..60 {
                    tabs.advance_visual_animation(Duration::from_millis(16));
                }
                if !is_glass {
                    assert_rests(&tabs);
                    continue;
                }
                assert!(paint(&tabs));
                let outsets = tabs.paint_outsets();
                // Beyond the outer edge, but the page is inside of the view.
                let (outer, inner) = match placement {
                    TabBarPlacement::Bottom => (outsets.bottom, outsets.top),
                    _ => (outsets.top, outsets.bottom),
                };
                assert!(outer >= LENS_RISE && inner == 0.0, "{outsets:?}");
                let held = tabs.self_paint_bounds(Point::ZERO).unwrap();
                assert!(held.top() < bar.top() && held.bottom() > bar.bottom());

                // The first paint without the lens still cleans up below it.
                tabs.finish_visual_animation();
                assert_eq!(tabs.self_paint_bounds(Point::ZERO), Some(held));
                assert_rests(&tabs);
            }
        }
    }

    #[test]
    fn simple_style_retains_original_colors_and_selection() {
        let palette = ColorPalette::default();
        let tabs = TabView::new(vec![]).chrome_style(style::ChromeStyle::Simple);
        assert_eq!(
            tabs.current_style().background_color,
            style::surface_color(&palette, style::SurfaceRole::Structural)
        );
        assert_eq!(tabs.current_style().selected_color, palette.surface());
        assert_eq!(
            tabs.current_style().hover_color,
            palette.header_button_hover()
        );
        assert_eq!(tabs.current_style().border_color, Color::TRANSPARENT);
        assert_eq!(tabs.current_style().text_color, palette.text_secondary());
        assert_eq!(tabs.current_style().selected_text_color, palette.primary());
        assert_eq!(tabs.current_style().indicator_color, palette.primary());
        assert_eq!(
            tabs.current_style().indicator_height,
            style::metrics().tab_indicator_height
        );
    }

    #[test]
    fn custom_tab_style_paints_surfaces_labels_and_indicator_at_both_edges() {
        let style = custom_style();
        for (placement, expected_y) in [
            (TabBarPlacement::Top, 27.0),
            (TabBarPlacement::Bottom, 150.0),
        ] {
            let mut tabs = tab_render_object(&styled_tabs(style, placement));
            tabs.layout(LayoutConstraints::tight(300.0, 180.0));
            let editor = tabs.tab_rect(1);
            tabs.handle_event(
                &Event::Mouse(MouseEvent::Moved {
                    x: editor.origin.x + 1.0,
                    y: editor.origin.y + 1.0,
                }),
                Phase::Target,
            );
            let mut ctx = PaintContext::new();
            tabs.paint(&mut ctx, Point::ZERO);
            for expected in [style.background_color, style.border_color] {
                assert!(ctx.commands().iter().any(|command| matches!(command, PaintCommand::FillPath { color, .. } if *color == expected)));
            }
            assert!(ctx.commands().iter().any(|command| matches!(command,
                PaintCommand::FillRoundedRect { color, .. } if *color == style.selected_color)));
            assert!(ctx.commands().iter().any(|command| matches!(command,
                PaintCommand::FillRoundedRect { color, .. } if *color == style.hover_color)));
            for (label, expected) in [
                ("Mixer", style.selected_text_color),
                ("Editor", style.text_color),
            ] {
                assert!(ctx.commands().iter().any(|command| matches!(command, PaintCommand::DrawText { text, color, .. } if text == label && *color == expected)));
            }
            let indicator = ctx
                .commands()
                .iter()
                .find_map(|command| match command {
                    PaintCommand::FillPath { path, color } if *color == style.indicator_color => {
                        Some(path)
                    }
                    _ => None,
                })
                .expect("custom indicator");
            assert_eq!(indicator[0].y, expected_y);
            assert_eq!(indicator[2].y, expected_y + 3.0);
            assert_eq!(tabs.selected_index.get(), 0);
        }
    }

    #[test]
    fn style_update_reaches_existing_render_object() {
        let mut tabs = tab_render_object(&styled_tabs(TabStyle::default(), TabBarPlacement::Top));
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        assert!(matches!(
            tabs.update(&styled_tabs(custom_style(), TabBarPlacement::Top)),
            crate::element::UpdateResult::Updated
        ));
        let mut ctx = PaintContext::new();
        tabs.paint(&mut ctx, Point::ZERO);
        assert!(ctx.commands().iter().any(|command| matches!(command, PaintCommand::FillPath { color, .. } if *color == custom_style().indicator_color)));
        assert!(ctx.commands().iter().any(|command| matches!(command, PaintCommand::DrawText { color, .. } if *color == custom_style().selected_text_color)));
    }

    #[test]
    fn indicator_height_is_bounded_and_can_be_hidden() {
        for height in [0.0, -1.0, f32::NAN, f32::INFINITY, 300.0] {
            let style = TabStyle {
                indicator_height: height,
                ..custom_style()
            };
            let mut tabs = tab_render_object(&styled_tabs(style, TabBarPlacement::Top));
            tabs.layout(LayoutConstraints::tight(300.0, 180.0));
            let mut ctx = PaintContext::new();
            tabs.paint(&mut ctx, Point::ZERO);
            let indicator = ctx.commands().iter().find_map(|command| match command {
                PaintCommand::FillPath { path, color } if *color == style.indicator_color => {
                    Some(path)
                }
                _ => None,
            });
            if height == 300.0 {
                let path = indicator.expect("indicator clamped to tab height");
                assert_eq!(path[0].y, 0.0);
                assert_eq!(path[2].y, 30.0);
            } else {
                assert!(indicator.is_none());
            }
        }
    }

    #[test]
    fn simple_selection_is_an_inset_rounded_face_at_both_edges() {
        for placement in [TabBarPlacement::Top, TabBarPlacement::Bottom] {
            let mut tabs = tab_render_object(&styled_tabs(TabStyle::default(), placement));
            tabs.layout(LayoutConstraints::tight(300.0, 180.0));
            let mut ctx = PaintContext::new();
            tabs.paint(&mut ctx, Point::ZERO);
            let face = ctx
                .commands()
                .iter()
                .find_map(|command| match command {
                    PaintCommand::FillRoundedRect {
                        rect,
                        corner_radius,
                        ..
                    } => Some((*rect, *corner_radius)),
                    _ => None,
                })
                .expect("selected tab uses rounded material");
            let tab = tabs.tab_rect(0);
            assert_eq!(
                face.0.origin,
                Point::new(tab.origin.x + 3.0, tab.origin.y + 3.0)
            );
            assert_eq!(
                face.0.size,
                Size::new(tab.size.width - 6.0, tab.size.height - 6.0)
            );
            assert_eq!(face.1, 12.0);
            assert!(
                !ctx.commands()
                    .iter()
                    .any(|command| matches!(command, PaintCommand::DrawRoundedRectShadow { .. }))
            );
            assert_eq!(
                ctx.commands()
                    .iter()
                    .filter(|command| matches!(command, PaintCommand::FillPath { .. }))
                    .count(),
                1,
                "only the bar background is rectangular"
            );
            assert!(!ctx.commands().iter().any(|command| matches!(
                command,
                PaintCommand::StrokeRoundedRect { .. } | PaintCommand::StrokePath { .. }
            )));
        }
    }

    #[test]
    fn selected_tab_keeps_its_material_and_text_when_pressed() {
        let mut tabs = tab_render_object(&styled_tabs(TabStyle::default(), TabBarPlacement::Top));
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        tabs.handle_event(
            &Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 12.0,
                y: 12.0,
                click_count: 1,
            }),
            Phase::Target,
        );
        let mut ctx = PaintContext::new();
        tabs.paint(&mut ctx, Point::ZERO);
        assert!(ctx.commands().iter().any(|command| matches!(command,
            PaintCommand::FillRoundedRect { color, .. }
            if *color == tabs.selected_color.darken(0.04))));
        assert!(ctx.commands().iter().any(|command| matches!(command,
            PaintCommand::DrawText { text, color, .. }
            if text == "Mixer" && *color == tabs.selected_text_color)));
        assert!(
            !ctx.commands()
                .iter()
                .any(|command| matches!(command, PaintCommand::DrawRoundedRectShadow { .. }))
        );
    }

    #[test]
    fn selected_face_clamps_to_the_same_tab_as_content() {
        let content = styled_tabs(TabStyle::default(), TabBarPlacement::Top);
        content.tabs.selected_index.set(20);
        let mut tabs = tab_render_object(&content);
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        let mut ctx = PaintContext::new();
        tabs.paint(&mut ctx, Point::ZERO);
        assert!(ctx.commands().iter().any(|command| matches!(command,
            PaintCommand::DrawText { text, color, .. }
            if text == "Editor" && *color == tabs.selected_text_color)));
        assert_eq!(content.tabs.selected_tab_index(), 1);
    }

    #[test]
    fn label_vertical_alignment_keeps_the_baseline_when_translated() {
        let mut tabs = tab_render_object(&styled_tabs(TabStyle::default(), TabBarPlacement::Top));
        tabs.layout(LayoutConstraints::tight(300.0, 180.0));
        let mut ctx = PaintContext::new();
        tabs.paint(&mut ctx, Point::new(10.0, 20.0));
        let metrics = graphics::font_metrics_sized(tabs.font_size);
        let expected_baseline = 20.0 + (30.0 + metrics.ascent - metrics.descent) * 0.5;
        for command in ctx.commands() {
            if let PaintCommand::DrawText { position, .. } = command {
                assert!((position.y + metrics.ascent - expected_baseline).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn overflowing_tabs_are_not_hit_outside_the_view() {
        let mut tabs = tab_render_object(&styled_tabs(TabStyle::default(), TabBarPlacement::Top));
        tabs.layout(LayoutConstraints::tight(40.0, 180.0));
        assert!(tabs.hit_test(Point::new(20.0, 12.0)));
        assert!(!tabs.hit_test(Point::new(80.0, 12.0)));
        let mut ctx = PaintContext::new();
        tabs.paint(&mut ctx, Point::new(10.0, 20.0));
        assert!(
            matches!(ctx.commands().first(), Some(PaintCommand::PushClip { rect, .. })
            if *rect == Rect::from_xywh(10.0, 20.0, 40.0, 30.0))
        );
        assert!(matches!(ctx.commands().last(), Some(PaintCommand::PopClip)));
    }

    #[test]
    fn tab_strip_and_content_remain_visible_after_ancestor_state_update() {
        let sample = State::new(crate::state::generate_state_id(), 0u32);
        let harness = UpdatingTabHarness {
            sample: sample.clone(),
            selected_tab: State::new(crate::state::generate_state_id(), 0usize),
        };
        let mut pipeline = RenderingPipeline::new();
        pipeline.resize(Size::new(780.0, 600.0));
        pipeline.set_root(harness.create_element());
        pipeline.layout_initial();

        let first = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(30, 190));
        assert_eq!(first, Some(Color::rgb(20, 80, 180).to_bgra()));

        sample.set(1);
        let second = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(30, 190));
        assert_eq!(second, Some(Color::rgb(20, 180, 80).to_bgra()));
    }
}
