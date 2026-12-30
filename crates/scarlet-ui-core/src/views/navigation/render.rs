//! Render objects used by `NavigationView`.

use crate::buffer::Buffer;
use crate::color::{Color, ColorPalette};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Affine, EdgeInsets, Point, Rect, Size};
use crate::graphics;
use crate::icon::{Icon, IconStyle};
use crate::renderer::PaintContext;
use crate::state::State;
use crate::view::View;
use crate::views::navigation::view::{NavigationPresentation, NavigationSidebarStyle};
use crate::views::reaction::{self, Mark, Press, Slide, Span};
use crate::views::style;
use crate::views::text_fit::{Truncation, shorten};
use crate::views::{Badge, badge};
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::Cell;
use core::time::Duration;

/// Layout render object for the complete navigation view.
///
/// Sidebar painting and pointer interaction belong to the last child render
/// object. Keeping that region as a real element lets the event dispatcher's
/// hover-path diff generate `Entered` and `Exited` at the sidebar boundary.
pub struct NavigationViewRenderObject {
    safe_area_insets: EdgeInsets,
    floating_bar_bottom_overlap: f32,
    sidebar_width: f32,
    header_height: f32,
    automatic_header_height: bool,
    presentation: NavigationPresentation,
    minimum_content_size: Size,
    size: Size,
}

const BOTTOM_BAR_EXTRA_HEIGHT: f32 = 12.0;
const BOTTOM_BAR_ICON_TOP_INSET: f32 = 8.0;
const BOTTOM_BAR_TEXT_BOTTOM_INSET: f32 = 5.0;
const CHROME_MARGIN: f32 = 8.0;
const CHROME_GAP: f32 = 8.0;
const FLOATING_BAR_RADIUS: f32 = 28.0;
const SIDEBAR_RADIUS: f32 = 16.0;
const SIDEBAR_INSET: f32 = 8.0;
const ROW_HEIGHT: f32 = 36.0;
/// From the top of one row to that of the next.
const ROW_PITCH: f32 = 40.0;
/// What a wide row gives way across when it is stretched is that of something
/// this wide. Otherwise its ends would fly about.
const ROW_SQUEEZE: f32 = 56.0;

/// The lens of the floating sidebar. TEMPORARY, until one of the two is
/// chosen: `SCARLET_UI_SIDEBAR_LENS=B` in the environment of the compiler
/// takes the second one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidebarLens {
    /// A: all that the lens of the bottom bar does, along the column.
    Full,
    /// B: a low lens during a press and on the way, which cannot be dragged.
    Restrained,
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static TESTED_LENS: Cell<Option<SidebarLens>> = const { Cell::new(None) };
}

impl SidebarLens {
    fn chosen() -> Self {
        #[cfg(test)]
        if let Some(lens) = TESTED_LENS.with(Cell::get) {
            return lens;
        }
        match option_env!("SCARLET_UI_SIDEBAR_LENS") {
            Some("B") => Self::Restrained,
            _ => Self::Full,
        }
    }

    /// How much wider and higher than its row the lens is.
    fn growth(self) -> Size {
        match self {
            // Over both edges of the panel, but below no other label.
            Self::Full => Size::new(24.0, 16.0),
            Self::Restrained => Size::new(14.0, 8.0),
        }
    }

    /// How much larger the parts of a row look. That of a bar would push the
    /// end of a long label into its badge.
    fn scale(self, lift: f32) -> f32 {
        match self {
            Self::Full => 1.0 + 0.04 * lift,
            Self::Restrained => 1.0 + 0.02 * lift,
        }
    }

    /// How strong the glass and the shadow are. A low lens ends near the icon,
    /// and would throw that onto its rim.
    fn strength(self) -> f32 {
        match self {
            Self::Full => 1.0,
            Self::Restrained => 0.5,
        }
    }

    fn rest_radius(self) -> f32 {
        match self {
            Self::Full => ROW_HEIGHT * 0.5,
            Self::Restrained => 12.0,
        }
    }
}

/// What holds the bar down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
    Mouse,
    Touch(u64),
}

fn bottom_bar_height(navigation_item_height: f32) -> f32 {
    navigation_item_height.max(0.0) + BOTTOM_BAR_EXTRA_HEIGHT
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BottomBarContentGeometry {
    icon_origin: Option<Point>,
    text_origin: Point,
}

fn bottom_bar_content_geometry(
    item: Rect,
    shows_icon: bool,
    icon_size: f32,
    font_size: f32,
    text_width: f32,
) -> BottomBarContentGeometry {
    let text_x = item.origin.x + (item.size.width - text_width) * 0.5;
    let text_height = graphics::line_height_sized(font_size) as f32;
    BottomBarContentGeometry {
        icon_origin: shows_icon.then(|| {
            Point::new(
                item.origin.x + (item.size.width - icon_size) * 0.5,
                item.origin.y + BOTTOM_BAR_ICON_TOP_INSET,
            )
        }),
        text_origin: Point::new(
            text_x,
            if shows_icon {
                item.origin.y + item.size.height - text_height - BOTTOM_BAR_TEXT_BOTTOM_INSET
            } else {
                item.origin.y + (item.size.height - text_height) * 0.5
            },
        ),
    }
}

impl NavigationViewRenderObject {
    /// Create a navigation layout render object.
    ///
    /// # Arguments
    ///
    /// * `sidebar_width` - Fixed width reserved for the sidebar child.
    /// * `header_height` - Height reserved above the content child.
    ///
    /// # Returns
    ///
    /// A render object ready to lay out navigation children.
    pub fn new(sidebar_width: f32, header_height: f32) -> Self {
        Self::new_with_presentation_and_content_size(
            sidebar_width,
            header_height,
            NavigationPresentation::Sidebar,
            Size::new(320.0, 240.0),
        )
    }

    /// Create a navigation layout render object with a presentation policy.
    ///
    /// # Arguments
    ///
    /// * `sidebar_width` - Fixed width reserved by sidebar presentation.
    /// * `header_height` - Height reserved above the content child.
    /// * `presentation` - Adaptive or forced navigation presentation.
    ///
    /// # Returns
    ///
    /// A configured render object ready to lay out navigation children.
    pub fn new_with_presentation(
        sidebar_width: f32,
        header_height: f32,
        presentation: NavigationPresentation,
    ) -> Self {
        Self::new_with_presentation_and_content_size(
            sidebar_width,
            header_height,
            presentation,
            Size::new(320.0, 240.0),
        )
    }

    /// Create a navigation layout with explicit adaptive content requirements.
    ///
    /// # Arguments
    ///
    /// * `sidebar_width` - Fixed width reserved by sidebar presentation.
    /// * `header_height` - Height reserved above the content child.
    /// * `presentation` - Adaptive or forced navigation presentation.
    /// * `minimum_content_size` - Smallest useful selected-content area.
    ///
    /// # Returns
    ///
    /// A configured render object ready for per-window adaptive layout.
    pub fn new_with_presentation_and_content_size(
        sidebar_width: f32,
        header_height: f32,
        presentation: NavigationPresentation,
        minimum_content_size: Size,
    ) -> Self {
        Self {
            sidebar_width,
            header_height: header_height.max(0.0),
            automatic_header_height: false,
            safe_area_insets: EdgeInsets::ZERO,
            floating_bar_bottom_overlap: 0.0,
            presentation,
            minimum_content_size,
            size: Size::ZERO,
        }
    }

    pub(crate) fn set_header_layout(&mut self, automatic: bool) -> bool {
        let changed = self.automatic_header_height != automatic;
        self.automatic_header_height = automatic;
        changed
    }

    pub(crate) fn set_floating_bar_bottom_overlap(&mut self, overlap: f32) -> bool {
        let changed = self.floating_bar_bottom_overlap != overlap;
        self.floating_bar_bottom_overlap = overlap;
        changed
    }

    /// Update navigation layout configuration.
    pub(crate) fn update_configuration(
        &mut self,
        sidebar_width: f32,
        header_height: f32,
        presentation: NavigationPresentation,
        minimum_content_size: Size,
    ) -> bool {
        let changed = self.sidebar_width != sidebar_width
            || self.header_height != header_height.max(0.0)
            || self.presentation != presentation
            || self.minimum_content_size != minimum_content_size;
        self.sidebar_width = sidebar_width;
        self.header_height = header_height.max(0.0);
        self.presentation = presentation;
        self.minimum_content_size = minimum_content_size;
        changed
    }
}

impl ElementRenderObject for NavigationViewRenderObject {
    fn accessibility(&self) -> Option<crate::accessibility::AccessibilityInfo> {
        // The sidebar and the header are drawn over the content they lead to.
        Some(crate::accessibility::AccessibilityInfo {
            front_first: true,
            ..Default::default()
        })
    }

    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        self.safe_area_insets = insets;
    }

    // Navigation assigns separate reservations to content and fixed chrome.
    fn child_safe_area_insets(&self, _insets: EdgeInsets) -> EdgeInsets {
        EdgeInsets::ZERO
    }
    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(
            constraints.min_width.min(constraints.max_width),
            constraints.min_height.min(constraints.max_height),
        );
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let has_header = self.automatic_header_height || self.header_height > 0.0;
        let content_index = 0;
        let navigation_index = if has_header { 2 } else { 1 };
        if children.len() != navigation_index + 1 {
            crate::logln!(
                "[NavigationViewRenderObject::layout] WARNING: expected {} children, got {}",
                navigation_index + 1,
                children.len()
            );
        }

        let size = Size::new(
            constraints.max_width.max(0.0),
            constraints.max_height.max(0.0),
        );
        let navigation = children
            .last()
            .and_then(|c| c.render_object())
            .and_then(|r| r.as_any().downcast_ref::<NavigationSidebarRenderObject>());
        let floating =
            navigation.is_some_and(|r| r.sidebar_style == NavigationSidebarStyle::Floating);
        let bottom_height = navigation.map_or_else(
            || bottom_bar_height(style::metrics().navigation_item_height),
            NavigationSidebarRenderObject::preferred_bottom_bar_height,
        );
        let safe = crate::geometry::safe_area_rect(size, self.safe_area_insets);
        let margin = if floating { CHROME_MARGIN } else { 0. };
        let gap = if floating { CHROME_GAP } else { 0. };
        let reserved_sidebar = if self.sidebar_width > 0. {
            self.sidebar_width + margin * 2. + gap
        } else {
            margin * 2.
        };
        let presentation = self.presentation.resolve_for_size(
            safe.size,
            reserved_sidebar,
            self.minimum_content_size,
            bottom_height + margin + gap,
        );
        let mx = margin.min(safe.size.width * 0.5);
        let my = margin.min(safe.size.height * 0.5);
        let mut body = safe.inset(EdgeInsets::new(mx, my, mx, my));
        let navigation_rect = if presentation == NavigationPresentation::Sidebar {
            let width = self.sidebar_width.min(body.size.width).max(0.);
            let rect = Rect::from_xywh(body.left(), body.top(), width, body.size.height);
            if width > 0. {
                let advance = (width + gap).min(body.size.width);
                body.origin.x += advance;
                body.size.width -= advance;
            }
            rect
        } else {
            // The system bottom inset and the outer margin provide the same
            // breathing room. Share them; only explicit home-indicator overlap
            // may move the bar into that reservation.
            let shift = if floating && size.height > size.width {
                self.floating_bar_bottom_overlap
                    .min((self.safe_area_insets.bottom - 20.).max(0.))
            } else {
                0.
            };
            let bottom = if floating {
                (size.height - self.safe_area_insets.bottom.max(margin) + shift).max(safe.top())
            } else {
                safe.bottom()
            };
            let height = bottom_height.min((bottom - body.top()).max(0.));
            let rect = Rect::from_xywh(body.left(), bottom - height, body.size.width, height);
            body.size.height = (rect.top() - gap - body.top()).max(0.);
            rect
        };
        let header_rect = if has_header {
            let height = if self.automatic_header_height {
                children.get_mut(1).map_or(0., |header| {
                    header.set_safe_area_insets(EdgeInsets::ZERO);
                    let measured = header.layout(LayoutConstraints::new(
                        body.size.width,
                        body.size.width,
                        0.,
                        body.size.height,
                    ));
                    if measured.height.is_finite() {
                        measured.height.clamp(0., body.size.height)
                    } else {
                        0.
                    }
                })
            } else {
                self.header_height.min(body.size.height)
            };
            let rect = Rect::from_xywh(body.left(), body.top(), body.size.width, height);
            if height > 0. {
                let advance = (height + gap).min(body.size.height);
                body.origin.y += advance;
                body.size.height -= advance;
            }
            Some(rect)
        } else {
            None
        };
        if let Some(navigation) = children.get_mut(navigation_index) {
            if let Some(render) = navigation.render_object_mut().and_then(|r| {
                r.as_any_mut()
                    .downcast_mut::<NavigationSidebarRenderObject>()
            }) {
                render.set_presentation(presentation);
            }
            navigation.layout(LayoutConstraints::tight(
                navigation_rect.size.width,
                navigation_rect.size.height,
            ));
            navigation.set_position(navigation_rect.origin);
        }
        if let Some(rect) = header_rect
            && let Some(header) = children.get_mut(1)
        {
            if !self.automatic_header_height {
                header.set_safe_area_insets(EdgeInsets::ZERO);
                header.layout(LayoutConstraints::tight(rect.size.width, rect.size.height));
            }
            // Preserve loose height constraints so live extension rows propagate
            // intrinsic-size changes to navigation without replacing the body.
            header.set_position(rect.origin);
        }
        if let Some(content) = children.get_mut(content_index) {
            if floating {
                // One continuous canvas; safe bounds come from the same body
                // outlines used to place both chrome surfaces. Shadows are
                // deliberately absent from this calculation.
                content.set_safe_area_insets(EdgeInsets::new(
                    body.left(),
                    body.top(),
                    (size.width - body.right()).max(0.),
                    (size.height - body.bottom()).max(0.),
                ));
                content.layout(LayoutConstraints::tight(size.width, size.height));
                content.set_position(Point::ZERO);
            } else {
                content.set_safe_area_insets(EdgeInsets::ZERO);
                content.layout(LayoutConstraints::tight(body.size.width, body.size.height));
                content.set_position(body.origin);
            }
        }

        self.size = size;
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Declarative child view for the interactive navigation sidebar.
#[derive(Clone)]
pub(crate) struct NavigationSidebar {
    labels: Vec<String>,
    icons: Vec<Option<Icon>>,
    badges: Vec<Option<Badge>>,
    selection_callbacks: Vec<Option<Rc<dyn Fn()>>>,
    selected_index: State<usize>,
    shows_icons: bool,
    icon_style: IconStyle,
    icon_color: Option<Color>,
    presentation: NavigationPresentation,
    sidebar_style: NavigationSidebarStyle,
}

impl NavigationSidebar {
    pub(crate) fn new(
        labels: Vec<String>,
        icons: Vec<Option<Icon>>,
        selection_callbacks: Vec<Option<Rc<dyn Fn()>>>,
        selected_index: State<usize>,
        shows_icons: bool,
        icon_style: IconStyle,
        icon_color: Option<Color>,
        presentation: NavigationPresentation,
    ) -> Self {
        Self {
            labels,
            icons,
            badges: Vec::new(),
            selection_callbacks,
            selected_index,
            shows_icons,
            icon_style,
            icon_color,
            presentation,
            sidebar_style: NavigationSidebarStyle::Simple,
        }
    }
}

impl NavigationSidebar {
    pub(crate) fn sidebar_style(mut self, style: NavigationSidebarStyle) -> Self {
        self.sidebar_style = style;
        self
    }

    pub(crate) fn badges(mut self, badges: Vec<Option<Badge>>) -> Self {
        self.badges = badges;
        self
    }
}

impl View for NavigationSidebar {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new_with_builder(
            self.clone(),
            NavigationSidebarRenderObject::from_view,
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Paint and interaction render object for the sidebar region.
pub(crate) struct NavigationSidebarRenderObject {
    labels: Vec<String>,
    icons: Vec<Option<Icon>>,
    badges: Vec<Option<Badge>>,
    selection_callbacks: Vec<Option<Rc<dyn Fn()>>>,
    selected_index: State<usize>,
    selection_value: usize,
    shows_icons: bool,
    icon_style: IconStyle,
    icon_color: Option<Color>,
    hovered_index: Option<usize>,
    last_painted_hovered_index: Cell<Option<usize>>,
    item_height: f32,
    size: Size,
    buffer: Option<Buffer>,
    font_size: f32,
    icon_size: u32,
    item_padding: f32,
    presentation_policy: NavigationPresentation,
    presentation: NavigationPresentation,
    sidebar_style: NavigationSidebarStyle,
    held_by: Option<Holder>,
    sidebar_lens: SidebarLens,
    slide: Slide,
    /// The light of a held row where nothing moves.
    row_press: Press,
    pressed_row: usize,
}

impl NavigationSidebarRenderObject {
    fn from_view(view: &NavigationSidebar) -> Self {
        Self {
            labels: view.labels.clone(),
            icons: view.icons.clone(),
            badges: view.badges.clone(),
            selection_callbacks: view.selection_callbacks.clone(),
            selected_index: view.selected_index.clone(),
            selection_value: view.selected_index.get(),
            shows_icons: view.shows_icons,
            icon_style: view.icon_style,
            icon_color: view.icon_color,
            hovered_index: None,
            last_painted_hovered_index: Cell::new(None),
            item_height: style::metrics().navigation_item_height,
            size: Size::ZERO,
            buffer: None,
            font_size: 14.0,
            icon_size: 16,
            item_padding: 8.0,
            presentation_policy: view.presentation,
            presentation: view.presentation,
            sidebar_style: view.sidebar_style,
            held_by: None,
            sidebar_lens: SidebarLens::chosen(),
            slide: Slide::default(),
            row_press: Press::default(),
            pressed_row: 0,
        }
    }

    /// Whether the selection becomes a lens while it is held.
    fn has_lens(&self) -> bool {
        self.is_glass_bottom_bar() || self.is_floating()
    }

    /// Whether the selection can be picked up and moved.
    pub(crate) fn has_loose_lens(&self) -> bool {
        self.is_glass_bottom_bar() || self.is_floating() && self.sidebar_lens == SidebarLens::Full
    }

    /// The place of a point along the direction that the selection moves in.
    fn along(&self, at: Point) -> f32 {
        if self.is_glass_bottom_bar() {
            at.x
        } else {
            at.y
        }
    }

    /// The last item that can be seen and reached.
    fn last_in_reach(&self) -> usize {
        let last = self.labels.len().saturating_sub(1);
        if self.is_glass_bottom_bar() {
            return last;
        }
        let room = (self.size.height - 2.0 * SIDEBAR_INSET - 1.0).max(0.0);
        last.min((room / ROW_PITCH) as usize)
    }

    /// Where an item is along the direction that the selection moves in.
    fn item_span(&self, index: usize) -> Span {
        let rect = self.item_rect(index);
        if self.presentation == NavigationPresentation::BottomBar {
            Span::across(rect)
        } else {
            Span::along(rect)
        }
    }

    /// Where the selection rests.
    fn home(&self) -> Span {
        self.item_span(self.selected_index.get())
    }

    /// The item at a point. Like a slider, a bar with a lens that is held stays
    /// so wherever the pointer goes, and only the place along it counts.
    fn item_for(&self, at: Point, holder: Holder) -> Option<usize> {
        if let Some(index) = self.index_at_point(at.x, at.y) {
            return Some(index);
        }
        if !self.has_loose_lens() || self.labels.is_empty() || self.held_by != Some(holder) {
            return None;
        }
        let first = self.item_rect(0);
        let part = if self.is_glass_bottom_bar() {
            (at.x - first.left()) / first.size.width.max(1.0)
        } else {
            (at.y - first.top()) / ROW_PITCH
        };
        Some((part.max(0.0) as usize).min(self.last_in_reach()))
    }

    /// The row that is lit because nothing moves.
    fn lit_row(&self) -> Option<usize> {
        (self.row_press.glow() > 0.0).then_some(self.pressed_row)
    }

    /// Something was pressed: pick up the lens, or light the row. Return
    /// whether something looks different before any time has passed.
    pub(crate) fn press(&mut self, at: Point, holder: Holder) -> bool {
        if self.held_by.is_some_and(|held_by| held_by != holder)
            // Below the rows there is nothing to pick up.
            || self.is_floating() && self.index_at_point(at.x, at.y).is_none()
        {
            return false;
        }
        let lit = self.lit_row();
        self.held_by = Some(holder);
        self.grab(at, holder);
        self.lit_row() != lit
    }

    fn grab(&mut self, at: Point, holder: Holder) {
        let Some(index) = self.item_for(at, holder).filter(|_| self.has_lens()) else {
            return;
        };
        let (home, item) = (self.home(), self.item_span(index));
        if self.has_loose_lens() {
            self.slide.press(home, item, self.along(at));
        } else {
            self.slide.press_from(home, item);
        }
        self.pressed_row = index;
        if self.is_floating() && !self.slide.is_held() {
            self.row_press.set(true);
        }
    }

    /// The pointer or finger that holds the bar moved. This returns the same
    /// as [`Self::press`].
    pub(crate) fn drag(&mut self, at: Point, holder: Holder) -> bool {
        if self.held_by != Some(holder) || !self.has_lens() {
            return false;
        }
        let lit = self.lit_row();
        let index = self.item_for(at, holder);
        if index.is_none() || !self.has_loose_lens() && index != Some(self.pressed_row) {
            // A press belongs to the row where it began.
            self.relax();
            return false;
        }
        if !self.slide.is_held() {
            self.grab(at, holder);
        }
        if self.has_loose_lens() {
            let first = self.item_span(0);
            let last = self.item_span(self.last_in_reach());
            let along = self.along(at);
            let target = Span {
                center: along.clamp(first.center, last.center.max(first.center)),
                length: first.length,
            };
            self.slide.drag(target, along);
        }
        self.lit_row() != lit
    }

    /// The pointer left while its button can still be down.
    pub(crate) fn leave(&mut self) {
        if !self.has_loose_lens() {
            self.relax();
        }
    }

    fn relax(&mut self) {
        self.slide.release();
        self.row_press.set(false);
    }

    /// Whether the press of `holder` has left the row where it began, and will
    /// choose nothing when it ends at `at`. A lens that can be moved takes the
    /// press along.
    pub(crate) fn has_left(&self, at: Point, holder: Holder) -> bool {
        self.is_floating()
            && !self.has_loose_lens()
            && self.held_by == Some(holder)
            && self.index_at_point(at.x, at.y) != Some(self.pressed_row)
    }

    /// The lens was let go. Return the item that it was held at.
    pub(crate) fn drop_lens(&mut self, at: Point, holder: Holder) -> Option<usize> {
        let index = self.item_for(at, holder);
        (self.release(holder) && self.has_lens())
            .then_some(index)
            .flatten()
    }

    /// The press ended or was cancelled. Return whether it was this one.
    pub(crate) fn release(&mut self, holder: Holder) -> bool {
        let ended = self.held_by == Some(holder);
        if ended {
            self.held_by = None;
            self.relax();
        }
        ended
    }

    /// What holds the bar keeps it, and picks the lens up again when it moves.
    fn stop_motion(&mut self) -> bool {
        // Both have to be told.
        self.slide.finish() | self.row_press.finish()
    }

    pub(crate) fn hovered_index(&self) -> Option<usize> {
        self.hovered_index
    }

    pub(crate) fn set_hovered_index(&mut self, index: Option<usize>) {
        self.hovered_index = index;
    }

    pub(crate) fn set_presentation(&mut self, presentation: NavigationPresentation) {
        if core::mem::replace(&mut self.presentation, presentation) != presentation {
            self.held_by = None;
            self.stop_motion();
        }
    }

    pub(crate) fn index_at_point(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0.0 || x >= self.size.width || y < 0.0 {
            return None;
        }
        if y >= self.size.height {
            return None;
        }
        if self.is_glass_bottom_bar() {
            let panel = self.glass_bottom_panel(Point::ZERO);
            let radius = style::radius_for(panel, FLOATING_BAR_RADIUS);
            let dx = (x - x.clamp(
                panel.origin.x + radius,
                panel.origin.x + panel.size.width - radius,
            ))
            .abs();
            let dy = (y - y.clamp(
                panel.origin.y + radius,
                panel.origin.y + panel.size.height - radius,
            ))
            .abs();
            if x < panel.origin.x
                || x >= panel.origin.x + panel.size.width
                || y < panel.origin.y
                || y >= panel.origin.y + panel.size.height
                || dx * dx + dy * dy > radius * radius
            {
                return None;
            }
            return (0..self.labels.len()).find(|&index| {
                let item = self.glass_bottom_item(Point::ZERO, index);
                x >= item.origin.x && x < item.origin.x + item.size.width
            });
        }
        if self.is_floating() {
            if x < SIDEBAR_INSET || x >= self.size.width - SIDEBAR_INSET || y < SIDEBAR_INSET {
                return None;
            }
            let index = ((y - SIDEBAR_INSET) / ROW_PITCH) as usize;
            return (index < self.labels.len()
                && y < SIDEBAR_INSET + index as f32 * ROW_PITCH + ROW_HEIGHT
                && y < self.size.height - SIDEBAR_INSET)
                .then_some(index);
        }
        let index = match self.presentation {
            NavigationPresentation::BottomBar => {
                if self.labels.is_empty() {
                    return None;
                }
                let item_width = self.size.width / self.labels.len() as f32;
                (x / item_width) as usize
            }
            NavigationPresentation::Automatic | NavigationPresentation::Sidebar => {
                (y / self.item_height) as usize
            }
        };
        (index < self.labels.len()).then_some(index)
    }

    pub(crate) fn labels(&self) -> &[String] {
        &self.labels
    }

    pub(crate) fn badge(&self, index: usize) -> Option<&Badge> {
        self.badges.get(index).and_then(Option::as_ref)
    }

    /// The style of an icon in a bar, with room for its badge.
    fn bar_icon_style(&self, index: usize) -> IconStyle {
        let height = self.badge(index).map_or(0.0, Badge::height);
        badge::beside_badge(self.icon_style, height, self.icon_size as f32)
    }

    /// Paint the badge of an item in a bar on its icon, or after its text.
    fn paint_bar_badge(
        &self,
        ctx: &mut PaintContext<'_>,
        index: usize,
        icon: Option<Point>,
        text: Rect,
    ) {
        let Some(badge) = self.badge(index) else {
            return;
        };
        if let Some(icon) = icon {
            let size = self.icon_size as f32;
            badge.paint_on_icon(ctx, icon, size);
        } else {
            badge.paint(ctx, text.right() + 4.0, text.center().y);
        }
    }

    /// The label of a row, shortened if its badge needs the room.
    fn row_label(&self, index: usize, left: f32, row: Rect) -> String {
        let label = &self.labels[index];
        let Some(badge) = self.badge(index) else {
            return label.clone();
        };
        let room = row.right() - 12.0 - badge.size().width - badge::GAP - left;
        let measure = graphics::TextMeasure::new(label, self.font_size);
        shorten(label, &measure, room, Truncation::Tail)
    }

    /// Paint the badge of a row at its end.
    fn paint_row_badge(&self, ctx: &mut PaintContext<'_>, index: usize, row: Rect) {
        if let Some(badge) = self.badge(index) {
            let left = row.right() - 12.0 - badge.size().width;
            badge.paint(ctx, left, row.center().y);
        }
    }

    /// The region that [`Self::index_at_point`] maps to a destination.
    pub(crate) fn item_rect(&self, index: usize) -> Rect {
        if self.is_glass_bottom_bar() {
            return self.glass_bottom_item(Point::ZERO, index);
        }
        if self.is_floating() {
            return self.floating_row(Point::ZERO, index);
        }
        match self.presentation {
            NavigationPresentation::BottomBar => {
                let width = self.size.width / self.labels.len().max(1) as f32;
                Rect::from_xywh(index as f32 * width, 0.0, width, self.size.height)
            }
            NavigationPresentation::Automatic | NavigationPresentation::Sidebar => Rect::from_xywh(
                0.0,
                index as f32 * self.item_height,
                self.size.width,
                self.item_height,
            ),
        }
    }

    pub(crate) fn selected_index(&self) -> &State<usize> {
        &self.selected_index
    }

    pub(crate) fn selection_callback(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        self.selection_callbacks.get(index).cloned().flatten()
    }

    fn is_floating(&self) -> bool {
        self.sidebar_style == NavigationSidebarStyle::Floating
            && self.presentation != NavigationPresentation::BottomBar
    }

    fn is_glass_bottom_bar(&self) -> bool {
        self.sidebar_style == NavigationSidebarStyle::Floating
            && self.presentation == NavigationPresentation::BottomBar
    }

    fn preferred_bottom_bar_height(&self) -> f32 {
        if self.sidebar_style != NavigationSidebarStyle::Floating {
            return bottom_bar_height(self.item_height);
        }
        let content_height = graphics::line_height_sized(self.font_size) as f32
            + if self.shows_icons {
                self.icon_size as f32 + 4.0
            } else {
                0.0
            };
        // Keep 8px inside the glass above/below the icon-label group, plus
        // independent outer margins. Large labels can grow the allocation.
        (content_height + 16.0).max(56.0)
    }

    fn glass_bottom_panel(&self, origin: Point) -> Rect {
        Rect::new(origin, self.size)
    }

    fn glass_bottom_item(&self, origin: Point, index: usize) -> Rect {
        let panel = self.glass_bottom_panel(origin);
        let inset = 4.0_f32.min(panel.size.width * 0.5);
        let width = (panel.size.width - inset * 2.0) / self.labels.len().max(1) as f32;
        Rect::from_xywh(
            panel.origin.x + inset + index as f32 * width,
            panel.origin.y,
            width,
            panel.size.height,
        )
    }

    /// The color of the mark of the selection. In a bar it is denser below a
    /// pointer, but not while it is a lens.
    fn mark_color(&self, tone: f32) -> Color {
        let is_hovered =
            self.has_loose_lens() && self.hovered_index == Some(self.selected_index.get());
        let hover = if is_hovered { 1.0 - tone } else { 0.0 };
        let opacity = 0.075 + 0.035 * hover;
        ColorPalette::current().primary().with_opacity(opacity)
    }

    fn paint_glass_bottom_bar(&self, ctx: &mut PaintContext<'_>, origin: Point) {
        let palette = ColorPalette::current();
        let bounds = self.glass_bottom_panel(origin);
        if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
            return;
        }
        let mark = self.slide.mark();
        let panel = mark.map_or(bounds, |mark| self.grown_panel(bounds, mark));
        let radius = style::radius_for(panel, FLOATING_BAR_RADIUS);
        let mut material = style::GlassMaterial::regular();
        material.tint = palette.text().with_opacity(0.018).blend_over(material.tint);
        style::elevation_shadow(
            ctx,
            panel,
            radius,
            palette.shadow(),
            style::ElevationRole::Raised,
        );
        ctx.push_rounded_clip(panel, radius);
        style::paint_glass_material(ctx, panel, radius, material);
        if let Some(mark) = mark {
            let lens = self.lens_rect(origin, mark);
            self.paint_bottom_items(ctx, origin, palette.text(), |item| {
                !reaction::covers(Span::across(lens), Span::across(item))
            });
            ctx.pop_clip();
            self.paint_selection_lens(ctx, origin, mark, lens);
            return;
        }
        for index in 0..self.labels.len() {
            let item = self.glass_bottom_item(origin, index);
            let inset_x = 2.0_f32.min(item.size.width * 0.5);
            let inset_y = 4.0_f32.min(item.size.height * 0.5);
            let face = Rect::from_xywh(
                item.origin.x + inset_x,
                item.origin.y + inset_y,
                (item.size.width - inset_x * 2.0).max(0.0),
                (item.size.height - inset_y * 2.0).max(0.0),
            );
            let selected = self.selected_index.get() == index;
            let hovered = self.hovered_index == Some(index);
            ctx.push_clip(item);
            // One backdrop sample for the group; selection is a thin overlay
            // within that material, never a second glass slab or an edge rule.
            if selected {
                ctx.fill_rounded_rect(
                    face,
                    style::radius_for(face, FLOATING_BAR_RADIUS - 4.0),
                    self.mark_color(0.0),
                );
            } else if hovered {
                ctx.fill_rounded_rect(
                    face,
                    style::radius_for(face, FLOATING_BAR_RADIUS - 4.0),
                    palette.text().with_opacity(0.04),
                );
            }
            let color = if selected {
                palette.primary()
            } else {
                palette.text()
            };
            self.paint_bottom_item(ctx, item, index, color);
            ctx.pop_clip();
        }
        ctx.pop_clip();
    }

    fn paint_bottom_items(
        &self,
        ctx: &mut PaintContext<'_>,
        origin: Point,
        color: Color,
        is_shown: impl Fn(Rect) -> bool,
    ) {
        for index in 0..self.labels.len() {
            let item = self.glass_bottom_item(origin, index);
            if is_shown(item) {
                ctx.push_clip(item);
                self.paint_bottom_item(ctx, item, index, color);
                ctx.pop_clip();
            }
        }
    }

    /// The whole bar gives way a little when its lens is picked up, most in
    /// the direction in which that moves.
    fn grown_panel(&self, panel: Rect, mark: Mark) -> Rect {
        let (long, short) = (3.0 * mark.opacity(), mark.opacity());
        let (x, y) = match (self.is_glass_bottom_bar(), self.sidebar_lens) {
            (true, _) => (long, short),
            (false, SidebarLens::Full) => (short, long),
            (false, SidebarLens::Restrained) => return panel,
        };
        Rect::from_xywh(
            panel.origin.x - x,
            panel.origin.y - y,
            panel.size.width + 2.0 * x,
            panel.size.height + 2.0 * y,
        )
    }

    /// The mark of the selection: a pill in the bar, or, when it is picked up,
    /// a lens that is higher than the bar.
    fn lens_rect(&self, origin: Point, mark: Mark) -> Rect {
        if self.is_floating() {
            let row = self.floating_row(origin, 0);
            let growth = self.sidebar_lens.growth();
            let squeezed = row.size.width.min(ROW_SQUEEZE);
            let size = mark.stretched(mark.span.length + growth.height * mark.lift, squeezed);
            let width = row.size.width + growth.width * mark.lift + size.height - squeezed;
            return Rect::from_xywh(
                row.center().x - width * 0.5,
                origin.y + mark.span.center - size.width * 0.5,
                width,
                size.width,
            );
        }
        let size = mark.stretched(
            mark.span.length - 4.0 + 12.0 * mark.lift,
            self.size.height - 8.0 + 18.0 * mark.lift,
        );
        Rect::from_xywh(
            origin.x + mark.span.center - size.width * 0.5,
            origin.y + (self.size.height - size.height) * 0.5,
            size.width,
            size.height,
        )
    }

    fn paint_selection_lens(
        &self,
        ctx: &mut PaintContext<'_>,
        origin: Point,
        mark: Mark,
        lens: Rect,
    ) {
        let primary = ColorPalette::current().primary();
        let lift = mark.opacity();
        let round = lens.size.width.min(lens.size.height) * 0.5;
        let (radius, panel_radius, strength) = if self.is_floating() {
            let rest = self.sidebar_lens.rest_radius().min(round);
            let radius = rest + (round - rest) * lift;
            (radius, SIDEBAR_RADIUS, self.sidebar_lens.strength())
        } else {
            (round, FLOATING_BAR_RADIUS, 1.0)
        };
        let panel = self.grown_panel(Rect::new(origin, self.size), mark);
        let bar = (
            panel,
            style::radius_for(panel, panel_radius),
            style::GlassMaterial::regular().tint,
        );
        reaction::paint_lens_body(
            ctx,
            (lens, radius),
            (lift, mark.tone, strength),
            self.mark_color(mark.tone),
            bar,
        );
        let color = reaction::lens_label(primary, mark.tone);
        let is_shown = |item: Rect| {
            item.left() < lens.right()
                && item.right() > lens.left()
                && item.top() < lens.bottom()
                && item.bottom() > lens.top()
        };
        ctx.push_rounded_clip(lens, radius);
        if self.is_floating() {
            // A row is wide. Around its middle both ends would move far, and
            // the icon would come too close to the rim.
            let scale = self.sidebar_lens.scale(mark.lift);
            let middle = lens.center().y;
            for (is_badge, side) in [(false, lens.left()), (true, lens.right())] {
                let mut part = PaintContext::new();
                part.push_clip(self.rows_clip(origin));
                for index in 0..self.labels.len() {
                    let row = self.floating_row(origin, index);
                    if !is_shown(row) {
                        continue;
                    }
                    if is_badge {
                        self.paint_row_badge(&mut part, index, row);
                    } else {
                        self.paint_row_label(&mut part, row, index, color);
                    }
                }
                part.pop_clip();
                ctx.draw_transformed(
                    Affine::scale_rotate(scale, scale, 0.0, Point::new(side, middle)),
                    part.into_display_list(),
                );
            }
        } else {
            let mut labels = PaintContext::new();
            self.paint_bottom_items(&mut labels, origin, color, is_shown);
            let scale = reaction::lens_scale(mark.lift);
            ctx.draw_transformed(
                Affine::scale_rotate(scale, scale, 0.0, lens.center()),
                labels.into_display_list(),
            );
        }
        ctx.pop_clip();
        reaction::paint_lens(ctx, (lens, radius), strength * lift);
    }

    fn paint_bottom_item(
        &self,
        ctx: &mut PaintContext<'_>,
        item: Rect,
        index: usize,
        color: Color,
    ) {
        let label = &self.labels[index];
        let (text_width, _) = graphics::measure_text_sized(label, self.font_size);
        let icon = self
            .icons
            .get(index)
            .copied()
            .flatten()
            .filter(|_| self.shows_icons);
        let text_height = graphics::line_height_sized(self.font_size) as f32;
        let icon_size = self.icon_size as f32;
        let content_height = text_height + if icon.is_some() { icon_size + 4.0 } else { 0.0 };
        let top = item.origin.y + (item.size.height - content_height) * 0.5;
        let icon_origin = Point::new(item.origin.x + (item.size.width - icon_size) * 0.5, top);
        if let Some(icon) = icon {
            crate::views::icon::paint_icon(
                ctx,
                icon_origin,
                icon_size,
                icon,
                self.bar_icon_style(index),
                self.icon_color.unwrap_or(color),
            );
        }
        let text_origin = Point::new(
            item.origin.x + (item.size.width - text_width as f32) * 0.5,
            top + if icon.is_some() { icon_size + 4.0 } else { 0.0 },
        );
        ctx.draw_text(text_origin, label.clone(), color, self.font_size);
        let text = Rect::new(text_origin, Size::new(text_width as f32, text_height));
        self.paint_bar_badge(ctx, index, icon.map(|_| icon_origin), text);
    }

    fn floating_row(&self, origin: Point, index: usize) -> Rect {
        Rect::from_xywh(
            origin.x + SIDEBAR_INSET,
            origin.y + SIDEBAR_INSET + index as f32 * ROW_PITCH,
            (self.size.width - 2.0 * SIDEBAR_INSET).max(0.0),
            ROW_HEIGHT,
        )
    }

    /// Rows are only shown inside the inset panel, in short windows.
    fn rows_clip(&self, origin: Point) -> Rect {
        Rect::from_xywh(
            origin.x + SIDEBAR_INSET,
            origin.y + SIDEBAR_INSET,
            (self.size.width - 2.0 * SIDEBAR_INSET).max(0.0),
            (self.size.height - 2.0 * SIDEBAR_INSET).max(0.0),
        )
    }

    fn paint_floating(&self, ctx: &mut PaintContext<'_>, origin: Point) {
        let palette = ColorPalette::current();
        let bounds = Rect::new(origin, self.size);
        if bounds.size.width <= 0. || bounds.size.height <= 0. {
            return;
        }
        let mark = self.slide.mark();
        let panel = mark.map_or(bounds, |mark| self.grown_panel(bounds, mark));
        // Do not cover the backdrop with an opaque rail before sampling it.
        // Floating navigation uses the same real material as controls/surfaces.
        let mut material = style::GlassMaterial::regular();
        // A neutral structural tint remains visible over a plain white canvas,
        // while retaining real backdrop response and the existing geometry.
        material.tint = palette.text().with_opacity(0.018).blend_over(material.tint);
        style::paint_glass_material(ctx, panel, SIDEBAR_RADIUS, material);
        let content = self.rows_clip(origin);
        let radius = self.sidebar_lens.rest_radius();
        let hover = match self.sidebar_lens {
            SidebarLens::Full => palette.text().with_opacity(0.04),
            SidebarLens::Restrained => palette.menu_hover(),
        };
        let selected = self.selected_index.get();
        // A row that a press came to from another one would not be chosen.
        let is_passed = |index: &usize| {
            !self.has_loose_lens() && self.held_by.is_some() && *index != self.pressed_row
        };
        let hovered =
            (self.hovered_index).filter(|index| !self.slide.is_held() && !is_passed(index));
        let glow = self.row_press.glow();
        let lens = mark.map(|mark| (mark, self.lens_rect(origin, mark)));
        ctx.push_clip(content);
        for index in 0..self.labels.len() {
            let row = self.floating_row(origin, index);
            let rests = index == selected && mark.is_none();
            if rests {
                ctx.fill_rounded_rect(row, radius, self.mark_color(0.0));
            } else if index != selected && hovered == Some(index) {
                ctx.fill_rounded_rect(row, radius, hover);
            }
            if glow > 0.0 && index == self.pressed_row {
                ctx.fill_rounded_rect(row, radius, palette.primary().with_opacity(0.06 * glow));
            }
            if lens.is_none_or(|(_, lens)| !reaction::covers(Span::along(lens), Span::along(row))) {
                let color = if rests {
                    palette.primary()
                } else {
                    palette.text()
                };
                self.paint_row_label(ctx, row, index, color);
                self.paint_row_badge(ctx, index, row);
            }
        }
        ctx.pop_clip();
        // The selected row can be one that a short window does not show.
        if let Some((mark, lens)) = lens
            && lens.center().y < content.bottom()
        {
            self.paint_selection_lens(ctx, origin, mark, lens);
        }
    }

    /// The icon and label of a row in the floating sidebar.
    fn paint_row_label(&self, ctx: &mut PaintContext<'_>, row: Rect, index: usize, color: Color) {
        let mut text_x = row.origin.x + 12.0;
        if self.shows_icons {
            if let Some(icon) = self.icons.get(index).copied().flatten() {
                crate::views::icon::paint_icon(
                    ctx,
                    Point::new(text_x, row.origin.y + 10.0),
                    16.0,
                    icon,
                    self.icon_style,
                    self.icon_color.unwrap_or(color),
                );
            }
            // Reserve the same column even for destinations without an icon.
            text_x += 26.0;
        }
        let (_, text_height) = graphics::measure_text_sized(&self.labels[index], self.font_size);
        ctx.draw_text(
            Point::new(
                text_x,
                row.origin.y + (ROW_HEIGHT - text_height as f32) * 0.5,
            ),
            self.row_label(index, text_x, row),
            color,
            self.font_size,
        );
    }

    fn paint_commands(&self, ctx: &mut PaintContext<'_>, origin: Point) {
        if self.is_glass_bottom_bar() {
            self.paint_glass_bottom_bar(ctx, origin);
            return;
        }
        if self.is_floating() {
            self.paint_floating(ctx, origin);
            return;
        }
        let palette = ColorPalette::current();
        let metrics = style::metrics();
        let width = self.size.width.max(0.0);
        let height = self.size.height.max(0.0);
        ctx.fill_rect(
            Rect::from_xywh(origin.x, origin.y, width, height),
            style::surface_color(&palette, style::SurfaceRole::Structural),
        );

        let selected = self.selected_index.get();
        for index in 0..self.labels.len() {
            let is_bottom_bar = self.presentation == NavigationPresentation::BottomBar;
            let item_width = if is_bottom_bar && !self.labels.is_empty() {
                width / self.labels.len() as f32
            } else {
                width
            };
            let x = if is_bottom_bar {
                index as f32 * item_width
            } else {
                0.0
            };
            let y = if is_bottom_bar {
                0.0
            } else {
                index as f32 * self.item_height
            };
            let item_height = if is_bottom_bar {
                height
            } else {
                self.item_height
            };
            let is_selected = selected == index;
            if self.hovered_index == Some(index) {
                ctx.fill_rect(
                    Rect::from_xywh(origin.x + x, origin.y + y, item_width, item_height),
                    palette.menu_hover(),
                );
            }
            if is_selected {
                // On its way from the item that was selected before.
                let (start, length) = match self.slide.mark() {
                    Some(mark) => {
                        let size = mark.stretched(mark.span.length, 0.0);
                        (mark.span.center - size.width * 0.5, size.width)
                    }
                    None if is_bottom_bar => (x, item_width),
                    None => (y, item_height),
                };
                let indicator = if is_bottom_bar {
                    Rect::from_xywh(
                        origin.x + start,
                        origin.y,
                        length,
                        metrics.navigation_indicator_width,
                    )
                } else {
                    Rect::from_xywh(
                        origin.x,
                        origin.y + start,
                        metrics.navigation_indicator_width,
                        length,
                    )
                };
                ctx.fill_rect(indicator, palette.primary());
            }

            let text_color = if is_selected {
                palette.primary()
            } else {
                palette.text()
            };
            let (text_width, text_height) =
                graphics::measure_text_sized(&self.labels[index], self.font_size);
            let bottom_content = is_bottom_bar.then(|| {
                bottom_bar_content_geometry(
                    Rect::from_xywh(origin.x + x, origin.y + y, item_width, item_height),
                    self.shows_icons && self.icons.get(index).is_some_and(Option::is_some),
                    self.icon_size as f32,
                    self.font_size,
                    text_width as f32,
                )
            });
            let text_x = if let Some(content) = bottom_content {
                content.text_origin.x
            } else if self.shows_icons {
                if let Some(icon) = self.icons.get(index).copied().flatten() {
                    let icon_size = self.icon_size as f32;
                    crate::views::icon::paint_icon(
                        ctx,
                        Point::new(
                            origin.x + self.item_padding + 4.0,
                            origin.y + y + (self.item_height - icon_size) * 0.5,
                        ),
                        icon_size,
                        icon,
                        self.icon_style,
                        self.icon_color.unwrap_or(text_color),
                    );
                    origin.x + self.item_padding + icon_size + 10.0
                } else {
                    origin.x + self.item_padding + 8.0
                }
            } else {
                origin.x + self.item_padding + 8.0
            };
            if is_bottom_bar
                && self.shows_icons
                && let Some(icon) = self.icons.get(index).copied().flatten()
            {
                let icon_size = self.icon_size as f32;
                let icon_origin = bottom_content
                    .and_then(|content| content.icon_origin)
                    .unwrap_or(Point::new(origin.x + x, origin.y + y));
                crate::views::icon::paint_icon(
                    ctx,
                    icon_origin,
                    icon_size,
                    icon,
                    self.bar_icon_style(index),
                    self.icon_color.unwrap_or(text_color),
                );
            }
            let text_y = if let Some(content) = bottom_content {
                content.text_origin.y
            } else {
                origin.y + y + (self.item_height - text_height as f32) * 0.5
            };
            let row = Rect::from_xywh(origin.x + x, origin.y + y, item_width, item_height);
            let label = if is_bottom_bar {
                self.labels[index].clone()
            } else {
                self.row_label(index, text_x, row)
            };
            ctx.draw_text(
                Point::new(text_x, text_y),
                label,
                text_color,
                self.font_size,
            );
            if let Some(content) = bottom_content {
                let size = Size::new(text_width as f32, text_height as f32);
                let text = Rect::new(content.text_origin, size);
                self.paint_bar_badge(ctx, index, content.icon_origin, text);
            } else {
                self.paint_row_badge(ctx, index, row);
            }
        }

        if width > 0.0 && self.presentation == NavigationPresentation::BottomBar {
            ctx.fill_rect(
                Rect::from_xywh(origin.x, origin.y, width, 1.0),
                palette.divider(),
            );
        } else if width > 0.0 {
            ctx.fill_rect(
                Rect::from_xywh(origin.x + width - 1.0, origin.y, 1.0, height),
                palette.divider(),
            );
        }
    }
}

impl ElementRenderObject for NavigationSidebarRenderObject {
    fn reads_backdrop(&self) -> bool {
        self.is_floating() || self.is_glass_bottom_bar()
    }

    fn paint_outsets(&self) -> EdgeInsets {
        let shadow = if self.is_glass_bottom_bar() {
            style::elevation_outsets(style::ElevationRole::Raised)
        } else {
            EdgeInsets::ZERO
        };
        if !self.has_lens() {
            return shadow;
        }
        let Some(mark) = self.slide.mark() else {
            return shadow;
        };
        let lens_shadow = reaction::LENS_SHADOW;
        let shadow = EdgeInsets::new(
            shadow.left.max(lens_shadow.left),
            shadow.top.max(lens_shadow.top),
            shadow.right.max(lens_shadow.right),
            shadow.bottom.max(lens_shadow.bottom),
        );
        let panel = self.grown_panel(Rect::new(Point::ZERO, self.size), mark);
        let lens = self.lens_rect(Point::ZERO, mark);
        // And a pixel for soft edges.
        let beyond = |a: f32, b: f32| a.max(b).max(0.0) + 1.0;
        EdgeInsets::new(
            shadow.left + beyond(-panel.left(), -lens.left()),
            shadow.top + beyond(-panel.top(), -lens.top()),
            shadow.right + beyond(panel.right(), lens.right()) - self.size.width,
            shadow.bottom + beyond(panel.bottom(), lens.bottom()) - self.size.height,
        )
    }

    fn has_visual_animation(&self) -> bool {
        self.slide.is_moving() || self.row_press.is_moving()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let home = self.home();
        // Both have to be told.
        self.slide.advance(elapsed, home) | self.row_press.advance(elapsed)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.stop_motion()
    }

    fn touch_drag_axis(&self, at: Point) -> Option<crate::event::TouchDragAxis> {
        (self.has_loose_lens() && self.index_at_point(at.x, at.y).is_some()).then_some(
            if self.is_glass_bottom_bar() {
                crate::event::TouchDragAxis::Horizontal
            } else {
                crate::event::TouchDragAxis::Vertical
            },
        )
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(constraints.max_width, constraints.max_height);
        let width = libm::ceilf(self.size.width.max(0.0)) as u32;
        let height = libm::ceilf(self.size.height.max(0.0)) as u32;
        let needs_resize = self.buffer.as_ref().is_none_or(|buffer| {
            buffer.logical_width() != width || buffer.logical_height() != height
        });
        if needs_resize {
            self.buffer = Some(Buffer::from_logical_dimensions(width, height));
        }
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        let rect = Rect::new(Point::ZERO, self.size);
        if !rect.contains(point) {
            return false;
        }
        if self.is_floating() || self.is_glass_bottom_bar() {
            let radius = style::radius_for(
                rect,
                if self.is_glass_bottom_bar() {
                    FLOATING_BAR_RADIUS
                } else {
                    SIDEBAR_RADIUS
                },
            );
            let dx = point.x
                - point
                    .x
                    .clamp(radius, (self.size.width - radius).max(radius));
            let dy = point.y
                - point
                    .y
                    .clamp(radius, (self.size.height - radius).max(radius));
            dx * dx + dy * dy <= radius * radius
        } else {
            true
        }
    }

    fn size(&self) -> Size {
        self.size
    }

    fn self_paint_bounds(&self, origin: Point) -> Option<Rect> {
        if self.reads_backdrop() || self.slide.mark().is_some() {
            return None;
        }
        let previous = self.last_painted_hovered_index.get();
        let current = self.hovered_index;
        let (first, last) = match (previous, current) {
            (Some(previous), Some(current)) => (previous.min(current), previous.max(current)),
            (Some(index), None) | (None, Some(index)) => (index, index),
            (None, None) => return Some(Rect::new(origin, self.size)),
        };
        if self.presentation == NavigationPresentation::BottomBar && !self.labels.is_empty() {
            let item_width = self.size.width.max(0.0) / self.labels.len() as f32;
            Some(Rect::from_xywh(
                origin.x + first as f32 * item_width,
                origin.y,
                (last - first + 1) as f32 * item_width,
                self.size.height.max(0.0),
            ))
        } else {
            Some(Rect::from_xywh(
                origin.x,
                origin.y + first as f32 * self.item_height,
                self.size.width.max(0.0),
                (last - first + 1) as f32 * self.item_height,
            ))
        }
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(view) = new_view.as_any().downcast_ref::<NavigationSidebar>() else {
            return UpdateResult::Replaced;
        };
        let selection = view.selected_index.get();
        let policy_changed = self.presentation_policy != view.presentation;
        let changed = self.labels != view.labels
            || self.icons != view.icons
            || self.badges != view.badges
            || self.selection_value != selection
            || self.shows_icons != view.shows_icons
            || self.icon_style != view.icon_style
            || self.icon_color != view.icon_color
            || policy_changed
            || self.sidebar_style != view.sidebar_style
            || self.item_height != style::metrics().navigation_item_height;
        if self.labels != view.labels {
            self.stop_motion();
        } else if self.selection_value != selection
            && self.sidebar_style == view.sidebar_style
            && !policy_changed
            && self.size.width > 0.0
        {
            let (from, to) = (self.selection_value, selection);
            self.slide.start(self.item_span(from), self.item_span(to));
            if self.is_floating() && !self.has_loose_lens() {
                self.slide.lift_on_the_way(self.item_span(to));
            }
        }
        self.labels.clone_from(&view.labels);
        self.icons.clone_from(&view.icons);
        self.badges.clone_from(&view.badges);
        // Actions and bindings must refresh even when no pixels changed.
        self.selection_callbacks
            .clone_from(&view.selection_callbacks);
        self.selected_index = view.selected_index.clone();
        self.selection_value = selection;
        self.shows_icons = view.shows_icons;
        self.icon_style = view.icon_style;
        self.icon_color = view.icon_color;
        // Layout resolves Automatic to Sidebar/BottomBar. Preserve that result
        // across unchanged declarations while continuing to refresh actions.
        if policy_changed {
            self.presentation = view.presentation;
        }
        self.presentation_policy = view.presentation;
        self.sidebar_style = view.sidebar_style;
        self.item_height = style::metrics().navigation_item_height;
        self.hovered_index = self
            .hovered_index
            .filter(|index| *index < self.labels.len());
        if changed {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    fn render(&mut self) {
        if self.reads_backdrop() {
            if let Some(mut buffer) = self.buffer.take() {
                let mut ctx = PaintContext::new();
                self.paint_commands(&mut ctx, Point::ZERO);
                #[allow(deprecated)]
                crate::renderer::CpuPaintRenderer::execute_into_buffer(
                    &mut buffer,
                    Color::CLEAR,
                    &ctx,
                    None,
                );
                self.buffer = Some(buffer);
            }
            self.last_painted_hovered_index.set(self.hovered_index);
            return;
        }
        if let Some(buffer) = self.buffer.as_mut() {
            let palette = ColorPalette::current();
            let metrics = style::metrics();
            let width = buffer.logical_width();
            let height = buffer.logical_height();
            let selected = self.selected_index.get();
            {
                let mut canvas = graphics::Canvas::for_buffer(buffer);
                canvas.fill_rect(
                    0,
                    0,
                    width,
                    height,
                    style::surface_color(&palette, style::SurfaceRole::Structural),
                );
                for index in 0..self.labels.len() {
                    let is_bottom_bar = self.presentation == NavigationPresentation::BottomBar;
                    let item_width = if is_bottom_bar && !self.labels.is_empty() {
                        width as f32 / self.labels.len() as f32
                    } else {
                        width as f32
                    };
                    let item_x = if is_bottom_bar {
                        index as f32 * item_width
                    } else {
                        0.0
                    };
                    let item_y = if is_bottom_bar {
                        0.0
                    } else {
                        index as f32 * self.item_height
                    };
                    let item_height = if is_bottom_bar {
                        height as f32
                    } else {
                        self.item_height
                    };
                    let item_left = libm::floorf(item_x) as i32;
                    let item_top = libm::floorf(item_y) as i32;
                    let item_right = libm::ceilf(item_x + item_width) as i32;
                    let item_bottom = libm::ceilf(item_y + item_height) as i32;
                    let item_pixel_width = (item_right - item_left).max(0) as u32;
                    let item_pixel_height = (item_bottom - item_top).max(0) as u32;
                    if self.hovered_index == Some(index) {
                        canvas.fill_rect(
                            item_left,
                            item_top,
                            item_pixel_width,
                            item_pixel_height,
                            palette.menu_hover(),
                        );
                    }
                    if selected == index {
                        if is_bottom_bar {
                            canvas.fill_rect(
                                item_left,
                                0,
                                item_pixel_width,
                                metrics.navigation_indicator_width as u32,
                                palette.primary(),
                            );
                        } else {
                            canvas.fill_rect(
                                0,
                                item_top,
                                metrics.navigation_indicator_width as u32,
                                item_pixel_height,
                                palette.primary(),
                            );
                        }
                    }
                    let color = if selected == index {
                        palette.primary()
                    } else {
                        palette.text()
                    };
                    let (text_width, text_height) =
                        graphics::measure_text_sized(&self.labels[index], self.font_size);
                    let bottom_content = is_bottom_bar.then(|| {
                        bottom_bar_content_geometry(
                            Rect::from_xywh(item_x, item_y, item_width, item_height),
                            self.shows_icons && self.icons.get(index).copied().flatten().is_some(),
                            self.icon_size as f32,
                            self.font_size,
                            text_width as f32,
                        )
                    });
                    let text_origin = bottom_content.map_or_else(
                        || {
                            Point::new(
                                self.item_padding + 8.0,
                                item_y + (self.item_height - text_height as f32) * 0.5,
                            )
                        },
                        |content| content.text_origin,
                    );
                    canvas.draw_text_sized(
                        libm::roundf(text_origin.x) as i32,
                        libm::roundf(text_origin.y) as i32,
                        self.labels.get(index).map(String::as_str).unwrap_or("Item"),
                        color,
                        self.font_size,
                    );
                }
                if width > 0 && self.presentation == NavigationPresentation::BottomBar {
                    canvas.draw_line(0, 0, width as i32, 0, palette.divider());
                } else if width > 0 {
                    canvas.draw_line(
                        width as i32 - 1,
                        0,
                        width as i32 - 1,
                        height as i32,
                        palette.divider(),
                    );
                }
            }

            if self.presentation == NavigationPresentation::BottomBar
                && self.shows_icons
                && !self.labels.is_empty()
            {
                let scale_milli = buffer.scale_milli();
                let item_width = width as f32 / self.labels.len() as f32;
                let pixel_icon_size =
                    libm::ceilf(self.icon_size as f32 * scale_milli as f32 / 1_000.0) as u16;
                for index in 0..self.labels.len() {
                    let Some(icon) = self.icons.get(index).copied().flatten() else {
                        continue;
                    };
                    let (text_width, _) =
                        graphics::measure_text_sized(&self.labels[index], self.font_size);
                    let content = bottom_bar_content_geometry(
                        Rect::from_xywh(index as f32 * item_width, 0.0, item_width, height as f32),
                        true,
                        self.icon_size as f32,
                        self.font_size,
                        text_width as f32,
                    );
                    let Some(origin) = content.icon_origin else {
                        continue;
                    };
                    let raster =
                        crate::icon::rasterize_icon(icon, pixel_icon_size, self.icon_style);
                    let color = self.icon_color.unwrap_or_else(|| {
                        if selected == index {
                            palette.primary()
                        } else {
                            palette.text()
                        }
                    });
                    buffer.composite_alpha_mask(
                        &raster.mask,
                        raster.width,
                        raster.height,
                        libm::roundf(origin.x * scale_milli as f32 / 1_000.0) as i32,
                        libm::roundf(origin.y * scale_milli as f32 / 1_000.0) as i32,
                        color,
                        None,
                    );
                }
            }
        }
        self.last_painted_hovered_index.set(self.hovered_index);
    }

    fn paint(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        self.paint_commands(ctx, origin);
        self.last_painted_hovered_index.set(self.hovered_index);
        true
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
}

#[cfg(test)]
mod tests {
    #[test]
    fn unchanged_automatic_policy_retains_resolution_but_real_policy_changes_update() {
        use crate::element::UpdateResult;
        let mut view = NavigationSidebar::new(
            vec![String::from("One")],
            vec![None],
            vec![None],
            State::new(crate::state::generate_state_id(), 0),
            false,
            IconStyle::default(),
            None,
            NavigationPresentation::Automatic,
        );
        let mut render = NavigationSidebarRenderObject::from_view(&view);
        render.set_presentation(NavigationPresentation::BottomBar);
        assert!(matches!(render.update(&view), UpdateResult::NoChange));
        assert_eq!(render.presentation, NavigationPresentation::BottomBar);
        // Resize-driven resolution remains authoritative with the same policy.
        render.set_presentation(NavigationPresentation::Sidebar);
        assert!(matches!(render.update(&view), UpdateResult::NoChange));
        assert_eq!(render.presentation, NavigationPresentation::Sidebar);
        view.presentation = NavigationPresentation::BottomBar;
        assert!(matches!(render.update(&view), UpdateResult::Updated));
        assert_eq!(render.presentation, NavigationPresentation::BottomBar);
        view.presentation = NavigationPresentation::Automatic;
        assert!(matches!(render.update(&view), UpdateResult::Updated));
        render.set_presentation(NavigationPresentation::BottomBar);
        assert!(matches!(render.update(&view), UpdateResult::NoChange));
        assert_eq!(render.presentation, NavigationPresentation::BottomBar);
    }
    #[test]
    fn unchanged_sidebar_refreshes_actions_without_paint_but_selection_still_invalidates() {
        use crate::element::UpdateResult;
        use alloc::rc::Rc;
        use core::cell::Cell;
        let selected = State::new(crate::state::generate_state_id(), 0);
        let mut view = NavigationSidebar::new(
            vec![String::from("One"), String::from("Two")],
            vec![None, None],
            vec![None, None],
            selected.clone(),
            false,
            IconStyle::default(),
            None,
            NavigationPresentation::Sidebar,
        );
        let mut render = NavigationSidebarRenderObject::from_view(&view);
        let calls = Rc::new(Cell::new(0));
        let updated = calls.clone();
        view.selection_callbacks[0] = Some(Rc::new(move || updated.set(updated.get() + 1)));
        assert!(matches!(render.update(&view), UpdateResult::NoChange));
        render.selection_callback(0).unwrap()();
        assert_eq!(calls.get(), 1);
        selected.set(1);
        assert!(matches!(render.update(&view), UpdateResult::Updated));
        view.labels[0] = String::from("Changed label");
        assert!(matches!(render.update(&view), UpdateResult::Updated));
    }
    use super::{
        Holder, NavigationPresentation, NavigationSidebar, NavigationSidebarRenderObject,
        NavigationViewRenderObject, bottom_bar_content_geometry, bottom_bar_height,
    };
    use crate::color::Color;
    use crate::element::{ElementRenderObject, LayoutConstraints};
    use crate::geometry::Point;
    use crate::geometry::{EdgeInsets, Rect, Size};
    use crate::icon::{Icon, IconStyle};
    use crate::renderer::PaintContext;
    use crate::state::State;
    use alloc::string::String;
    use alloc::vec;

    #[test]
    fn bottom_bar_height_stays_stable_across_posture_changes() {
        let pointer_height = {
            let _guard = crate::input_environment::install_test_input_environment(
                crate::InputEnvironment::desktop(),
            );
            bottom_bar_height(crate::views::style::metrics().navigation_item_height)
        };
        let touch_height = {
            let _guard = crate::input_environment::install_test_input_environment(
                crate::InputEnvironment::new(1, Some(true), None, true, false, false, false),
            );
            bottom_bar_height(crate::views::style::metrics().navigation_item_height)
        };

        assert_eq!(pointer_height, 52.0);
        assert_eq!(touch_height, pointer_height);
    }

    #[test]
    fn bottom_bar_content_geometry_centralizes_icon_and_text_alignment() {
        let geometry = bottom_bar_content_geometry(
            Rect::from_xywh(100.0, 20.0, 80.0, 64.0),
            true,
            16.0,
            14.0,
            28.0,
        );
        assert_eq!(
            geometry.icon_origin,
            Some(crate::geometry::Point::new(132.0, 28.0))
        );
        assert_eq!(geometry.text_origin.x, 126.0);
        // The baseline reservation follows the actual face, including fonts
        // whose line height is much larger than 1.2 em.
        assert_eq!(
            geometry.text_origin.y + crate::graphics::line_height_sized(14.0) as f32,
            79.0,
        );
    }

    #[test]
    fn legacy_constructor_preserves_fixed_sidebar_presentation() {
        let render_object = NavigationViewRenderObject::new(200.0, 0.0);
        assert_eq!(render_object.presentation, NavigationPresentation::Sidebar);
    }

    #[test]
    fn bottom_bar_hit_testing_uses_horizontal_destination_cells() {
        let view = NavigationSidebar::new(
            vec![
                String::from("One"),
                String::from("Two"),
                String::from("Three"),
            ],
            vec![None, None, None],
            vec![None, None, None],
            State::new(crate::state::generate_state_id(), 0),
            false,
            IconStyle::default(),
            None,
            NavigationPresentation::BottomBar,
        );
        let mut render_object = NavigationSidebarRenderObject::from_view(&view);
        let bottom_height =
            bottom_bar_height(crate::views::style::metrics().navigation_item_height);
        render_object.layout(LayoutConstraints::tight(300.0, bottom_height));

        assert_eq!(render_object.index_at_point(10.0, 30.0), Some(0));
        assert_eq!(render_object.index_at_point(150.0, 30.0), Some(1));
        assert_eq!(render_object.index_at_point(299.0, 30.0), Some(2));
        assert_eq!(render_object.index_at_point(300.0, 30.0), None);
        assert_eq!(render_object.index_at_point(10.0, bottom_height), None);
    }

    #[test]
    #[allow(deprecated)]
    fn legacy_bottom_bar_buffer_renders_configured_icon() {
        let build = |shows_icons| {
            NavigationSidebar::new(
                vec![String::new()],
                vec![Some(Icon::Home)],
                vec![None],
                State::new(crate::state::generate_state_id(), 99),
                shows_icons,
                IconStyle::default(),
                Some(Color::rgb(1.0, 0.0, 0.0)),
                NavigationPresentation::BottomBar,
            )
        };
        let bottom_height =
            bottom_bar_height(crate::views::style::metrics().navigation_item_height);
        let mut without_icon = NavigationSidebarRenderObject::from_view(&build(false));
        without_icon.layout(LayoutConstraints::tight(100.0, bottom_height));
        without_icon.render();
        let mut with_icon = NavigationSidebarRenderObject::from_view(&build(true));
        with_icon.layout(LayoutConstraints::tight(100.0, bottom_height));
        with_icon.render();

        assert_ne!(
            without_icon.get_buffer().expect("legacy buffer").data(),
            with_icon
                .get_buffer()
                .expect("legacy buffer with icon")
                .data()
        );
    }

    fn floating_sidebar() -> NavigationSidebar {
        NavigationSidebar::new(
            vec![String::from("One"), String::from("Two")],
            vec![Some(Icon::Home), None],
            vec![None, None],
            State::new(crate::state::generate_state_id(), 0),
            true,
            IconStyle::default(),
            None,
            NavigationPresentation::Sidebar,
        )
        .sidebar_style(super::NavigationSidebarStyle::Floating)
    }

    #[test]
    fn floating_navigation_overlays_scroll_content_and_clears_inset_on_resize() {
        use crate::element::Element;
        use crate::view::View;
        use crate::views::scroll::ScrollViewRenderObject;
        use crate::views::{ScrollView, Text};
        let scroll = ScrollView::new(Text::new("last row"))
            .vertical()
            .content_size(400.0, 1200.0)
            .content_bottom_inset(10.0)
            .scroll_to_index(Some(59), 20.0);
        let mut children = vec![scroll.create_element(), floating_sidebar().create_element()];
        let mut render = super::NavigationViewRenderObject::new_with_presentation(
            200.0,
            0.0,
            NavigationPresentation::BottomBar,
        );
        render.layout_with_children(LayoutConstraints::tight(400.0, 600.0), &mut children);
        let scroll_render = |e: &dyn Element| {
            e.render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<ScrollViewRenderObject<Text>>()
                .map(|r| (r.viewport_size(), r.content_size(), r.offset()))
        };
        let (viewport, content, offset) = scroll_render(children[0].as_ref()).unwrap();
        assert_eq!(
            viewport.height, 600.0,
            "content paints all the way behind chrome"
        );
        assert_eq!(content.height, 1290.0);
        assert_eq!(
            offset.1, 690.0,
            "last row clears the floating bar and authored inset"
        );
        assert_eq!(children[1].position().y, 536.0);
        let nav = children[1].render_object().unwrap();
        assert!(
            !nav.hit_test(Point::new(1.0, 1.0)),
            "outer margin passes through"
        );
        assert!(nav.hit_test(Point::new(100.0, 36.0)));
        render.update_configuration(
            200.0,
            0.0,
            NavigationPresentation::Sidebar,
            Size::new(320.0, 240.0),
        );
        render.layout_with_children(LayoutConstraints::tight(900.0, 600.0), &mut children);
        let (viewport, content, offset) = scroll_render(children[0].as_ref()).unwrap();
        assert_eq!(viewport, Size::new(900.0, 600.0));
        assert_eq!(content.height, 1226.0);
        assert_eq!(offset.1, 626.0);
    }

    #[test]
    fn floating_sidebar_uses_real_backdrop_before_crisp_selection_and_labels() {
        let mut render = NavigationSidebarRenderObject::from_view(&floating_sidebar());
        render.layout(LayoutConstraints::tight(200.0, 200.0));
        assert!(render.reads_backdrop());
        let mut ctx = PaintContext::new();
        render.paint(&mut ctx, Point::ZERO);
        assert!(
            matches!(ctx.commands().first(), Some(crate::renderer::PaintCommand::BackdropFilterRoundedRect {
            rect, corner_radius, blur_radius, ..
        }) if *rect == Rect::from_xywh(0.0, 0.0, 200.0, 200.0)
            && *corner_radius == 16.0 && *blur_radius > 0.0 && *blur_radius < 18.0)
        );
        assert!(
            !ctx.commands().iter().any(|command| matches!(
                command,
                crate::renderer::PaintCommand::FillPath { .. }
                    | crate::renderer::PaintCommand::StrokePath { .. }
                    | crate::renderer::PaintCommand::StrokeRoundedRect { .. }
                    | crate::renderer::PaintCommand::FillVerticalGradientRoundedRect { .. }
            )),
            "no opaque underlay, bevel or fixed decorative border"
        );
        render.set_presentation(NavigationPresentation::BottomBar);
        assert!(
            render.reads_backdrop(),
            "floating navigation keeps its glass material in portrait"
        );
        render.set_presentation(NavigationPresentation::Sidebar);
        let plain = floating_sidebar().sidebar_style(super::NavigationSidebarStyle::Simple);
        render.update(&plain);
        assert!(!render.reads_backdrop(), "Simple sidebar remains unchanged");
    }

    #[test]
    fn floating_sidebar_keeps_a_structural_surface_on_white() {
        let mut render = NavigationSidebarRenderObject::from_view(&floating_sidebar());
        render.layout(LayoutConstraints::tight(200.0, 200.0));
        let mut ctx = PaintContext::new();
        render.paint(&mut ctx, Point::ZERO);
        let mut renderer =
            crate::renderer::CpuPaintRenderer::new(Size::new(200.0, 200.0), 1000, Color::WHITE);
        renderer.execute(&ctx);
        let outside = renderer.buffer().get_pixel(0, 160).unwrap();
        let inside = renderer.buffer().get_pixel(100, 160).unwrap();
        assert_ne!(inside, outside, "panel must not disappear on a white page");
        let red = (inside >> 16) & 255;
        assert!(
            (248..=253).contains(&red),
            "lighter structural tint stays visible without a heavy gray face"
        );
    }

    #[test]
    fn floating_sidebar_samples_changes_underneath_the_panel() {
        let mut render = NavigationSidebarRenderObject::from_view(&floating_sidebar());
        render.layout(LayoutConstraints::tight(200.0, 200.0));
        let sample = |color| {
            let mut ctx = PaintContext::new();
            ctx.fill_rect(Rect::from_xywh(0.0, 0.0, 200.0, 200.0), color);
            render.paint(&mut ctx, Point::ZERO);
            let mut renderer =
                crate::renderer::CpuPaintRenderer::new(Size::new(200.0, 200.0), 1000, Color::WHITE);
            renderer.execute(&ctx);
            renderer.buffer().get_pixel(100, 160).unwrap()
        };
        assert_ne!(
            sample(Color::rgb(80, 130, 180)),
            sample(Color::rgb(180, 100, 80)),
            "floating material must show the current backdrop, not an opaque cached rail"
        );
    }

    #[test]
    fn floating_bottom_bar_uses_one_inset_material_without_an_indicator() {
        use crate::renderer::PaintCommand;
        let mut render = NavigationSidebarRenderObject::from_view(&floating_sidebar());
        render.set_presentation(NavigationPresentation::BottomBar);
        assert_eq!(render.preferred_bottom_bar_height(), 56.0);
        render.layout(LayoutConstraints::tight(
            390.0,
            render.preferred_bottom_bar_height(),
        ));
        assert!(render.reads_backdrop());
        assert_eq!(render.index_at_point(1.0, 1.0), None);
        assert_eq!(render.index_at_point(389.0, 71.0), None);
        assert_eq!(
            render.index_at_point(1.0, 9.0),
            None,
            "rounded corner is empty"
        );
        assert_eq!(render.index_at_point(100.0, 36.0), Some(0));
        assert_eq!(render.index_at_point(300.0, 36.0), Some(1));
        let mut ctx = PaintContext::new();
        render.paint(&mut ctx, Point::ZERO);
        let glass: Vec<_> = ctx
            .commands()
            .iter()
            .filter_map(|command| match command {
                PaintCommand::BackdropFilterRoundedRect {
                    rect,
                    corner_radius,
                    blur_radius,
                    tint,
                    ..
                } => Some((*rect, *corner_radius, *blur_radius, *tint)),
                _ => None,
            })
            .collect();
        assert_eq!(glass.len(), 1, "selection must not re-filter the glass");
        assert_eq!(glass[0].0, Rect::from_xywh(0.0, 0.0, 390.0, 56.0));
        assert_eq!(glass[0].1, 28.0);
        assert!(
            !ctx.commands()
                .iter()
                .any(|command| matches!(command, PaintCommand::FillPath { .. })),
            "floating navigation has no edge indicator"
        );
        assert!(
            glass
                .iter()
                .all(|entry| entry.2 > 0.0 && entry.2 < 18.0 && entry.3.a < 1.0)
        );
        assert!(matches!(
            ctx.commands().first(),
            Some(PaintCommand::DrawRoundedRectShadow { .. })
        ));
        assert_ne!(render.paint_outsets(), EdgeInsets::ZERO);
        assert!(!ctx.commands().iter().any(|command| matches!(
            command,
            PaintCommand::FillVerticalGradientRoundedRect { .. }
                | PaintCommand::StrokeRoundedRect { .. }
        )));
        let sample = |background| {
            let mut ctx = PaintContext::new();
            ctx.fill_rect(Rect::from_xywh(0.0, 0.0, 390.0, 72.0), background);
            render.paint(&mut ctx, Point::ZERO);
            let mut cpu =
                crate::renderer::CpuPaintRenderer::new(Size::new(390.0, 72.0), 1000, Color::WHITE);
            cpu.execute(&ctx);
            cpu.buffer().get_pixel(300, 42).unwrap()
        };
        assert_ne!(
            sample(Color::rgb(80, 130, 180)),
            sample(Color::rgb(180, 100, 80))
        );
        let simple = floating_sidebar().sidebar_style(super::NavigationSidebarStyle::Simple);
        render.update(&simple);
        render.set_presentation(NavigationPresentation::BottomBar);
        assert!(
            !render.reads_backdrop(),
            "Simple navigation remains unchanged"
        );
    }

    #[test]
    fn a_held_lens_outlives_new_labels_and_updates_without_animation() {
        for holder in [Holder::Mouse, Holder::Touch(5)] {
            for has_new_labels in [false, true] {
                let mut view = floating_sidebar();
                let mut render = NavigationSidebarRenderObject::from_view(&view);
                render.set_presentation(NavigationPresentation::BottomBar);
                let height = render.preferred_bottom_bar_height();
                render.layout(LayoutConstraints::tight(390.0, height));
                render.press(Point::new(100.0, 30.0), holder);
                if has_new_labels {
                    view.labels[0].push_str(" (3)");
                    render.update(&view);
                } else {
                    render.finish_visual_animation();
                }
                render.drag(Point::new(300.0, 30.0), holder);
                assert!(render.slide.is_held(), "{holder:?}: it is picked up again");
                // Beside the bar only what holds it can choose.
                let beside = Point::new(300.0, -40.0);
                assert_eq!(render.drop_lens(beside, holder), Some(1), "{holder:?}");
                assert!(!render.slide.is_held());

                render.press(Point::new(100.0, 30.0), holder);
                render.set_presentation(NavigationPresentation::Sidebar);
                assert_eq!(render.held_by, None, "another shape is not held");
            }
        }
    }

    #[test]
    fn floating_sidebar_hit_regions_match_inset_rows_and_exclude_gaps() {
        let mut render = NavigationSidebarRenderObject::from_view(&floating_sidebar());
        render.layout(LayoutConstraints::tight(200.0, 500.0));
        assert_eq!(render.index_at_point(28.0, 20.0), Some(0));
        assert_eq!(render.index_at_point(28.0, 56.0), Some(1));
        assert_eq!(render.index_at_point(7.0, 20.0), None);
        assert_eq!(render.index_at_point(28.0, 7.0), None);
        assert_eq!(render.index_at_point(28.0, 46.0), None);
        assert_eq!(render.index_at_point(193.0, 20.0), None);
        render.set_presentation(NavigationPresentation::BottomBar);
        render.layout(LayoutConstraints::tight(200.0, 52.0));
        assert!(!render.is_floating());
        assert_eq!(render.index_at_point(0.0, 0.0), None);
        assert_eq!(render.index_at_point(50.0, 26.0), Some(0));
        assert_eq!(render.index_at_point(150.0, 26.0), Some(1));
    }

    #[test]
    #[allow(deprecated)]
    fn floating_sidebar_buffer_matches_retained_paint_and_accepts_style_updates() {
        let view = floating_sidebar();
        let mut render = NavigationSidebarRenderObject::from_view(&view);
        render.layout(LayoutConstraints::tight(200.0, 200.0));
        // Other tests change the process-wide UI scale. Fix both targets to
        // the same explicit scale instead of sampling that global twice.
        render.buffer = Some(crate::buffer::Buffer::from_logical_dimensions_with_scale(
            200, 200, 1000,
        ));
        render.render();
        let mut expected =
            crate::buffer::Buffer::from_logical_dimensions_with_scale(200, 200, 1000);
        let mut ctx = crate::renderer::PaintContext::new();
        render.paint(&mut ctx, crate::geometry::Point::ZERO);
        crate::renderer::CpuPaintRenderer::execute_into_buffer(
            &mut expected,
            Color::CLEAR,
            &ctx,
            None,
        );
        let actual = render.get_buffer().unwrap();
        assert_eq!(
            (actual.width(), actual.height()),
            (expected.width(), expected.height())
        );
        assert!(
            actual.data() == expected.data(),
            "floating sidebar CPU and retained pixels differ"
        );
        let plain = view.sidebar_style(super::NavigationSidebarStyle::Simple);
        render.update(&plain);
        assert!(!render.is_floating());
        assert_eq!(render.index_at_point(1.0, 1.0), Some(0));
    }

    #[test]
    fn sidebar_hit_testing_uses_vertical_destination_rows() {
        let view = NavigationSidebar::new(
            vec![String::from("One"), String::from("Two")],
            vec![None, None],
            vec![None, None],
            State::new(crate::state::generate_state_id(), 0),
            false,
            IconStyle::default(),
            None,
            NavigationPresentation::Sidebar,
        );
        let mut render_object = NavigationSidebarRenderObject::from_view(&view);
        render_object.layout(LayoutConstraints::tight(200.0, 500.0));

        assert_eq!(render_object.index_at_point(20.0, 10.0), Some(0));
        assert_eq!(
            render_object.index_at_point(20.0, render_object.item_height + 1.0),
            Some(1)
        );
        assert_eq!(
            render_object.index_at_point(20.0, render_object.item_height * 2.0),
            None
        );
        assert_eq!(render_object.index_at_point(-1.0, 10.0), None);
    }

    #[test]
    fn floating_bar_shares_bottom_air_with_system_insets_without_hiding_last_row() {
        use crate::view::View;
        use crate::views::{Rectangle, ScrollView};
        // Browser chrome can leave no bottom reservation; standalone and
        // rotated viewports can report different bottom and side reservations.
        // These are synthetic layout inputs, not device-model constants.
        for (size, insets) in [
            (Size::new(390., 664.), EdgeInsets::ZERO),
            (Size::new(390., 664.), EdgeInsets::only_bottom(4.)),
            (Size::new(390., 844.), EdgeInsets::new(0., 47., 0., 34.)),
            (Size::new(844., 390.), EdgeInsets::new(47., 0., 47., 21.)),
        ] {
            let scroll = ScrollView::new(Rectangle::new())
                .vertical()
                .content_size(0., 1200.)
                .scroll_to_index(Some(59), 20.);
            let mut children = vec![scroll.create_element(), floating_sidebar().create_element()];
            let mut render = NavigationViewRenderObject::new_with_presentation(
                200.,
                0.,
                NavigationPresentation::BottomBar,
            );
            render.set_safe_area_insets(insets);
            render.layout_with_children(
                LayoutConstraints::tight(size.width, size.height),
                &mut children,
            );
            assert_eq!(children[0].bounds(), Rect::new(Point::ZERO, size));
            let bar = children[1]
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<NavigationSidebarRenderObject>()
                .unwrap();
            let panel = bar.glass_bottom_panel(children[1].position());
            assert_eq!(panel.bottom(), size.height - insets.bottom.max(8.));
            assert!(panel.left() >= insets.left);
            assert!(panel.right() <= size.width - insets.right);
            assert_eq!(
                children[0].children()[0].bounds().bottom(),
                panel.top() - 8.,
                "last row retains only the upper floating margin"
            );
            for index in 0..bar.labels.len() {
                let item = bar.glass_bottom_item(children[1].position(), index);
                assert!(item.bottom() <= size.height - insets.bottom);
            }
        }
    }

    #[test]
    fn opted_in_bottom_overlap_moves_the_whole_bar_and_keeps_last_row_clear() {
        use crate::view::View;
        use crate::views::{Rectangle, ScrollView};
        for (size, insets, expected_gap) in [
            (Size::new(390., 844.), EdgeInsets::only_bottom(34.), 22.),
            (Size::new(390., 844.), EdgeInsets::only_bottom(21.), 20.),
            (Size::new(390., 844.), EdgeInsets::only_bottom(16.), 16.),
            (Size::new(390., 844.), EdgeInsets::ZERO, 8.),
            (Size::new(390., 844.), EdgeInsets::only_bottom(65.), 53.),
            (
                Size::new(844., 390.),
                EdgeInsets::new(47., 0., 47., 21.),
                21.,
            ),
        ] {
            let mut children = vec![
                ScrollView::new(Rectangle::new())
                    .vertical()
                    .content_size(0., 1200.)
                    .scroll_to_index(Some(59), 20.)
                    .create_element(),
                floating_sidebar().create_element(),
            ];
            let mut render = NavigationViewRenderObject::new_with_presentation(
                200.,
                0.,
                NavigationPresentation::BottomBar,
            );
            render.set_safe_area_insets(insets);
            render.set_floating_bar_bottom_overlap(12.);
            render.layout_with_children(
                LayoutConstraints::tight(size.width, size.height),
                &mut children,
            );
            let bar = children[1]
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<NavigationSidebarRenderObject>()
                .unwrap();
            let panel = bar.glass_bottom_panel(children[1].position());
            assert_eq!(panel.bottom(), size.height - expected_gap);
            assert_eq!(panel.size.height, 56., "capsule must not grow or shrink");
            assert_eq!(children[0].bounds(), Rect::new(Point::ZERO, size));
            assert_eq!(
                children[0].children()[0].bounds().bottom(),
                panel.top() - 8.
            );
            for index in 0..bar.labels.len() {
                let cell = bar.glass_bottom_item(Point::ZERO, index);
                assert_eq!(
                    bar.index_at_point(
                        cell.left() + cell.size.width / 2.,
                        cell.top() + cell.size.height / 2.
                    ),
                    Some(index)
                );
                assert_eq!(
                    bar.index_at_point(cell.left() + cell.size.width / 2., cell.bottom() - 1.),
                    Some(index)
                );
            }
            assert_eq!(
                bar.index_at_point(size.width / 2., bar.size.height + 1.),
                None,
                "bottom air must not become a navigation target"
            );
            // Removing the opt-in during reconciliation restores the original
            // placement without changing the bar's geometry or leaving padding.
            render.set_floating_bar_bottom_overlap(0.);
            render.layout_with_children(
                LayoutConstraints::tight(size.width, size.height),
                &mut children,
            );
            let bar = children[1]
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<NavigationSidebarRenderObject>()
                .unwrap();
            assert_eq!(
                bar.glass_bottom_panel(children[1].position()).bottom(),
                size.height - insets.bottom.max(8.)
            );
        }
    }

    #[test]
    fn safe_area_keeps_floating_chrome_safe_while_scrollport_remains_full_height() {
        use crate::view::View;
        use crate::views::scroll::ScrollViewRenderObject;
        use crate::views::{Rectangle, ScrollView};
        let scroll = ScrollView::new(Rectangle::new())
            .vertical()
            .content_size(0.0, 1200.0)
            .scroll_to_index(Some(59), 20.0);
        let mut children = vec![scroll.create_element(), floating_sidebar().create_element()];
        let mut render = NavigationViewRenderObject::new_with_presentation(
            200.,
            0.,
            NavigationPresentation::BottomBar,
        );
        render.set_safe_area_insets(EdgeInsets::new(13., 47., 17., 29.));
        render.layout_with_children(LayoutConstraints::tight(400., 800.), &mut children);
        assert_eq!(children[0].bounds(), Rect::from_xywh(0., 0., 400., 800.));
        assert_eq!(children[1].bounds().left(), 21.);
        assert_eq!(children[1].bounds().right(), 375.);
        assert_eq!(children[1].bounds().bottom(), 771.);
        assert_eq!(
            children[0].children()[0].bounds().bottom(),
            children[1].bounds().top() - 8.,
            "selected final row can stop above floating bar"
        );
        let bar_height = children[1].bounds().size.height;
        let scroll = children[0]
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<ScrollViewRenderObject<Rectangle>>()
            .unwrap();
        assert_eq!(
            scroll.content_size().height,
            1200. + 47. + 8. + 29. + bar_height + 8.
        );
        render.update_configuration(
            200.,
            0.,
            NavigationPresentation::Sidebar,
            Size::new(320., 0.),
        );
        render.layout_with_children(LayoutConstraints::tight(800., 400.), &mut children);
        assert_eq!(children[0].bounds(), Rect::from_xywh(0., 0., 800., 400.));
        assert_eq!(children[1].bounds(), Rect::from_xywh(21., 55., 200., 308.));
        let scroll = children[0]
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<ScrollViewRenderObject<Rectangle>>()
            .unwrap();
        assert_eq!(
            scroll.content_size().height,
            1292.,
            "old navigation overlay reservation is removed"
        );
    }

    #[test]
    fn static_navigation_content_remains_inside_safe_area() {
        use crate::view::{View, ViewExt};
        use crate::views::Rectangle;
        let content = Rectangle::new().safe_area_padding(crate::geometry::SafeAreaEdges::ALL);
        let mut children = vec![
            content.create_element(),
            floating_sidebar().create_element(),
        ];
        let mut render = NavigationViewRenderObject::new_with_presentation(
            200.,
            0.,
            NavigationPresentation::BottomBar,
        );
        render.set_safe_area_insets(EdgeInsets::new(13., 47., 17., 29.));
        render.layout_with_children(LayoutConstraints::tight(400., 800.), &mut children);
        assert_eq!(children[0].bounds(), Rect::from_xywh(0., 0., 400., 800.));
        let fixed = &children[0].children()[0];
        assert_eq!(fixed.bounds().left(), 21.);
        assert_eq!(fixed.bounds().top(), 55.);
        assert_eq!(fixed.bounds().right(), 375.);
        assert_eq!(fixed.bounds().bottom(), children[1].bounds().top() - 8.);
    }
}
