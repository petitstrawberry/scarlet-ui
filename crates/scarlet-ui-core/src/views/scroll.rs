//! ScrollView - clipped viewport for larger child content.
//!
//! `ScrollView` keeps its scroll offset in the render object. The child remains
//! a normal View subtree, so controls inside the scrolled content keep their own
//! elements, hit testing, and event behavior.

use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
    AccessibilityRole, AccessibilityScroll,
};
use crate::color::{AdaptiveColor, Color, ColorPalette};
use crate::element::{Element, LayoutConstraints, RenderElement, RenderObject, ScrollOffsetUpdate};
use crate::environment::{EnvironmentKey, EnvironmentView};
use crate::event::{
    Event, KeyCode, KeyEvent, MouseEvent, Phase, ScrollSource, TouchChange, TouchPhase,
    WHEEL_DIRECTION_DISTANCE, WHEEL_LINE, WheelPhase,
};
use crate::geometry::{Point, Rect, Size};
use crate::pipeline::layers::{LayerClip, LayerPrimitive, LayerPrimitiveKind};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State, StateId};
use crate::system_preferences::ReduceMotion;
use crate::view::View;
use crate::views::modifiers::RepaintBoundary;
use crate::views::refresh::Scrolled;
use crate::views::section_headers::{HeaderLayer, HeaderPlace, HeadersOfList, SectionHeaders};
use crate::views::style;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};
use core::marker::PhantomData;
use core::time::Duration;
use scarlet_scroll_motion::WheelGlide;

const DEFAULT_AXIS_LOCK_RATIO: f32 = 1.35;
const DEFAULT_AXIS_LOCK_MIN_DELTA: f32 = 2.0;
const DEFAULT_EXCLUSIVE_AXIS_LOCK_RATIO: f32 = 4.0;
/// None, as a slow gesture on a touchpad moves by parts of a pixel at a time.
const DEFAULT_EXCLUSIVE_AXIS_LOCK_MIN_DELTA: f32 = 0.0;
/// Every device says how far to move, and content moves by just that unless a view
/// chose otherwise.
const DEFAULT_WHEEL_SENSITIVITY: f32 = 1.0;
const AUTO_REPAINT_BOUNDARY_MAX_PIXELS: u64 = 8_000_000;

/// Scrollable axes for [`ScrollView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAxis {
    /// Scroll horizontally.
    Horizontal,
    /// Scroll vertically.
    Vertical,
    /// Scroll horizontally and vertically.
    Both,
}

impl ScrollAxis {
    fn allows_x(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }

    fn allows_y(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SelectionScrollTarget {
    axis: ScrollAxis,
    identity: usize,
    /// The item, among some of the same height, or `None` for a range.
    index: Option<usize>,
    item_extent: f32,
    offset: f32,
}

// A virtualized child can resolve its selected item's bounds after viewport sizing.
type SelectionRangeResolver = Rc<dyn Fn(Size) -> Option<(usize, f32, f32)>>;

fn resolved_selection_range(
    resolver: &SelectionRangeResolver,
    size: Size,
) -> Option<SelectionScrollTarget> {
    let (identity, start, end) = resolver(size)?;
    (start.is_finite() && end.is_finite() && start >= 0.0 && end > start).then_some(
        SelectionScrollTarget {
            axis: ScrollAxis::Vertical,
            identity,
            index: None,
            offset: start,
            item_extent: end - start,
        },
    )
}

/// Wheel direction for a scroll axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollWheelDirection {
    /// Use the normalized platform direction.
    Normal,
    /// Reverse the normalized platform direction.
    Inverted,
}

impl ScrollWheelDirection {
    fn multiplier(self) -> f32 {
        match self {
            Self::Normal => 1.0,
            Self::Inverted => -1.0,
        }
    }
}

/// Visibility policy for [`ScrollView`] scrollbars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScrollbarVisibility {
    /// Use the platform-style policy.
    ///
    /// Currently this behaves like [`ScrollbarVisibility::WhileScrolling`].
    Automatic,
    /// Show scrollbars whenever the corresponding axis can scroll.
    Always,
    /// Show scrollbars only while a wheel or trackpad gesture is active.
    WhileScrolling,
    /// Never show scrollbars.
    Never,
}

impl Default for ScrollbarVisibility {
    fn default() -> Self {
        Self::Automatic
    }
}

/// Scrollable viewport for a child view.
///
/// Unmodified Page Up/Down and Home/End scroll this viewport when the focused
/// descendant does not consume the key. Editors and value controls retain their
/// own navigation. At an edge, an unconsumed key can scroll an outer viewport.
#[derive(Clone)]
pub struct ScrollView<V: View> {
    content_safe_area_edges: crate::geometry::SafeAreaEdges,
    inner: V,
    axes: ScrollAxis,
    content_size: Option<Size>,
    content_bottom_inset: f32,
    wheel_scale: f32,
    horizontal_wheel_direction: ScrollWheelDirection,
    vertical_wheel_direction: ScrollWheelDirection,
    axis_lock_ratio: f32,
    axis_lock_min_delta: f32,
    exclusive_axis_lock_ratio: f32,
    exclusive_axis_lock_min_delta: f32,
    scrollbar_visibility: ScrollbarVisibility,
    scrollbar_color: Option<AdaptiveColor>,
    /// Told how far the content is scrolled down.
    scrolled: Option<Scrolled>,
    selection_index_state: Option<State<Option<usize>>>,
    /// A list with movable items, whose selection goes along with them.
    movable_items: Option<StateId>,
    selection_range_state: Option<State<Option<(f32, f32)>>>,
    selection_item_extent: Option<f32>,
    selection_target: Option<SelectionScrollTarget>,
    selection_range_resolver: Option<SelectionRangeResolver>,
    /// The offset bound to an application's state, if any.
    offset_state: Option<State<Point>>,
    /// Where section headers stay in view. Each mounted view has its own.
    header_place: RefCell<Option<Rc<HeaderPlace>>>,
    headers_of_list: Option<HeadersOfList>,
}

impl<V: View> ScrollView<V> {
    /// Create a new scroll view for `inner`.
    ///
    /// # Arguments
    ///
    /// * `inner` - Child view rendered inside the scrollable content area.
    ///
    /// # Returns
    ///
    /// A vertically scrollable `ScrollView`.
    pub fn new(inner: V) -> Self {
        Self {
            content_safe_area_edges: crate::geometry::SafeAreaEdges::ALL,
            inner,
            axes: ScrollAxis::Vertical,
            content_size: None,
            content_bottom_inset: 0.0,
            wheel_scale: DEFAULT_WHEEL_SENSITIVITY,
            horizontal_wheel_direction: ScrollWheelDirection::Normal,
            vertical_wheel_direction: ScrollWheelDirection::Normal,
            axis_lock_ratio: DEFAULT_AXIS_LOCK_RATIO,
            axis_lock_min_delta: DEFAULT_AXIS_LOCK_MIN_DELTA,
            exclusive_axis_lock_ratio: DEFAULT_EXCLUSIVE_AXIS_LOCK_RATIO,
            exclusive_axis_lock_min_delta: DEFAULT_EXCLUSIVE_AXIS_LOCK_MIN_DELTA,
            scrollbar_visibility: ScrollbarVisibility::default(),
            scrollbar_color: None,
            scrolled: None,
            selection_index_state: None,
            movable_items: None,
            selection_range_state: None,
            selection_item_extent: None,
            selection_target: None,
            selection_range_resolver: None,
            offset_state: None,
            header_place: RefCell::new(None),
            headers_of_list: None,
        }
    }

    /// Set the scrollable axes.
    ///
    /// # Arguments
    ///
    /// * `axes` - Axes that should respond to wheel input.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn axes(mut self, axes: ScrollAxis) -> Self {
        self.axes = axes;
        self
    }

    /// Allow only horizontal scrolling.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn horizontal(mut self) -> Self {
        self.axes = ScrollAxis::Horizontal;
        self
    }

    /// Allow only vertical scrolling.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn vertical(mut self) -> Self {
        self.axes = ScrollAxis::Vertical;
        self
    }

    /// Allow horizontal and vertical scrolling.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn both_axes(mut self) -> Self {
        self.axes = ScrollAxis::Both;
        self
    }

    /// Set an explicit content size.
    ///
    /// Without it the content is as large as it needs to be along the scrolled
    /// axes. With it, the child is laid out with this size, or the viewport
    /// size where that is larger, and does not grow with what is in it. Use
    /// this for timeline-style surfaces whose logical content extends
    /// beyond the current viewport.
    ///
    /// # Arguments
    ///
    /// * `width` - Logical content width.
    /// * `height` - Logical content height.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn content_size(mut self, width: f32, height: f32) -> Self {
        self.content_size = Some(Size::new(width.max(0.0), height.max(0.0)));
        self
    }

    /// Choose safe-area edges added to scrollable content, without shrinking
    /// the viewport. Defaults to ALL unconsumed edges. NONE permits artwork
    /// to start at the edge; unhandled reservations remain available to children.
    pub fn content_safe_area(mut self, edges: crate::geometry::SafeAreaEdges) -> Self {
        self.content_safe_area_edges = edges;
        self
    }

    /// Scrollable clearance below the final item for a floating overlay.
    /// The viewport and virtual child geometry remain unchanged.
    pub fn content_bottom_inset(mut self, inset: f32) -> Self {
        self.content_bottom_inset = sanitize_non_negative(inset, 0.0);
        self
    }

    /// Set the multiplier applied to wheel deltas, those of touchpads included.
    ///
    /// Without it, content follows a touchpad exactly, and one notch of a wheel
    /// is 60 logical pixels.
    ///
    /// # Arguments
    ///
    /// * `scale` - Positive wheel delta multiplier.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn wheel_scale(mut self, scale: f32) -> Self {
        self.wheel_scale = sanitize_non_negative(scale, DEFAULT_WHEEL_SENSITIVITY);
        self
    }

    /// Set wheel sensitivity.
    ///
    /// This is the same value as [`ScrollView::wheel_scale`], named for user
    /// tuning. Values below `1.0` make scrolling less sensitive.
    ///
    /// # Arguments
    ///
    /// * `sensitivity` - Non-negative wheel sensitivity multiplier.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn wheel_sensitivity(mut self, sensitivity: f32) -> Self {
        self.wheel_scale = sanitize_non_negative(sensitivity, DEFAULT_WHEEL_SENSITIVITY);
        self
    }

    /// Set the horizontal wheel direction.
    ///
    /// # Arguments
    ///
    /// * `direction` - Direction mapping for horizontal wheel deltas.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn horizontal_wheel_direction(mut self, direction: ScrollWheelDirection) -> Self {
        self.horizontal_wheel_direction = direction;
        self
    }

    /// Set the vertical wheel direction.
    ///
    /// # Arguments
    ///
    /// * `direction` - Direction mapping for vertical wheel deltas.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn vertical_wheel_direction(mut self, direction: ScrollWheelDirection) -> Self {
        self.vertical_wheel_direction = direction;
        self
    }

    /// Set wheel axis lock parameters.
    ///
    /// When both axes are scrollable, dominant horizontal input suppresses small
    /// vertical jitter and dominant vertical input suppresses small horizontal
    /// jitter.
    ///
    /// # Arguments
    ///
    /// * `ratio` - Dominant axis ratio. Values at or below `1.0` disable locking.
    /// * `min_delta` - Minimum dominant delta before locking applies.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn wheel_axis_lock(mut self, ratio: f32, min_delta: f32) -> Self {
        self.axis_lock_ratio = sanitize_axis_lock_ratio(ratio);
        self.axis_lock_min_delta = sanitize_non_negative(min_delta, DEFAULT_AXIS_LOCK_MIN_DELTA);
        self
    }

    /// Set strict wheel axis lock parameters for single-axis scrolling.
    ///
    /// When only one axis is enabled, input on that axis is accepted only when
    /// it clearly dominates the disabled axis. Keep `min_delta` low for
    /// trackpads; strictness should usually come from `ratio`, not from a large
    /// absolute dead zone.
    ///
    /// Unless the ratio is changed, a touchpad gesture that is only mainly along
    /// the axis scrolls as well once it went a few pixels. A gesture that scrolls
    /// the view keeps doing so until it ends, whatever its later direction.
    ///
    /// # Arguments
    ///
    /// * `ratio` - Required dominant ratio for the enabled axis.
    /// * `min_delta` - Minimum enabled-axis delta before scrolling applies. It is
    ///   `0.0` unless set. One event of a touchpad can move by less than a pixel.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn exclusive_wheel_axis_lock(mut self, ratio: f32, min_delta: f32) -> Self {
        self.exclusive_axis_lock_ratio = sanitize_axis_lock_ratio(ratio);
        self.exclusive_axis_lock_min_delta =
            sanitize_non_negative(min_delta, DEFAULT_EXCLUSIVE_AXIS_LOCK_MIN_DELTA);
        self
    }

    /// Disable wheel axis locking.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn without_wheel_axis_lock(mut self) -> Self {
        self.axis_lock_ratio = 1.0;
        self.exclusive_axis_lock_ratio = 1.0;
        self.exclusive_axis_lock_min_delta = 0.0;
        self
    }

    /// Set scrollbar visibility.
    ///
    /// Scrollbars are still hidden for axes whose content fits in the viewport.
    ///
    /// # Arguments
    ///
    /// * `visibility` - Policy controlling when scrollbars are shown.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn scrollbar_visibility(mut self, visibility: ScrollbarVisibility) -> Self {
        self.scrollbar_visibility = visibility;
        self
    }

    /// Set scrollbar thumb color.
    ///
    /// # Arguments
    ///
    /// * `color` - Thumb color used for horizontal and vertical scrollbars.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn scrollbar_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.scrollbar_color = Some(color.into());
        self
    }

    /// Request that a fixed-height item is kept fully visible.
    ///
    /// The request is applied when the scroll view is first laid out and when
    /// the requested index changes. Manual wheel scrolling is not overridden
    /// while the selected index remains unchanged.
    ///
    /// # Arguments
    ///
    /// * `index` - Item index to reveal, or `None` to disable automatic scrolling.
    /// * `item_extent` - Logical height of one item.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn scroll_to_index(mut self, index: Option<usize>, item_extent: f32) -> Self {
        let item_extent = item_extent.max(1.0);
        self.selection_range_resolver = None;
        self.selection_range_state = None;
        self.selection_index_state = None;
        self.selection_item_extent = None;
        self.offset_state = None;
        self.selection_target = index.map(|index| SelectionScrollTarget {
            axis: ScrollAxis::Vertical,
            identity: index,
            index: Some(index),
            item_extent,
            offset: 0.0,
        });
        self
    }

    /// Keep a vertical content range visible, for sections of varying heights.
    ///
    /// * `start` - Top edge in logical content coordinates.
    /// * `end` - Bottom edge in logical content coordinates.
    ///
    /// Returns the updated view. As with `scroll_to_index`, an unchanged target
    /// preserves manual scrolling; non-finite or empty ranges clear the request.
    pub fn scroll_to_vertical_range(mut self, start: f32, end: f32) -> Self {
        self.set_selection_range(ScrollAxis::Vertical, start, end);
        self
    }

    /// Keep a horizontal content range visible without recreating its content.
    ///
    /// `start` and `end` are logical content coordinates. An unchanged range
    /// preserves manual scrolling; invalid or empty ranges clear the request.
    pub fn scroll_to_horizontal_range(mut self, start: f32, end: f32) -> Self {
        self.set_selection_range(ScrollAxis::Horizontal, start, end);
        self
    }

    fn set_selection_range(&mut self, axis: ScrollAxis, start: f32, end: f32) {
        self.selection_range_resolver = None;
        self.selection_range_state = None;
        self.selection_index_state = None;
        self.selection_item_extent = None;
        self.offset_state = None;
        self.selection_target = if start.is_finite() && end.is_finite() && end > start.max(0.0) {
            Some(SelectionScrollTarget {
                axis,
                identity: 0,
                index: None,
                offset: start.max(0.0),
                item_extent: end - start.max(0.0),
            })
        } else {
            None
        };
    }

    /// Bind selection state and keep the selected fixed-height item visible.
    ///
    /// Unlike [`ScrollView::scroll_to_index`], this variant keeps the scroll
    /// container alive while the selected index changes. Existing wheel
    /// position is therefore preserved whenever the new selection is already
    /// visible.
    ///
    /// # Arguments
    ///
    /// * `index` - State containing the selected item index.
    /// * `item_extent` - Logical height of one item.
    ///
    /// # Returns
    ///
    /// Updated scroll view.
    pub fn scroll_to_index_state(mut self, index: State<Option<usize>>, item_extent: f32) -> Self {
        let item_extent = item_extent.max(1.0);
        self.selection_range_resolver = None;
        self.selection_range_state = None;
        self.offset_state = None;
        self.selection_index_state = Some(index.clone());
        self.selection_item_extent = Some(item_extent);
        self.selection_target = index.get().map(|index| SelectionScrollTarget {
            axis: ScrollAxis::Vertical,
            identity: index,
            index: Some(index),
            item_extent,
            offset: 0.0,
        });
        self
    }

    /// Let people refresh what is shown by pulling it down from its top, with a
    /// finger or with two on a trackpad.
    ///
    /// Once it is pulled far enough, `refreshing` becomes true and `action` runs
    /// on the UI thread, where it must not wait. A spinner turns above the
    /// content until the application sets the state to false. It does as well if
    /// the application sets the state to true by itself.
    ///
    /// ```no_run
    /// # use scarlet_ui_core::prelude::*;
    /// # fn fetch() -> Vec<String> { Vec::new() }
    /// # fn example(news: State<Vec<String>>, refreshing: State<bool>, page: Text) {
    /// let done = refreshing.clone();
    /// let page = ScrollView::new(page).refreshable(refreshing, move || {
    ///     let (news, done) = (news.clone(), done.clone());
    ///     std::thread::spawn(move || {
    ///         let latest = fetch();
    ///         scarlet_ui_core::run_on_ui_thread(move || {
    ///             news.set(latest);
    ///             done.set(false);
    ///         });
    ///     });
    /// });
    /// # }
    /// ```
    pub fn refreshable(
        self,
        refreshing: impl Into<Binding<bool>>,
        action: impl Fn() + 'static,
    ) -> super::Refreshable<Self>
    where
        V: Clone + 'static,
    {
        let scrolled = Scrolled::default();
        let content = self.report_scrolled(Some(scrolled.clone()));
        super::refresh::Refresh::new(refreshing, action).around(content, scrolled)
    }

    /// Keep the [section headers](super::LazyVStack::section_headers) of the
    /// [`LazyVStack`](super::LazyVStack) inside in view: a header stays at the
    /// top as long as its section is under it, until the next one pushes it out.
    ///
    /// The items pass below the headers, so give these a background or
    /// [`glass`](crate::ViewExt::glass). If there are several stacks with
    /// headers, only those of the first one stay in view.
    pub fn sticky_headers(self, sticky: bool) -> Self {
        self.header_place.replace(sticky.then(Rc::default));
        self
    }

    /// Count the headers when scrolling to an index.
    pub(super) fn headers_of_list(mut self, headers: Option<HeadersOfList>) -> Self {
        self.headers_of_list = headers;
        self
    }

    /// Keep how far the content is scrolled down where others can read it.
    pub(super) fn report_scrolled(mut self, scrolled: Option<Scrolled>) -> Self {
        self.scrolled = scrolled;
        self
    }

    pub(super) fn movable_items(mut self, items: Option<StateId>) -> Self {
        self.movable_items = items;
        self
    }

    /// Bind a vertical reveal range without rebuilding the surrounding view.
    ///
    /// The range is in logical content coordinates. An unchanged range preserves
    /// manual scrolling; `None`, empty and non-finite ranges clear the request.
    /// Selection-only changes move retained content without measuring it again.
    pub fn scroll_to_vertical_range_state(mut self, range: State<Option<(f32, f32)>>) -> Self {
        self.selection_index_state = None;
        self.selection_item_extent = None;
        self.selection_target = None;
        self.selection_range_resolver = None;
        self.offset_state = None;
        self.selection_range_state = Some(range);
        self
    }

    /// Bind the scroll offset to a state, in both directions.
    ///
    /// The state always holds where the content is scrolled to, in logical
    /// points from the top-left of the content. Scrolling with a wheel, a
    /// finger or a scrollbar writes it; setting it from the application
    /// moves the content there (clamped to the scrollable range, and back
    /// to the state if clamping changed it). This replaces any
    /// `scroll_to_*` request configured earlier, and those replace it.
    ///
    /// The viewport size is the scroll view's own size, which
    /// [`on_geometry_change`](crate::ViewExt::on_geometry_change) reports.
    pub fn scroll_offset_state(mut self, offset: State<Point>) -> Self {
        self.selection_range_resolver = None;
        self.selection_range_state = None;
        self.selection_index_state = None;
        self.selection_item_extent = None;
        self.selection_target = None;
        self.offset_state = Some(offset);
        self
    }

    pub(crate) fn scroll_to_layout_range(
        mut self,
        resolver: impl Fn(Size) -> Option<(usize, f32, f32)> + 'static,
    ) -> Self {
        self.selection_index_state = None;
        self.selection_item_extent = None;
        self.selection_target = None;
        self.selection_range_state = None;
        self.selection_range_resolver = Some(Rc::new(resolver));
        self
    }

    fn current_selection_target(&self, viewport: Size) -> Option<SelectionScrollTarget> {
        if let Some(resolver) = &self.selection_range_resolver {
            return resolved_selection_range(resolver, viewport);
        }
        if let Some(range) = &self.selection_range_state {
            return range.get().and_then(|(start, end)| {
                (start.is_finite() && end.is_finite() && end > start.max(0.0)).then_some(
                    SelectionScrollTarget {
                        axis: ScrollAxis::Vertical,
                        identity: 0,
                        index: None,
                        offset: start.max(0.0),
                        item_extent: end - start.max(0.0),
                    },
                )
            });
        }
        if let Some(index) = &self.selection_index_state {
            return index.get().map(|index| SelectionScrollTarget {
                axis: ScrollAxis::Vertical,
                identity: index,
                index: Some(index),
                item_extent: self.selection_item_extent.unwrap_or(1.0),
                offset: 0.0,
            });
        }
        self.selection_target
    }

    /// Return the configured axes.
    ///
    /// # Returns
    ///
    /// Current scroll axis setting.
    pub fn scroll_axes(&self) -> ScrollAxis {
        self.axes
    }

    /// Return whether horizontal scrolling is enabled.
    ///
    /// # Returns
    ///
    /// `true` if the horizontal axis can scroll.
    pub fn can_scroll_horizontally(&self) -> bool {
        self.axes.allows_x()
    }

    /// Return whether vertical scrolling is enabled.
    ///
    /// # Returns
    ///
    /// `true` if the vertical axis can scroll.
    pub fn can_scroll_vertically(&self) -> bool {
        self.axes.allows_y()
    }

    /// Return the configured content size.
    ///
    /// # Returns
    ///
    /// Explicit content size, if configured.
    pub fn configured_content_size(&self) -> Option<Size> {
        self.content_size
    }

    /// Return the wheel delta scale.
    ///
    /// It is 1 unless one was set.
    ///
    /// # Returns
    ///
    /// Wheel scale factor.
    pub fn wheel_scale_value(&self) -> f32 {
        self.wheel_scale
    }

    /// Return wheel directions.
    ///
    /// # Returns
    ///
    /// `(horizontal, vertical)` wheel directions.
    pub fn wheel_directions(&self) -> (ScrollWheelDirection, ScrollWheelDirection) {
        (
            self.horizontal_wheel_direction,
            self.vertical_wheel_direction,
        )
    }

    /// Return wheel axis lock parameters.
    ///
    /// # Returns
    ///
    /// `(ratio, min_delta)` axis lock parameters.
    pub fn wheel_axis_lock_values(&self) -> (f32, f32) {
        (self.axis_lock_ratio, self.axis_lock_min_delta)
    }

    /// Return exclusive wheel axis lock parameters.
    ///
    /// # Returns
    ///
    /// `(ratio, min_delta)` parameters used for single-axis scroll views.
    pub fn exclusive_wheel_axis_lock_values(&self) -> (f32, f32) {
        (
            self.exclusive_axis_lock_ratio,
            self.exclusive_axis_lock_min_delta,
        )
    }

    /// Return the scrollbar visibility policy.
    ///
    /// # Returns
    ///
    /// Current scrollbar visibility policy.
    pub fn scrollbar_visibility_value(&self) -> ScrollbarVisibility {
        self.scrollbar_visibility
    }

    /// Return the configured scrollbar color.
    ///
    /// # Returns
    ///
    /// Explicit scrollbar thumb color, if configured.
    pub fn scrollbar_color_value(&self) -> Option<Color> {
        self.scrollbar_color.map(AdaptiveColor::current)
    }
}

fn content_boundary(content: impl View + Clone) -> Box<dyn View> {
    Box::new(
        RepaintBoundary::new(content)
            .max_cache_pixels(AUTO_REPAINT_BOUNDARY_MAX_PIXELS)
            .cache_nested_boundaries(false),
    )
}

impl<V: View + Clone + 'static> View for ScrollView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children(
            self.clone(),
            ScrollViewRenderObject::<V>::from_view,
            |view| {
                let place = view.header_place.borrow().clone();
                if place.is_none() && HeaderPlace::current().is_none() {
                    return vec![content_boundary(view.inner.clone())];
                }
                // Headers inside of this one do not belong to one around it.
                let content = EnvironmentView::changing(view.inner.clone(), {
                    let place = place.clone();
                    move |outer| outer.with_comparable::<HeaderPlace>(place.clone())
                });
                let layer = place.map(|place| Box::new(HeaderLayer(place)) as Box<dyn View>);
                [content_boundary(content)]
                    .into_iter()
                    .chain(layer)
                    .collect()
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        let mut listenables = self.inner.listenables();
        listenables.extend(self.own_listenables().into_iter().flatten());
        listenables
    }

    fn own_listenables(&self) -> Option<Vec<&dyn Listenable>> {
        let index = self.selection_index_state.iter();
        let range = self.selection_range_state.iter();
        let offset = self.offset_state.iter();
        Some(
            (index.map(|state| state as &dyn Listenable))
                .chain(range.map(|state| state as &dyn Listenable))
                .chain(offset.map(|state| state as &dyn Listenable))
                .collect(),
        )
    }

    fn content_consumes_safe_area(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Render object for [`ScrollView`].
pub struct ScrollViewRenderObject<V: View> {
    content_safe_area_edges: crate::geometry::SafeAreaEdges,
    safe_area_insets: crate::geometry::EdgeInsets,
    axes: ScrollAxis,
    configured_content_size: Option<Size>,
    content_bottom_inset: f32,
    overlay_bottom_inset: f32,
    keyboard_bottom_inset: f32,
    wheel_scale: f32,
    horizontal_wheel_direction: ScrollWheelDirection,
    vertical_wheel_direction: ScrollWheelDirection,
    axis_lock_ratio: f32,
    axis_lock_min_delta: f32,
    exclusive_axis_lock_ratio: f32,
    exclusive_axis_lock_min_delta: f32,
    scrollbar_visibility: ScrollbarVisibility,
    scrollbar_color: Option<Color>,
    viewport_size: Size,
    content_size: Size,
    // Temporary platform occlusion; authored content/insets remain unchanged.
    text_input_allowance: Size,
    offset_x: f32,
    offset_y: f32,
    /// How far the content is still away from the offset, after the notches of a
    /// wheel. Everything but what is shown goes by the offset.
    glide: WheelGlide,
    scrollbar_active: bool,
    axis_engaged: bool,
    selection_target: Option<SelectionScrollTarget>,
    selection_range_resolver: Option<SelectionRangeResolver>,
    selection_scroll_pending: bool,
    /// What stays in place when something above it changes, and what holds it.
    anchor: Option<(crate::element::ElementId, crate::element::ScrollAnchor)>,
    movable_items: Option<StateId>,
    offset_state: Option<State<Point>>,
    /// The offset last known to agree with `offset_state`.
    reported_offset: Point,
    scrolled: Option<(Scrolled, Rc<Cell<f32>>)>,
    /// How often people had moved the items when the anchor was taken.
    anchor_moves: usize,
    header_place: Option<Rc<HeaderPlace>>,
    headers_of_list: Option<HeadersOfList>,
    _marker: PhantomData<V>,
}

/// Whether an event is a wheel that turned by whole notches. Parts of one come from
/// a touchpad or a wheel without notches, and are as smooth as the hand already.
fn turns_by_notches(event: &MouseEvent) -> bool {
    let MouseEvent::Wheel {
        delta_x,
        delta_y,
        source,
        ..
    } = event
    else {
        return false;
    };
    match source {
        ScrollSource::Notches => true,
        ScrollSource::Wheel => delta_x % WHEEL_LINE == 0.0 && delta_y % WHEEL_LINE == 0.0,
        ScrollSource::Trackpad | ScrollSource::Unknown => false,
    }
}

/// The first whole pixel of the output at or past an offset, on the way there
/// from another one. Content is on whole pixels, and less would leave a part of
/// one covered.
fn pixels_past(from: f32, to: f32) -> f32 {
    let scale = crate::graphics::current_scale_milli() as f32 / 1000.0;
    let physical = to * scale;
    let pixel = match crate::graphics::on_pixel(physical) {
        Some(pixel) => pixel,
        None if to < from => libm::floorf(physical),
        None => libm::ceilf(physical),
    };
    pixel / scale
}

impl<V: View> ScrollViewRenderObject<V> {
    fn moves(&self) -> usize {
        self.movable_items.map_or(0, super::reorder::moves)
    }

    fn take_anchor(&mut self, child: &dyn Element) {
        self.anchor = child.scroll_anchor_within(self.visible_content());
        self.anchor_moves = self.moves();
    }

    /// Create a new scroll render object.
    ///
    /// # Arguments
    ///
    /// * `axes` - Scrollable axes.
    /// * `content_size` - Optional logical content size.
    /// * `wheel_scale` - Wheel delta multiplier.
    ///
    /// # Returns
    ///
    /// New render object with zero scroll offset.
    pub fn new(axes: ScrollAxis, content_size: Option<Size>, wheel_scale: f32) -> Self {
        Self {
            content_safe_area_edges: crate::geometry::SafeAreaEdges::ALL,
            safe_area_insets: crate::geometry::EdgeInsets::ZERO,
            axes,
            configured_content_size: content_size,
            content_bottom_inset: 0.0,
            overlay_bottom_inset: 0.0,
            keyboard_bottom_inset: 0.0,
            wheel_scale,
            horizontal_wheel_direction: ScrollWheelDirection::Normal,
            vertical_wheel_direction: ScrollWheelDirection::Normal,
            axis_lock_ratio: DEFAULT_AXIS_LOCK_RATIO,
            axis_lock_min_delta: DEFAULT_AXIS_LOCK_MIN_DELTA,
            exclusive_axis_lock_ratio: DEFAULT_EXCLUSIVE_AXIS_LOCK_RATIO,
            exclusive_axis_lock_min_delta: DEFAULT_EXCLUSIVE_AXIS_LOCK_MIN_DELTA,
            scrollbar_visibility: ScrollbarVisibility::default(),
            scrollbar_color: None,
            viewport_size: Size::ZERO,
            content_size: Size::ZERO,
            text_input_allowance: Size::ZERO,
            offset_x: 0.0,
            offset_y: 0.0,
            glide: WheelGlide::default(),
            scrollbar_active: false,
            axis_engaged: false,
            selection_target: None,
            selection_range_resolver: None,
            selection_scroll_pending: false,
            anchor: None,
            movable_items: None,
            offset_state: None,
            reported_offset: Point::ZERO,
            scrolled: None,
            anchor_moves: 0,
            header_place: None,
            headers_of_list: None,
            _marker: PhantomData,
        }
    }

    /// Create a render object from a scroll view.
    ///
    /// # Arguments
    ///
    /// * `view` - Source scroll view.
    ///
    /// # Returns
    ///
    /// New render object with zero scroll offset.
    pub fn from_view(view: &ScrollView<V>) -> Self {
        let mut render_object = Self::new(
            view.scroll_axes(),
            view.configured_content_size(),
            view.wheel_scale_value(),
        );
        (
            render_object.horizontal_wheel_direction,
            render_object.vertical_wheel_direction,
        ) = view.wheel_directions();
        (
            render_object.axis_lock_ratio,
            render_object.axis_lock_min_delta,
        ) = view.wheel_axis_lock_values();
        (
            render_object.exclusive_axis_lock_ratio,
            render_object.exclusive_axis_lock_min_delta,
        ) = view.exclusive_wheel_axis_lock_values();
        render_object.content_bottom_inset = view.content_bottom_inset;
        render_object.content_safe_area_edges = view.content_safe_area_edges;
        render_object.scrollbar_visibility = view.scrollbar_visibility_value();
        render_object.scrollbar_color = view.scrollbar_color_value();
        render_object.selection_range_resolver = view.selection_range_resolver.clone();
        render_object.selection_target = view.current_selection_target(Size::ZERO);
        render_object.selection_scroll_pending = render_object.selection_target.is_some();
        render_object.movable_items = view.movable_items;
        render_object.offset_state = view.offset_state.clone();
        if let Some(state) = &render_object.offset_state {
            let requested = state.get();
            render_object.reported_offset = requested;
            if requested.x.is_finite() && render_object.axes.allows_x() {
                render_object.offset_x = requested.x;
            }
            if requested.y.is_finite() && render_object.axes.allows_y() {
                render_object.offset_y = requested.y;
            }
        }
        render_object.report_to(view.scrolled.as_ref());
        if let Some(place) = view.header_place.borrow_mut().as_mut() {
            // A copy of the view can be mounted somewhere else.
            *place = Rc::default();
            render_object.header_place = Some(place.clone());
        }
        render_object.headers_of_list = view.headers_of_list.clone();
        render_object
    }

    fn report_to(&mut self, scrolled: Option<&Scrolled>) {
        let known = self.scrolled.take();
        self.scrolled = scrolled.map(|scrolled| match known {
            Some(known) if known.0.is_same_as(scrolled) => known,
            _ => (scrolled.clone(), scrolled.record()),
        });
    }

    /// The section headers above the items that are scrolled to by index.
    fn section_headers(&self) -> Option<Rc<SectionHeaders>> {
        match &self.headers_of_list {
            Some(headers) => headers.borrow().clone(),
            None => self.header_place.as_ref()?.headers(),
        }
    }

    /// How much of the visible region is below a header.
    fn covered_by_header(&self) -> f32 {
        (self.header_place.as_ref()).map_or(0.0, |place| place.covered())
    }

    /// Return the current viewport size.
    ///
    /// # Returns
    ///
    /// Viewport size after layout.
    pub fn viewport_size(&self) -> Size {
        self.viewport_size
    }

    /// Return the current content size.
    ///
    /// # Returns
    ///
    /// Content size after layout.
    pub fn content_size(&self) -> Size {
        self.content_size
    }

    /// Return the current scroll offset.
    ///
    /// # Returns
    ///
    /// `(x, y)` scroll offset in logical pixels. After the notches of a wheel, it
    /// is where the content is on its way to.
    pub fn offset(&self) -> (f32, f32) {
        (self.offset_x, self.offset_y)
    }

    /// Where the content is shown.
    ///
    /// That is on whole pixels of the output, as text is anyway. Shapes would look
    /// different at each fraction of a pixel, and a renderer could not use again
    /// what it drew of them. The offset itself keeps its fraction, so that slow
    /// gestures add up.
    fn content_position(&self) -> Point {
        let (x, y) = self.shown_offset();
        Point::new(
            self.safe_area_insets.left - x,
            self.safe_area_insets.top - y,
        )
    }

    /// The offset that the content is shown at.
    fn shown_offset(&self) -> (f32, f32) {
        let scale = crate::graphics::current_scale_milli() as f32 / 1000.0;
        let on_pixels = |offset: f32| libm::roundf(offset * scale) / scale;
        let [x, y] = self.gliding_offset();
        (on_pixels(x), on_pixels(y))
    }

    /// The offset on the way there.
    fn gliding_offset(&self) -> [f32; 2] {
        if !self.glide.is_active() {
            return [self.offset_x, self.offset_y];
        }
        let [x, y] = self.glide.left();
        [
            clamp_f32(self.offset_x - x, 0.0, self.max_offset_x()),
            clamp_f32(self.offset_y - y, 0.0, self.max_offset_y()),
        ]
    }

    /// The part of the content that is shown.
    fn visible_content(&self) -> Rect {
        let position = self.content_position();
        Rect::new(Point::new(-position.x, -position.y), self.viewport_size)
    }

    fn max_offset_x(&self) -> f32 {
        (self.content_size.width + self.text_input_allowance.width - self.viewport_size.width)
            .max(0.0)
    }

    fn bottom_overlay_inset(&self) -> f32 {
        self.overlay_bottom_inset.max(self.keyboard_bottom_inset)
    }

    fn max_offset_y(&self) -> f32 {
        (self.content_size.height
            + self
                .text_input_allowance
                .height
                .max((self.keyboard_bottom_inset - self.overlay_bottom_inset).max(0.0))
            - self.viewport_size.height)
            .max(0.0)
    }

    fn clamp_offsets(&mut self) {
        self.offset_x = clamp_f32(self.offset_x, 0.0, self.max_offset_x());
        self.offset_y = clamp_f32(self.offset_y, 0.0, self.max_offset_y());
        if let Some((_, scrolled)) = &self.scrolled {
            scrolled.set(self.offset_y);
        }
        self.report_offset();
    }

    /// Write the offset to the bound state, if it moved since it was last known.
    fn report_offset(&mut self) {
        if let Some(state) = &self.offset_state {
            let offset = Point::new(self.offset_x, self.offset_y);
            if (offset.x - self.reported_offset.x).abs() > 0.001
                || (offset.y - self.reported_offset.y).abs() > 0.001
            {
                self.reported_offset = offset;
                state.set(offset);
            }
        }
    }

    /// Move to the bound state's offset, if the application changed it.
    fn sync_offset_from_state(&mut self) {
        let Some(state) = &self.offset_state else {
            return;
        };
        let requested = state.get();
        if !requested.x.is_finite() || !requested.y.is_finite() {
            return;
        }
        if (requested.x - self.reported_offset.x).abs() <= 0.001
            && (requested.y - self.reported_offset.y).abs() <= 0.001
        {
            return;
        }
        let x = if self.axes.allows_x() { requested.x } else { 0.0 };
        let y = if self.axes.allows_y() { requested.y } else { 0.0 };
        self.jump_to(x, y);
    }

    fn set_offset(&mut self, x: f32, y: f32) -> bool {
        let old_x = self.offset_x;
        let old_y = self.offset_y;
        self.offset_x = x;
        self.offset_y = y;
        self.clamp_offsets();
        (self.offset_x - old_x).abs() > 0.01 || (self.offset_y - old_y).abs() > 0.01
    }

    /// Set an offset that is shown at once.
    fn jump_to(&mut self, x: f32, y: f32) -> bool {
        let moved = self.set_offset(x, y);
        if moved {
            self.glide.stop();
        }
        moved
    }

    /// Scroll by the notches of a wheel, and begin to show it.
    fn glide_by(&mut self, x: f32, y: f32) -> bool {
        let shown = self.gliding_offset();
        let [cut_x, cut_y] = self.glide.cut_for([x, y]);
        let moved = self.set_offset(self.offset_x - cut_x + x, self.offset_y - cut_y + y);
        if moved {
            (self.glide).start([self.offset_x - shown[0], self.offset_y - shown[1]]);
        }
        moved
    }

    /// Stay where the content is shown, so that what is pressed does not move away.
    fn hold(&mut self) {
        if self.glide.is_active() {
            let (x, y) = self.shown_offset();
            self.glide.stop();
            self.set_offset(x, y);
        }
    }

    fn selection_offset(&self) -> Option<(f32, f32)> {
        let target = self.selection_target?;
        let horizontal = target.axis == ScrollAxis::Horizontal;
        if (horizontal && !self.axes.allows_x()) || (!horizontal && !self.axes.allows_y()) {
            return None;
        }

        let index = target.index.unwrap_or(0);
        let mut item_top = target.offset + index as f32 * target.item_extent;
        let mut item_extent = target.item_extent;
        let covered = if horizontal {
            0.0
        } else {
            self.covered_by_header()
        };
        if !horizontal {
            // A range is given with the headers in it.
            let headers = target.index.and_then(|_| self.section_headers());
            let own = headers.map_or(0.0, |headers| {
                item_top += headers.above(index);
                headers.own(index)
            });
            // Show the header of the first item, and have no other in the way.
            let above = covered.max(own);
            item_top += own - above;
            item_extent += above;
        }
        let item_bottom = item_top + item_extent;
        let viewport_top = if horizontal {
            self.offset_x
        } else {
            self.offset_y
        };
        let viewport_extent = if horizontal {
            (self.viewport_size.width - self.safe_area_insets.left - self.safe_area_insets.right)
                .max(1.0)
        } else {
            (self.viewport_size.height
                - self.safe_area_insets.top
                - self.safe_area_insets.bottom
                - self.content_bottom_inset
                - self.bottom_overlay_inset())
            .max(1.0)
        };
        let viewport_bottom = viewport_top + viewport_extent;
        let next_offset = if item_top < viewport_top {
            item_top
        } else if item_bottom > viewport_bottom {
            let next = item_bottom - viewport_extent;
            if covered > 0.0 {
                next.min(item_top)
            } else {
                next
            }
        } else {
            viewport_top
        };
        if horizontal {
            Some((next_offset, self.offset_y))
        } else {
            Some((self.offset_x, next_offset))
        }
    }

    fn ensure_selection_visible(&mut self) {
        if let Some((x, y)) = self.selection_offset() {
            self.jump_to(x, y);
        }
    }

    fn normalized_wheel_delta(&self, delta_x: f32, delta_y: f32, scale: f32) -> (f32, f32) {
        let raw_x = delta_x * self.horizontal_wheel_direction.multiplier();
        let raw_y = delta_y * self.vertical_wheel_direction.multiplier();

        match self.axes {
            ScrollAxis::Both if self.axis_lock_ratio > 1.0 => {
                let mut x = raw_x;
                let mut y = raw_y;
                let abs_x = x.abs();
                let abs_y = y.abs();
                if abs_x >= self.axis_lock_min_delta && abs_x >= abs_y * self.axis_lock_ratio {
                    y = 0.0;
                } else if abs_y >= self.axis_lock_min_delta && abs_y >= abs_x * self.axis_lock_ratio
                {
                    x = 0.0;
                }
                (x * scale, y * scale)
            }
            ScrollAxis::Horizontal => {
                let abs_x = raw_x.abs();
                let abs_y = raw_y.abs();
                if abs_x < self.exclusive_axis_lock_min_delta
                    || abs_x < abs_y * self.exclusive_axis_lock_ratio
                {
                    return (0.0, 0.0);
                }
                (raw_x * scale, 0.0)
            }
            ScrollAxis::Vertical => {
                let abs_x = raw_x.abs();
                let abs_y = raw_y.abs();
                if abs_y < self.exclusive_axis_lock_min_delta
                    || abs_y < abs_x * self.exclusive_axis_lock_ratio
                {
                    return (0.0, 0.0);
                }
                (0.0, raw_y * scale)
            }
            ScrollAxis::Both => (raw_x * scale, raw_y * scale),
        }
    }

    fn normalized_wheel_event(&self, event: &MouseEvent) -> (f32, f32) {
        let MouseEvent::Wheel {
            delta_x,
            delta_y,
            phase,
            source,
            ..
        } = *event
        else {
            return (0.0, 0.0);
        };
        let scale = self.wheel_scale;
        // Axis discrimination chooses a scroller at gesture start. Once a
        // gesture is moving it, small diagonal jitter must not drop subsequent
        // samples and repeatedly release/reacquire the target.
        let is_gesture = source != ScrollSource::Wheel;
        if self.axis_engaged && is_gesture && phase != WheelPhase::Started {
            match self.axes {
                ScrollAxis::Vertical => {
                    return (
                        0.0,
                        delta_y * self.vertical_wheel_direction.multiplier() * scale,
                    );
                }
                ScrollAxis::Horizontal => {
                    return (
                        delta_x * self.horizontal_wheel_direction.multiplier() * scale,
                        0.0,
                    );
                }
                ScrollAxis::Both => {}
            }
        }
        let (x, y) = self.normalized_wheel_delta(delta_x, delta_y, scale);
        // Small events are held to a strict ratio, as they say little. Those that
        // no view takes come again as a larger one, which says more.
        if (x, y) == (0.0, 0.0)
            && is_gesture
            && self.exclusive_axis_lock_ratio == DEFAULT_EXCLUSIVE_AXIS_LOCK_RATIO
        {
            let is_along = |along: f32, across: f32| {
                along.abs() > WHEEL_DIRECTION_DISTANCE
                    && along.abs() >= self.exclusive_axis_lock_min_delta
                    && along.abs() >= across.abs() * DEFAULT_AXIS_LOCK_RATIO
            };
            return match self.axes {
                ScrollAxis::Vertical if is_along(delta_y, delta_x) => (
                    0.0,
                    delta_y * self.vertical_wheel_direction.multiplier() * scale,
                ),
                ScrollAxis::Horizontal if is_along(delta_x, delta_y) => (
                    delta_x * self.horizontal_wheel_direction.multiplier() * scale,
                    0.0,
                ),
                _ => (0.0, 0.0),
            };
        }
        (x, y)
    }

    fn scrollbar_color(&self) -> Color {
        self.scrollbar_color.unwrap_or_else(|| {
            ColorPalette::current()
                .secondary()
                .with_opacity(default_scrollbar_opacity())
        })
    }

    pub(crate) fn scrollbar_primitives(
        &self,
        owner: crate::element::ElementId,
        origin: Point,
        clip: Option<LayerClip>,
    ) -> [Option<LayerPrimitive>; 2] {
        let horizontal_scrollable = self.axes.allows_x() && self.max_offset_x() > 0.0;
        let vertical_scrollable = self.axes.allows_y() && self.max_offset_y() > 0.0;
        let show_horizontal = self.should_show_scrollbar(horizontal_scrollable);
        let show_vertical = self.should_show_scrollbar(vertical_scrollable);
        let color = self.scrollbar_color();
        let radius = style::metrics().scrollbar_thickness * 0.5;
        let horizontal = show_horizontal
            .then(|| self.horizontal_scrollbar_rect(origin, show_vertical))
            .flatten()
            .map(|rect| LayerPrimitive {
                owner,
                kind: LayerPrimitiveKind::RoundedRect {
                    rect,
                    corner_radius: radius,
                },
                color,
                clip,
            });
        let vertical = show_vertical
            .then(|| self.vertical_scrollbar_rect(origin, show_horizontal))
            .flatten()
            .map(|rect| LayerPrimitive {
                owner,
                kind: LayerPrimitiveKind::RoundedRect {
                    rect,
                    corner_radius: radius,
                },
                color,
                clip,
            });
        [horizontal, vertical]
    }

    fn should_show_scrollbar(&self, scrollable: bool) -> bool {
        if !scrollable {
            return false;
        }
        match self.scrollbar_visibility {
            ScrollbarVisibility::Automatic | ScrollbarVisibility::WhileScrolling => {
                self.scrollbar_active
            }
            ScrollbarVisibility::Always => true,
            ScrollbarVisibility::Never => false,
        }
    }

    fn horizontal_scrollbar_rect(&self, origin: Point, reserve_vertical: bool) -> Option<Rect> {
        let metrics = style::metrics();
        let max_offset = self.max_offset_x();
        if max_offset <= 0.0 || self.viewport_size.width <= 0.0 || self.content_size.width <= 0.0 {
            return None;
        }

        let reserved = if reserve_vertical {
            metrics.scrollbar_thickness + metrics.scrollbar_inset
        } else {
            0.0
        };
        let track_x = origin.x + self.safe_area_insets.left + metrics.scrollbar_inset;
        let track_y = origin.y + self.viewport_size.height
            - self.safe_area_insets.bottom
            - metrics.scrollbar_inset
            - metrics.scrollbar_thickness;
        let track_w = (self.viewport_size.width
            - self.safe_area_insets.left
            - self.safe_area_insets.right
            - metrics.scrollbar_inset * 2.0
            - reserved)
            .max(0.0);
        if track_w <= 0.0 || track_y < origin.y {
            return None;
        }

        let thumb_w =
            ((self.viewport_size.width - self.safe_area_insets.left - self.safe_area_insets.right)
                .max(0.0)
                / (self.content_size.width + self.text_input_allowance.width)
                * track_w)
                .max(metrics.scrollbar_min_thumb_length.min(track_w))
                .min(track_w);
        let travel = (track_w - thumb_w).max(0.0);
        // Like the content, on whole pixels: nothing is painted for less.
        let progress = if max_offset > 0.0 {
            self.shown_offset().0 / max_offset
        } else {
            0.0
        };
        Some(Rect::from_xywh(
            track_x + travel * progress.clamp(0.0, 1.0),
            track_y,
            thumb_w,
            metrics.scrollbar_thickness,
        ))
    }

    fn vertical_scrollbar_rect(&self, origin: Point, reserve_horizontal: bool) -> Option<Rect> {
        let metrics = style::metrics();
        let max_offset = self.max_offset_y();
        if max_offset <= 0.0 || self.viewport_size.height <= 0.0 || self.content_size.height <= 0.0
        {
            return None;
        }

        let reserved = if reserve_horizontal {
            metrics.scrollbar_thickness + metrics.scrollbar_inset
        } else {
            0.0
        };
        let track_x = origin.x + self.viewport_size.width
            - self.safe_area_insets.right
            - metrics.scrollbar_inset
            - metrics.scrollbar_thickness;
        let track_y = origin.y + self.safe_area_insets.top + metrics.scrollbar_inset;
        let track_h = (self.viewport_size.height
            - self.safe_area_insets.top
            - self.safe_area_insets.bottom
            - self.bottom_overlay_inset()
            - metrics.scrollbar_inset * 2.0
            - reserved)
            .max(0.0);
        if track_h <= 0.0 || track_x < origin.x {
            return None;
        }

        let thumb_h = ((self.viewport_size.height
            - self.safe_area_insets.top
            - self.safe_area_insets.bottom)
            .max(0.0)
            / (self.content_size.height + self.text_input_allowance.height)
            * track_h)
            .max(metrics.scrollbar_min_thumb_length.min(track_h))
            .min(track_h);
        let travel = (track_h - thumb_h).max(0.0);
        // Like the content, on whole pixels: nothing is painted for less.
        let progress = if max_offset > 0.0 {
            self.shown_offset().1 / max_offset
        } else {
            0.0
        };
        Some(Rect::from_xywh(
            track_x,
            track_y + travel * progress.clamp(0.0, 1.0),
            metrics.scrollbar_thickness,
            thumb_h,
        ))
    }
}

impl<V: View + Clone + 'static> RenderObject for ScrollViewRenderObject<V> {
    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let max = Point::new(
            if self.axes.allows_x() {
                self.max_offset_x()
            } else {
                0.0
            },
            if self.axes.allows_y() {
                self.max_offset_y()
            } else {
                0.0
            },
        );
        if max == Point::ZERO {
            // Everything is in view, so there is nothing to scroll.
            return None;
        }
        let mut properties = AccessibilityProperties::new(AccessibilityRole::ScrollView)
            .actions(AccessibilityActions::SCROLL);
        properties.scroll = Some(AccessibilityScroll {
            offset: Point::new(self.offset_x, self.offset_y),
            max,
        });
        Some(properties.into())
    }

    fn perform_accessibility_action(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        let offset = Point::new(self.offset_x, self.offset_y);
        let Some(target) =
            crate::element::accessibility::scroll_target(action, offset, self.viewport_size)
        else {
            return false;
        };
        let moved = self.jump_to(
            if self.axes.allows_x() {
                target.x
            } else {
                offset.x
            },
            if self.axes.allows_y() {
                target.y
            } else {
                offset.y
            },
        );
        if moved {
            self.selection_scroll_pending = false;
        }
        moved
    }

    fn set_safe_area_insets(&mut self, insets: crate::geometry::EdgeInsets) {
        self.safe_area_insets = self.content_safe_area_edges.select(insets);
    }

    fn child_safe_area_insets(
        &self,
        insets: crate::geometry::EdgeInsets,
    ) -> crate::geometry::EdgeInsets {
        self.content_safe_area_edges.remaining(insets)
    }
    fn avoid_input_occlusion(
        &mut self,
        occlusion: Option<Rect>,
        caret: Option<Rect>,
        reveal: bool,
    ) -> bool {
        let before = (self.keyboard_bottom_inset, self.offset());
        let safe = crate::geometry::safe_area_rect(self.viewport_size, self.safe_area_insets);
        self.keyboard_bottom_inset = occlusion
            .filter(|area| {
                caret.is_some()
                    && self.axes.allows_y()
                    && area.size.height > 0.
                    && area.size.width > 0.
                    && area.origin.x < self.viewport_size.width
                    && area.origin.x + area.size.width > 0.
                    && area.origin.y > safe.top()
                    && area.origin.y < self.viewport_size.height
            })
            .map_or(0., |area| self.viewport_size.height - area.origin.y);
        self.clamp_offsets();
        let covered = (self.header_place.as_ref()).map_or(0., |place| place.covered_for_caret());
        if occlusion.is_some() && (reveal || before.0 != self.keyboard_bottom_inset) {
            if let Some(caret) = caret {
                // A fully covered inner viewport must reveal within itself
                // before an outer viewport moves it above the keyboard. Use
                // the ordinary safe viewport when no usable keyboard edge
                // intersects it, just as the Web reveal route does.
                let bottom = (self.viewport_size.height - self.bottom_overlay_inset())
                    .min(safe.bottom())
                    .max(safe.top());
                let (_, shown) = self.shown_offset();
                if caret.origin.y + caret.size.height > bottom {
                    let y = shown + caret.origin.y + caret.size.height - bottom;
                    self.jump_to(self.offset_x, pixels_past(shown, y));
                } else if caret.origin.y < safe.top() + covered {
                    let y = shown + caret.origin.y - safe.top() - covered;
                    self.jump_to(self.offset_x, pixels_past(shown, y));
                }
            }
        }
        if before != (self.keyboard_bottom_inset, self.offset()) {
            self.selection_scroll_pending = false;
            return true;
        }
        false
    }

    fn fill_width(&self) -> bool {
        true
    }

    fn fill_height(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let width = finite_viewport_axis(constraints.min_width, constraints.max_width);
        let height = finite_viewport_axis(constraints.min_height, constraints.max_height);
        self.viewport_size = Size::new(width, height);
        self.content_size = self.configured_content_size.unwrap_or(Size::new(
            (width - self.safe_area_insets.left - self.safe_area_insets.right).max(0.0),
            (height - self.safe_area_insets.top - self.safe_area_insets.bottom).max(0.0),
        ));
        self.content_size.width += self.safe_area_insets.left + self.safe_area_insets.right;
        self.content_size.height += self.safe_area_insets.top
            + self.safe_area_insets.bottom
            + self.content_bottom_inset
            + self.overlay_bottom_inset;
        self.clamp_offsets();
        self.viewport_size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let viewport_width = finite_viewport_axis(constraints.min_width, constraints.max_width);
        let viewport_height = finite_viewport_axis(constraints.min_height, constraints.max_height);
        // Without a limit across the scrolled direction, such as for a row of
        // cards in a page that scrolls, there is as much room as they need.
        let hugs_width = !self.axes.allows_x() && constraints.max_width == f32::INFINITY;
        let hugs_height = !self.axes.allows_y() && constraints.max_height == f32::INFINITY;
        self.viewport_size = Size::new(viewport_width, viewport_height);
        if let Some(resolver) = &self.selection_range_resolver {
            let target = resolved_selection_range(resolver, self.viewport_size);
            if target != self.selection_target {
                self.selection_target = target;
                self.selection_scroll_pending = target.is_some();
            }
        }

        let insets = self.safe_area_insets;
        let inner = Size::new(
            (viewport_width - insets.left - insets.right).max(0.0),
            (viewport_height - insets.top - insets.bottom).max(0.0),
        );
        let base_content = self.configured_content_size.unwrap_or(inner);
        let content_width = base_content.width.max(inner.width);
        let content_height = base_content.height.max(inner.height);

        if let Some(child) = children.first_mut() {
            let tight = LayoutConstraints::tight(content_width, content_height);
            // Content without a given size is as large as it needs to be along
            // the scrolled axes, and fills at least the viewport.
            let natural = LayoutConstraints {
                max_width: if self.configured_content_size.is_none()
                    && (self.axes.allows_x() || hugs_width)
                {
                    f32::INFINITY
                } else {
                    content_width
                },
                max_height: if self.configured_content_size.is_none()
                    && (self.axes.allows_y() || hugs_height)
                {
                    f32::INFINITY
                } else {
                    content_height
                },
                ..tight
            };
            child.set_viewport_hint(self.visible_content());
            // Items that come into view can turn out to be higher or lower than
            // was assumed, which can bring others into view.
            const PASSES: usize = 4;
            for pass in 1..=PASSES {
                self.content_size = child.layout(natural);
                if !(self.content_size.width.is_finite() && self.content_size.height.is_finite()) {
                    // A view that takes all it is offered has no size of its own.
                    self.content_size = child.layout(tight);
                }
                self.content_size.height = self.content_size.height.max(
                    self.configured_content_size
                        .map(|size| size.height)
                        .unwrap_or(0.0),
                ) + self.content_bottom_inset
                    + self.overlay_bottom_inset
                    + insets.top
                    + insets.bottom;
                // An item that people move goes from its place, and not the others.
                if !self.selection_scroll_pending && self.anchor_moves == self.moves() {
                    if let Some((holder, anchor)) = &self.anchor {
                        if let Some(position) =
                            child.resolve_scroll_anchor_within(*holder, &anchor.key)
                        {
                            if self.axes.allows_x() {
                                self.offset_x += position.x - anchor.position.x;
                            }
                            if self.axes.allows_y() {
                                self.offset_y += position.y - anchor.position.y;
                            }
                        }
                    }
                }
                self.content_size.width =
                    self.content_size.width.max(content_width) + insets.left + insets.right;
                self.content_size.height = self.content_size.height.max(viewport_height);
                if hugs_width {
                    self.viewport_size.width = self.content_size.width;
                }
                if hugs_height {
                    self.viewport_size.height = self.content_size.height;
                }
                self.clamp_offsets();
                if self.selection_scroll_pending {
                    self.ensure_selection_visible();
                    self.selection_scroll_pending = false;
                    child.set_viewport_hint(self.visible_content());
                }
                let has_new_items = child.set_viewport_hint(self.visible_content());
                self.take_anchor(child.as_ref());
                if !has_new_items || pass == PASSES {
                    break;
                }
            }
            child.set_position(self.content_position());
        } else {
            self.content_size = Size::ZERO;
            self.anchor = None;
            self.clamp_offsets();
        }
        if let (Some(place), Some(layer)) = (&self.header_place, children.get_mut(1)) {
            place.set_line(self.safe_area_insets.top);
            let size = self.viewport_size;
            layer.layout(LayoutConstraints::tight(size.width, size.height));
        }

        self.viewport_size
    }

    fn size(&self) -> Size {
        self.viewport_size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.viewport_size).contains(point)
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(scroll_view) = new_view.as_any().downcast_ref::<ScrollView<V>>() else {
            return crate::element::UpdateResult::Replaced;
        };

        let old_axes = self.axes;
        let old_safe_area_edges = self.content_safe_area_edges;
        let old_content_size = self.configured_content_size;
        let old_bottom_inset = self.content_bottom_inset;
        let old_wheel_scale = self.wheel_scale;
        let old_horizontal_wheel_direction = self.horizontal_wheel_direction;
        let old_vertical_wheel_direction = self.vertical_wheel_direction;
        let old_axis_lock_ratio = self.axis_lock_ratio;
        let old_axis_lock_min_delta = self.axis_lock_min_delta;
        let old_exclusive_axis_lock_ratio = self.exclusive_axis_lock_ratio;
        let old_exclusive_axis_lock_min_delta = self.exclusive_axis_lock_min_delta;
        let old_scrollbar_visibility = self.scrollbar_visibility;
        let old_scrollbar_color = self.scrollbar_color;
        let old_selection_target = self.selection_target;
        let old_offset = self.offset();
        let arrives = self.glide.is_active() && ReduceMotion::current();
        if arrives {
            self.glide.stop();
        }

        self.axes = scroll_view.scroll_axes();
        self.content_safe_area_edges = scroll_view.content_safe_area_edges;
        self.configured_content_size = scroll_view.configured_content_size();
        self.content_bottom_inset = scroll_view.content_bottom_inset;
        self.wheel_scale = scroll_view.wheel_scale_value();
        (
            self.horizontal_wheel_direction,
            self.vertical_wheel_direction,
        ) = scroll_view.wheel_directions();
        (self.axis_lock_ratio, self.axis_lock_min_delta) = scroll_view.wheel_axis_lock_values();
        (
            self.exclusive_axis_lock_ratio,
            self.exclusive_axis_lock_min_delta,
        ) = scroll_view.exclusive_wheel_axis_lock_values();
        self.scrollbar_visibility = scroll_view.scrollbar_visibility_value();
        self.scrollbar_color = scroll_view.scrollbar_color_value();
        self.selection_range_resolver = scroll_view.selection_range_resolver.clone();
        self.selection_target = scroll_view.current_selection_target(self.viewport_size);
        self.movable_items = scroll_view.movable_items;
        self.offset_state = scroll_view.offset_state.clone();
        self.sync_offset_from_state();
        self.report_to(scroll_view.scrolled.as_ref());
        self.headers_of_list = scroll_view.headers_of_list.clone();
        let mut place = scroll_view.header_place.borrow_mut();
        if let Some(place) = place.as_mut() {
            // As when it is mounted, a copy can be somewhere else.
            *place = self.header_place.take().unwrap_or_default();
        }
        self.header_place = place.clone();
        drop(place);
        let followed = scroll_view.movable_items.is_some_and(|items| {
            super::reorder::selection_followed(
                items,
                self.selection_target.and_then(|target| target.index),
            )
        });
        if ((self.selection_target != old_selection_target && !followed)
            || self.content_bottom_inset != old_bottom_inset)
            && self.selection_target.is_some()
        {
            self.selection_scroll_pending = true;
        }
        // Selection-only updates can reuse the measured viewport and move
        // retained content just like wheel input. Keep the request pending for
        // a possible parent resize/content layout in the same frame.
        self.clamp_offsets();

        if self.axes != old_axes
            || self.content_safe_area_edges != old_safe_area_edges
            || self.configured_content_size != old_content_size
            || self.content_bottom_inset != old_bottom_inset
            || (self.wheel_scale - old_wheel_scale).abs() > 0.001
            || self.horizontal_wheel_direction != old_horizontal_wheel_direction
            || self.vertical_wheel_direction != old_vertical_wheel_direction
            || (self.axis_lock_ratio - old_axis_lock_ratio).abs() > 0.001
            || (self.axis_lock_min_delta - old_axis_lock_min_delta).abs() > 0.001
            || (self.exclusive_axis_lock_ratio - old_exclusive_axis_lock_ratio).abs() > 0.001
            || (self.exclusive_axis_lock_min_delta - old_exclusive_axis_lock_min_delta).abs()
                > 0.001
            || self.scrollbar_visibility != old_scrollbar_visibility
            || self.scrollbar_color != old_scrollbar_color
            || self.offset() != old_offset
            || arrives
        {
            crate::element::UpdateResult::Updated
        } else {
            crate::element::UpdateResult::NoChange
        }
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn clip_bounds(&self, origin: Point) -> Option<(Rect, f32)> {
        Some((Rect::new(origin, self.viewport_size), 0.0))
    }

    fn captures_wheel_event(&self, event: &MouseEvent) -> bool {
        // Whatever cannot go further that way leaves the gesture to the views
        // around it.
        let can_move = |by: f32, offset: f32, end: f32| {
            by > 0.01 && offset > 0.01 || by < -0.01 && offset < end - 0.01
        };
        let (x, y) = self.normalized_wheel_event(event);
        // A pull at the top gets to what refreshes this by way of this view.
        let is_pull = y > 0.01 && self.scrolled.is_some() && self.max_offset_y() > 0.0;
        is_pull
            || can_move(x, self.offset_x, self.max_offset_x())
            || can_move(y, self.offset_y, self.max_offset_y())
    }

    fn reveal_text_input(&mut self, request: Option<(Rect, Rect)>) -> bool {
        let old_allowance = self.text_input_allowance;
        let (mut x, mut y) = self.offset();
        let shown = self.shown_offset();
        self.text_input_allowance = Size::ZERO;
        if let Some((caret, mut visible)) = request {
            // The caret is where it is shown.
            (x, y) = shown;
            let safe = crate::geometry::safe_area_rect(self.viewport_size, self.safe_area_insets);
            let left = visible.left().max(safe.left());
            let covered =
                (self.header_place.as_ref()).map_or(0.0, |place| place.covered_for_caret());
            let top = visible.top().max(safe.top() + covered);
            visible = Rect::from_xywh(
                left,
                top,
                (visible.right().min(safe.right()) - left).max(0.0),
                (visible.bottom().min(safe.bottom()) - top).max(0.0),
            );
            visible.size.height = visible.size.height.min(
                (self.viewport_size.height - self.bottom_overlay_inset() - visible.top()).max(0.0),
            );
            self.selection_scroll_pending = false;
            // Additional travel is needed even when content fits the original
            // viewport: its bottom may now be covered by a software keyboard.
            if self.axes.allows_x() {
                self.text_input_allowance.width = (self.viewport_size.width - visible.right())
                    .clamp(0.0, self.viewport_size.width);
                x += if caret.left() < visible.left() {
                    caret.left() - visible.left()
                } else {
                    (caret.right() - visible.right()).max(0.0)
                };
            }
            if self.axes.allows_y() {
                self.text_input_allowance.height = (self.viewport_size.height - visible.bottom())
                    .clamp(0.0, self.viewport_size.height);
                y += if caret.top() < visible.top() {
                    caret.top() - visible.top()
                } else {
                    (caret.bottom() - visible.bottom()).max(0.0)
                };
            }
            (x, y) = (pixels_past(shown.0, x), pixels_past(shown.1, y));
            if self.glide.is_active() && (x, y) == shown {
                // It is in view, so the content may go on to where it was sent.
                (x, y) = self.offset();
            }
        }
        let moved = self.jump_to(x, y);
        moved || old_allowance != self.text_input_allowance
    }

    fn scrolls_sideways(&self) -> bool {
        self.axes.allows_x() && self.max_offset_x() > 0.0
    }

    fn scrolls_up_and_down(&self) -> bool {
        self.axes.allows_y() && self.max_offset_y() > 0.0
    }

    fn accepts_touch_scroll(&self) -> bool {
        (self.axes.allows_x() && self.max_offset_x() > 0.0)
            || (self.axes.allows_y() && self.max_offset_y() > 0.0)
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if matches!(
            event,
            Event::Mouse(MouseEvent::ButtonPressed { .. })
                | Event::Touch(TouchChange {
                    phase: TouchPhase::Down,
                    ..
                })
        ) {
            self.hold();
        }
        if !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }

        // Controls get first refusal through target/bubble dispatch. In
        // particular editors retain caret/selection keys, and sliders retain
        // value keys. Unmodified navigation that reaches the viewport scrolls
        // it; at an edge the event can continue to an outer scroll container.
        if let Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }) = event {
            if modifiers.shift || modifiers.control || modifiers.alt || modifiers.super_key {
                return false;
            }
            let vertical = self.axes.allows_y() && self.max_offset_y() > 0.0;
            let horizontal = self.axes.allows_x() && self.max_offset_x() > 0.0;
            if !vertical && !horizontal {
                return false;
            }
            let (offset, extent, maximum) = if vertical {
                (
                    self.offset_y,
                    self.viewport_size.height,
                    self.max_offset_y(),
                )
            } else {
                (self.offset_x, self.viewport_size.width, self.max_offset_x())
            };
            let covered = if vertical {
                self.covered_by_header()
            } else {
                0.0
            };
            let page = ((extent - covered) * 0.9).max(1.0);
            let next = match keycode {
                KeyCode::PageUp => offset - page,
                KeyCode::PageDown => offset + page,
                KeyCode::Home => 0.0,
                KeyCode::End => maximum,
                _ => return false,
            };
            let changed = if vertical {
                self.jump_to(self.offset_x, next)
            } else {
                self.jump_to(next, self.offset_y)
            };
            if changed {
                self.selection_scroll_pending = false;
            }
            return changed;
        }

        let (delta_x, delta_y, gesture_active, direct_touch, momentum_start) = match event {
            Event::Mouse(MouseEvent::Wheel {
                delta_x,
                delta_y,
                phase,
                ..
            }) => (
                *delta_x,
                *delta_y,
                matches!(phase, WheelPhase::Started | WheelPhase::Moved),
                false,
                false,
            ),
            Event::TouchGesture(crate::event::TouchGesture::Scroll {
                delta_x,
                delta_y,
                phase,
                ..
            }) => (
                *delta_x,
                *delta_y,
                matches!(
                    phase,
                    crate::event::GesturePhase::Started | crate::event::GesturePhase::Moved
                ),
                true,
                false,
            ),
            Event::TouchGesture(crate::event::TouchGesture::ScrollMomentum {
                delta_x,
                delta_y,
                phase,
                ..
            }) => (
                *delta_x,
                *delta_y,
                matches!(
                    phase,
                    crate::event::GesturePhase::Started | crate::event::GesturePhase::Moved
                ),
                true,
                matches!(phase, crate::event::GesturePhase::Started),
            ),
            _ => return false,
        };

        let old_scrollbar_active = self.scrollbar_active;

        let (scaled_x, scaled_y) = if direct_touch {
            (delta_x, delta_y)
        } else {
            let Event::Mouse(mouse) = event else {
                return false;
            };
            self.normalized_wheel_event(mouse)
        };
        let scrollable = (self.axes.allows_x() && self.max_offset_x() > 0.0)
            || (self.axes.allows_y() && self.max_offset_y() > 0.0);
        let by_x = if self.axes.allows_x() { scaled_x } else { 0.0 };
        let by_y = if self.axes.allows_y() { scaled_y } else { 0.0 };
        let glides = matches!(event, Event::Mouse(mouse) if turns_by_notches(mouse))
            && !ReduceMotion::current();
        let offset_changed = if glides {
            self.glide_by(-by_x, -by_y)
        } else {
            self.set_offset(self.offset_x - by_x, self.offset_y - by_y)
        };
        if offset_changed {
            self.selection_scroll_pending = false;
        }
        // A wheel gesture that this view leaves to another one does not end here.
        // Showing the bar for one that moves nothing would go unnoticed: only a
        // change that is returned below is painted.
        self.scrollbar_active = gesture_active
            && scrollable
            && (momentum_start || offset_changed || old_scrollbar_active);
        if let Event::Mouse(MouseEvent::Wheel {
            phase,
            source: ScrollSource::Trackpad | ScrollSource::Unknown | ScrollSource::Notches,
            ..
        }) = event
        {
            if matches!(phase, WheelPhase::Ended | WheelPhase::Cancelled) {
                self.axis_engaged = false;
            } else if offset_changed {
                self.axis_engaged = true;
            } else if *phase == WheelPhase::Started {
                self.axis_engaged = false;
            }
        }
        let scrollbar_deactivated = old_scrollbar_active && !self.scrollbar_active;
        offset_changed
            || scrollbar_deactivated
            || (momentum_start && !old_scrollbar_active && self.scrollbar_active)
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) {
        let horizontal_scrollable = self.axes.allows_x() && self.max_offset_x() > 0.0;
        let vertical_scrollable = self.axes.allows_y() && self.max_offset_y() > 0.0;
        let show_horizontal = self.should_show_scrollbar(horizontal_scrollable);
        let show_vertical = self.should_show_scrollbar(vertical_scrollable);
        if !show_horizontal && !show_vertical {
            return;
        }

        let color = self.scrollbar_color();
        let radius = style::metrics().scrollbar_thickness * 0.5;
        if show_horizontal && let Some(rect) = self.horizontal_scrollbar_rect(origin, show_vertical)
        {
            ctx.fill_rounded_rect(rect, radius, color);
        }
        if show_vertical && let Some(rect) = self.vertical_scrollbar_rect(origin, show_horizontal) {
            ctx.fill_rounded_rect(rect, radius, color);
        }
    }

    fn retained_overlay_primitives(
        &self,
        owner: crate::element::ElementId,
        origin: Point,
        clip: Option<LayerClip>,
        out: &mut [Option<LayerPrimitive>; 2],
    ) {
        *out = self.scrollbar_primitives(owner, origin, clip);
    }

    fn apply_scroll_offset(&mut self, children: &mut [Box<dyn Element>]) -> ScrollOffsetUpdate {
        if let Some(child) = children.first_mut() {
            child.set_position(self.content_position());
            let materialized = child.set_viewport_hint(self.visible_content());
            self.take_anchor(child.as_ref());
            let other_headers = children
                .get_mut(1)
                .is_some_and(|layer| layer.set_viewport_hint(Rect::default()));
            if materialized || other_headers {
                // Newly visible virtual rows have new paint content. Moving
                // the old retained scene alone leaves those rows blank.
                return ScrollOffsetUpdate::ChildrenChanged;
            }
        }
        ScrollOffsetUpdate::NeedsComposite
    }

    fn has_visual_animation(&self) -> bool {
        self.glide.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let before = self.shown_offset();
        self.glide.advance(elapsed);
        self.shown_offset() != before
    }

    fn finish_visual_animation(&mut self) -> bool {
        let before = self.shown_offset();
        self.glide.stop();
        self.shown_offset() != before
    }

    fn apply_view_scroll_offset(
        &mut self,
        children: &mut [Box<dyn Element>],
    ) -> ScrollOffsetUpdate {
        if !self.selection_scroll_pending
            || self.viewport_size.width <= 0.0
            || self.viewport_size.height <= 0.0
        {
            return ScrollOffsetUpdate::None;
        }
        let before = self.offset();
        self.ensure_selection_visible();
        if before == self.offset() {
            return ScrollOffsetUpdate::None;
        }
        self.apply_scroll_offset(children)
    }

    fn set_bottom_overlay_inset(&mut self, inset: f32) -> Option<bool> {
        if !self.axes.allows_y() {
            return None;
        }
        let inset = sanitize_non_negative(inset, 0.0);
        let changed = self.overlay_bottom_inset != inset;
        self.overlay_bottom_inset = inset;
        if changed && self.selection_target.is_some() {
            self.selection_scroll_pending = true;
        }
        Some(changed)
    }

    fn covered_top(&self) -> f32 {
        self.covered_by_header()
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn owns_child_viewport(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn finite_viewport_axis(min: f32, max: f32) -> f32 {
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

fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if !value.is_finite() {
        return min;
    }
    value.max(min).min(max.max(min))
}

fn sanitize_axis_lock_ratio(value: f32) -> f32 {
    if value.is_finite() {
        value.max(1.0)
    } else {
        DEFAULT_AXIS_LOCK_RATIO
    }
}

fn sanitize_non_negative(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}

fn default_scrollbar_opacity() -> f32 {
    0.55
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{ScrollSource, WheelPhase};

    use crate::view::View;
    use crate::views::Text;

    #[test]
    fn keyboard_pages_clamp_horizontal_offsets_and_ignore_modified_keys() {
        let view = ScrollView::new(Text::new("content"))
            .horizontal()
            .content_size(350.0, 60.0);
        let mut object = ScrollViewRenderObject::<Text>::from_view(&view);
        object.layout(LayoutConstraints::tight(100.0, 60.0));
        let key = |keycode, modifiers| Event::Keyboard(KeyEvent::Pressed { keycode, modifiers });
        for modifiers in [
            crate::event::KeyModifiers {
                shift: true,
                ..crate::event::KeyModifiers::empty()
            },
            crate::event::KeyModifiers {
                control: true,
                ..crate::event::KeyModifiers::empty()
            },
            crate::event::KeyModifiers {
                alt: true,
                ..crate::event::KeyModifiers::empty()
            },
            crate::event::KeyModifiers {
                super_key: true,
                ..crate::event::KeyModifiers::empty()
            },
        ] {
            assert!(!object.handle_event(&key(KeyCode::PageDown, modifiers), Phase::Bubble));
            assert_eq!(object.offset(), (0.0, 0.0));
        }
        let plain = crate::event::KeyModifiers::empty();
        assert!(!object.handle_event(&key(KeyCode::PageDown, plain), Phase::Capture));
        assert!(object.handle_event(&key(KeyCode::PageDown, plain), Phase::Bubble));
        assert_eq!(object.offset(), (90.0, 0.0));
        assert!(object.handle_event(&key(KeyCode::End, plain), Phase::Bubble));
        assert_eq!(object.offset(), (250.0, 0.0));
        assert!(!object.handle_event(&key(KeyCode::PageDown, plain), Phase::Bubble));
        assert!(object.handle_event(&key(KeyCode::PageUp, plain), Phase::Bubble));
        assert_eq!(object.offset(), (160.0, 0.0));
        assert!(object.handle_event(&key(KeyCode::Home, plain), Phase::Bubble));
        assert_eq!(object.offset(), (0.0, 0.0));
    }

    #[test]
    fn active_trackpad_axis_survives_diagonal_jitter_and_resets_after_the_gesture() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(300.0, 3000.0);
        let mut object = ScrollViewRenderObject::<Text>::from_view(&view);
        object.layout(LayoutConstraints::tight(100.0, 100.0));
        let event = |x, y, phase, source| {
            Event::Mouse(MouseEvent::Wheel {
                delta_x: x,
                delta_y: y,
                x: 10.0,
                y: 10.0,
                phase,
                source,
            })
        };
        assert!(object.handle_event(
            &event(0.0, -20.0, WheelPhase::Started, ScrollSource::Trackpad),
            Phase::Target
        ));
        for _ in 0..10 {
            assert!(object.handle_event(
                &event(4.0, -8.0, WheelPhase::Moved, ScrollSource::Trackpad),
                Phase::Target
            ));
        }
        assert_eq!(object.offset(), (0.0, 100.0));
        // Discrete wheels still use per-event axis matching.
        assert!(!object.handle_event(
            &event(4.0, -8.0, WheelPhase::Moved, ScrollSource::Wheel),
            Phase::Target
        ));
        object.handle_event(
            &event(0.0, 0.0, WheelPhase::Ended, ScrollSource::Trackpad),
            Phase::Target,
        );
        assert!(!object.handle_event(
            &event(4.0, -8.0, WheelPhase::Started, ScrollSource::Trackpad),
            Phase::Target
        ));
        assert_eq!(object.offset(), (0.0, 100.0));
        assert!(object.handle_event(
            &event(0.0, -20.0, WheelPhase::Moved, ScrollSource::Trackpad),
            Phase::Target
        ));
        object.handle_event(
            &event(0.0, 0.0, WheelPhase::Cancelled, ScrollSource::Trackpad),
            Phase::Target,
        );
        assert!(!object.handle_event(
            &event(4.0, -8.0, WheelPhase::Moved, ScrollSource::Trackpad),
            Phase::Target
        ));
    }

    #[test]
    fn content_follows_every_device_exactly_unless_a_view_chose_otherwise() {
        let moved = |view: ScrollView<Text>, source| {
            let mut object = ScrollViewRenderObject::<Text>::from_view(&view);
            object.layout(LayoutConstraints::tight(100.0, 100.0));
            for phase in [WheelPhase::Started, WheelPhase::Moved] {
                object.handle_event(
                    &Event::Mouse(MouseEvent::Wheel {
                        delta_x: 0.0,
                        delta_y: -32.0,
                        x: 10.0,
                        y: 10.0,
                        phase,
                        source,
                    }),
                    Phase::Target,
                );
            }
            object.offset().1
        };
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 3000.0);
        for source in [
            ScrollSource::Trackpad,
            ScrollSource::Unknown,
            ScrollSource::Wheel,
        ] {
            assert_eq!(moved(view.clone(), source), 64.0);
            assert_eq!(moved(view.clone().wheel_sensitivity(0.5), source), 32.0);
        }
    }

    #[test]
    fn wheel_content_direction_updates_vertical_offset_and_clamps() {
        let mut render_object = ScrollViewRenderObject::<Text>::new(
            ScrollAxis::Vertical,
            Some(Size::new(100.0, 300.0)),
            0.25,
        );
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -80.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 20.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -10_000.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 200.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: 80.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 180.0));
    }

    #[test]
    fn dominant_horizontal_wheel_locks_out_vertical_jitter() {
        let view = ScrollView::new(Text::new("content"))
            .axes(ScrollAxis::Both)
            .content_size(300.0, 300.0)
            .wheel_sensitivity(1.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -80.0,
                delta_y: -10.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (80.0, 0.0));
    }

    #[test]
    fn horizontal_wheel_direction_can_be_inverted_per_view() {
        let view = ScrollView::new(Text::new("content"))
            .axes(ScrollAxis::Both)
            .content_size(300.0, 100.0)
            .wheel_sensitivity(1.0)
            .horizontal_wheel_direction(ScrollWheelDirection::Inverted);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 100.0,
                delta_y: 0.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (100.0, 0.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -50.0,
                delta_y: 0.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (50.0, 0.0));
    }

    #[test]
    fn horizontal_only_ignores_vertical_wheel_delta() {
        let view = ScrollView::new(Text::new("content"))
            .horizontal()
            .wheel_sensitivity(1.0)
            .content_size(300.0, 300.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -80.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -8.0,
                delta_y: -40.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -28.0,
                delta_y: -24.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -4.0,
                delta_y: 0.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (4.0, 0.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -80.0,
                delta_y: -8.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (84.0, 0.0));
    }

    #[test]
    fn vertical_only_ignores_horizontal_wheel_delta() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(300.0, 300.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -80.0,
                delta_y: 0.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -40.0,
                delta_y: -8.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -24.0,
                delta_y: -28.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -4.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 4.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: -8.0,
                delta_y: -80.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 84.0));
    }

    #[test]
    fn wheel_at_scroll_edge_is_not_consumed_by_scroll_view_itself() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(100.0, 200.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: 40.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -100.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 100.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -40.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 100.0));
    }

    #[test]
    fn a_bound_offset_state_reads_wheel_scrolls_and_moves_the_content() {
        let offset = State::new(Point::ZERO);
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(100.0, 200.0)
            .scroll_offset_state(offset.clone());
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));
        assert_eq!(offset.get(), Point::ZERO);

        // Scrolling writes the state.
        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -40.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 40.0));
        assert_eq!(offset.get(), Point::new(0.0, 40.0));

        // Setting the state moves the content.
        offset.set(Point::new(0.0, 70.0));
        render_object.update(&view.clone());
        assert_eq!(render_object.offset(), (0.0, 70.0));

        // Past the end clamps, and the clamped value comes back.
        offset.set(Point::new(0.0, 1000.0));
        render_object.update(&view.clone());
        assert_eq!(render_object.offset(), (0.0, 100.0));
        assert_eq!(offset.get(), Point::new(0.0, 100.0));

        // And scrolling from there keeps writing it.
        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: 25.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(offset.get(), Point::new(0.0, 75.0));
    }

    #[test]
    fn non_scrollable_content_does_not_consume_wheel() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(100.0, 100.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        assert!(!render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -40.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 0.0));
    }

    #[test]
    fn native_keyboard_and_floating_overlay_do_not_double_count_bottom_space() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 2000.0);
        let mut render = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        render.set_bottom_overlay_inset(72.0);
        render.layout_with_children(LayoutConstraints::tight(100.0, 200.0), &mut children);
        assert_eq!(render.max_offset_y(), 1872.0);
        render.avoid_input_occlusion(
            Some(Rect::from_xywh(0.0, 100.0, 100.0, 100.0)),
            Some(Rect::from_xywh(0.0, 180.0, 1.0, 15.0)),
            true,
        );
        assert_eq!(render.bottom_overlay_inset(), 100.0);
        assert_eq!(render.max_offset_y(), 1900.0);
        assert_eq!(render.viewport_size(), Size::new(100.0, 200.0));
        render.avoid_input_occlusion(None, None, false);
        assert_eq!(render.bottom_overlay_inset(), 72.0);
        assert_eq!(render.max_offset_y(), 1872.0);
    }

    #[test]
    fn container_overlay_inset_preserves_authored_padding_and_reveals_last_item() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 2000.0)
            .content_bottom_inset(10.0)
            .scroll_to_index(Some(99), 20.0);
        let mut render = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        render.layout_with_children(LayoutConstraints::tight(100.0, 200.0), &mut children);
        assert_eq!(render.set_bottom_overlay_inset(72.0), Some(true));
        render.layout_with_children(LayoutConstraints::tight(100.0, 200.0), &mut children);
        assert_eq!(render.content_size().height, 2082.0);
        assert_eq!(render.offset().1, 1882.0);
        assert_eq!(render.set_bottom_overlay_inset(72.0), Some(false));
        assert_eq!(render.set_bottom_overlay_inset(0.0), Some(true));
        render.layout_with_children(LayoutConstraints::tight(100.0, 200.0), &mut children);
        assert_eq!(render.content_size().height, 2010.0);
        assert_eq!(render.offset().1, 1810.0);
    }

    #[test]
    fn selected_item_is_revealed_above_floating_overlay_with_explicit_content_size() {
        let view = ScrollView::new(Text::new("content"))
            .content_size(100., 2000.)
            .content_bottom_inset(40.)
            .scroll_to_index(Some(99), 20.);
        let mut render = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        render.layout_with_children(LayoutConstraints::tight(100., 100.), &mut children);
        assert_eq!(render.content_size().height, 2040.);
        assert_eq!(render.offset().1, 1940.);
        let wider_overlay = view.clone().content_bottom_inset(60.);
        assert!(matches!(
            render.update(&wider_overlay),
            crate::element::UpdateResult::Updated
        ));
        render.layout_with_children(LayoutConstraints::tight(100., 100.), &mut children);
        assert_eq!(render.content_size().height, 2060.);
        assert_eq!(render.offset().1, 1960.);
    }

    #[test]
    fn selection_scroll_target_reveals_partially_clipped_item() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 300.0)
            .scroll_to_index(Some(4), 50.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];

        render_object.layout_with_children(LayoutConstraints::tight(100.0, 100.0), &mut children);

        assert_eq!(render_object.offset(), (0.0, 150.0));
    }

    #[test]
    fn vertical_range_reveals_variable_sections_and_preserves_manual_scroll() {
        let view = ScrollView::new(Text::new("content"))
            .content_size(100.0, 600.0)
            .scroll_to_vertical_range(310.0, 390.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        let constraints = LayoutConstraints::tight(100.0, 100.0);
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (0.0, 290.0));
        render_object.set_offset(0.0, 200.0);
        render_object.update(&view);
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (0.0, 200.0));
        render_object.update(&view.scroll_to_vertical_range(40.0, 90.0));
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (0.0, 40.0));
    }

    #[test]
    fn horizontal_range_reveals_selection_and_preserves_manual_scroll_on_rebuild() {
        let view = ScrollView::new(Text::new("content"))
            .horizontal()
            .content_size(600.0, 100.0)
            .scroll_to_horizontal_range(310.0, 390.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        let constraints = LayoutConstraints::tight(100.0, 100.0);
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (290.0, 0.0));
        render_object.set_offset(200.0, 0.0);
        render_object.update(&view);
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (200.0, 0.0));
        render_object.update(&view.clone().scroll_to_horizontal_range(40.0, 90.0));
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (40.0, 0.0));
        render_object.update(&view.scroll_to_horizontal_range(570.0, 610.0));
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(
            render_object.offset(),
            (500.0, 0.0),
            "clamp to content extent"
        );
    }

    #[test]
    fn selection_reveal_uses_the_next_content_and_viewport_geometry() {
        let view = ScrollView::new(Text::new("content"))
            .horizontal()
            .content_size(300.0, 100.0)
            .scroll_to_horizontal_range(40.0, 90.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        let constraints = LayoutConstraints::tight(100.0, 100.0);
        render_object.layout_with_children(constraints, &mut children);

        let grown = view
            .content_size(600.0, 100.0)
            .scroll_to_horizontal_range(510.0, 590.0);
        assert!(matches!(
            render_object.update(&grown),
            crate::element::UpdateResult::Updated
        ));
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (490.0, 0.0));

        // This target fits in the old viewport. Parent layout then shrinks it.
        assert!(matches!(
            render_object.update(&grown.scroll_to_horizontal_range(520.0, 580.0)),
            crate::element::UpdateResult::NoChange
        ));
        render_object.layout_with_children(LayoutConstraints::tight(60.0, 100.0), &mut children);
        assert_eq!(render_object.offset(), (520.0, 0.0));
    }

    #[test]
    fn manual_scroll_cancels_pending_reveal_of_an_already_visible_range() {
        let view = ScrollView::new(Text::new("content"))
            .content_size(100.0, 600.0)
            .wheel_sensitivity(1.0)
            .scroll_to_vertical_range(40.0, 90.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        let constraints = LayoutConstraints::tight(100.0, 100.0);
        render_object.layout_with_children(constraints, &mut children);

        let next_view = view.scroll_to_vertical_range(50.0, 90.0);
        assert!(matches!(
            render_object.update(&next_view),
            crate::element::UpdateResult::NoChange
        ));
        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -200.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        assert_eq!(render_object.offset(), (0.0, 200.0));
        assert!(matches!(
            render_object.update(&next_view),
            crate::element::UpdateResult::NoChange
        ));
        render_object.layout_with_children(constraints, &mut children);
        assert_eq!(render_object.offset(), (0.0, 200.0));
    }

    #[test]
    fn selection_scroll_state_preserves_offset_when_new_item_is_visible() {
        let selected = State::new(Some(4));
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 300.0)
            .scroll_to_index_state(selected.clone(), 50.0);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        let mut children = alloc::vec![Text::new("content").create_element()];
        render_object.layout_with_children(LayoutConstraints::tight(100.0, 100.0), &mut children);
        render_object.set_offset(0.0, 100.0);

        selected.set(Some(3));
        let next_view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 300.0)
            .scroll_to_index_state(selected, 50.0);
        assert!(matches!(
            render_object.update(&next_view),
            crate::element::UpdateResult::NoChange
        ));
        render_object.layout_with_children(LayoutConstraints::tight(100.0, 100.0), &mut children);

        assert_eq!(render_object.offset(), (0.0, 100.0));
    }

    #[test]
    fn non_matching_inner_axis_lets_outer_scroll_view_handle_wheel() {
        let inner_view = ScrollView::new(Text::new("inner"))
            .horizontal()
            .wheel_sensitivity(1.0)
            .content_size(300.0, 300.0);
        let outer_view = ScrollView::new(Text::new("outer"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(100.0, 300.0);
        let mut inner = ScrollViewRenderObject::<Text>::from_view(&inner_view);
        let mut outer = ScrollViewRenderObject::<Text>::from_view(&outer_view);
        inner.layout(LayoutConstraints::tight(100.0, 100.0));
        outer.layout(LayoutConstraints::tight(100.0, 100.0));

        let wheel = Event::Mouse(MouseEvent::Wheel {
            delta_x: -8.0,
            delta_y: -40.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        });

        assert!(!inner.handle_event(&wheel, Phase::Target));
        assert_eq!(inner.offset(), (0.0, 0.0));

        assert!(outer.handle_event(&wheel, Phase::Bubble));
        assert_eq!(outer.offset(), (0.0, 40.0));
    }

    #[test]
    fn wheel_can_bubble_past_multiple_non_matching_scroll_axes() {
        let inner_view = ScrollView::new(Text::new("inner"))
            .horizontal()
            .wheel_sensitivity(1.0)
            .content_size(300.0, 100.0);
        let middle_view = ScrollView::new(Text::new("middle"))
            .horizontal()
            .wheel_sensitivity(1.0)
            .content_size(300.0, 100.0);
        let outer_view = ScrollView::new(Text::new("outer"))
            .vertical()
            .wheel_sensitivity(1.0)
            .content_size(100.0, 300.0);
        let mut inner = ScrollViewRenderObject::<Text>::from_view(&inner_view);
        let mut middle = ScrollViewRenderObject::<Text>::from_view(&middle_view);
        let mut outer = ScrollViewRenderObject::<Text>::from_view(&outer_view);
        inner.layout(LayoutConstraints::tight(100.0, 100.0));
        middle.layout(LayoutConstraints::tight(100.0, 100.0));
        outer.layout(LayoutConstraints::tight(100.0, 100.0));

        let wheel = Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -32.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        });

        assert!(!inner.handle_event(&wheel, Phase::Target));
        assert!(!middle.handle_event(&wheel, Phase::Bubble));
        assert!(outer.handle_event(&wheel, Phase::Bubble));
        assert_eq!(outer.offset(), (0.0, 32.0));
    }

    #[test]
    fn always_visible_scrollbar_paints_for_scrollable_axis() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 300.0)
            .scrollbar_visibility(ScrollbarVisibility::Always);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        let mut ctx = PaintContext::new();
        render_object.paint_overlay(&mut ctx, Point::ZERO);
        assert_eq!(ctx.commands().len(), 1);
    }

    #[test]
    fn scrollbar_does_not_paint_when_content_fits() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 100.0)
            .scrollbar_visibility(ScrollbarVisibility::Always);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        let mut ctx = PaintContext::new();
        render_object.paint_overlay(&mut ctx, Point::ZERO);
        assert!(ctx.commands().is_empty());
    }

    #[test]
    fn while_scrolling_scrollbar_tracks_wheel_phase() {
        let view = ScrollView::new(Text::new("content"))
            .vertical()
            .content_size(100.0, 300.0)
            .scrollbar_visibility(ScrollbarVisibility::WhileScrolling);
        let mut render_object = ScrollViewRenderObject::<Text>::from_view(&view);
        render_object.layout(LayoutConstraints::tight(100.0, 100.0));

        let mut ctx = PaintContext::new();
        render_object.paint_overlay(&mut ctx, Point::ZERO);

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -40.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        render_object.paint_overlay(&mut ctx, Point::ZERO);

        assert!(render_object.handle_event(
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: 0.0,
                x: 10.0,
                y: 10.0,
                phase: WheelPhase::Ended,
                source: ScrollSource::Trackpad,
            }),
            Phase::Target,
        ));
        let mut ended_ctx = PaintContext::new();
        render_object.paint_overlay(&mut ended_ctx, Point::ZERO);
    }
    #[test]
    fn text_input_reveal_preserves_authored_inset_and_leading_scroll_limit() {
        let view = ScrollView::new(crate::views::Rectangle::new())
            .vertical()
            .content_size(100.0, 100.0)
            .content_bottom_inset(20.0);
        let mut object = ScrollViewRenderObject::from_view(&view);
        object.layout(LayoutConstraints::tight(100.0, 100.0));
        // No negative scrolling is introduced for leading-edge occlusion.
        assert!(!object.reveal_text_input(Some((
            Rect::from_xywh(2.0, 2.0, 1.0, 12.0),
            Rect::from_xywh(20.0, 20.0, 80.0, 80.0),
        ))));
        assert_eq!(object.offset(), (0.0, 0.0));
        assert!(object.reveal_text_input(Some((
            Rect::from_xywh(2.0, 90.0, 1.0, 10.0),
            Rect::from_xywh(0.0, 0.0, 100.0, 50.0),
        ))));
        assert_eq!(object.offset().1, 50.0);
        assert_eq!(object.content_bottom_inset, 20.0);
        assert_eq!(object.content_size.height, 120.0);
        object.selection_scroll_pending = true;
        assert!(object.reveal_text_input(None));
        assert_eq!(object.offset().1, 20.0);
        assert!(
            object.selection_scroll_pending,
            "restoration must not discard an authored pending target"
        );
        assert_eq!(object.text_input_allowance, Size::ZERO);
    }

    #[test]
    fn caret_and_scroll_indicators_respect_unconsumed_system_edges() {
        use crate::geometry::EdgeInsets;
        let mut render = ScrollViewRenderObject::<crate::views::Rectangle>::new(
            ScrollAxis::Both,
            Some(Size::new(1200., 1200.)),
            1.,
        );
        render.set_safe_area_insets(EdgeInsets::new(13., 47., 17., 29.));
        render.layout(LayoutConstraints::tight(400., 800.));
        assert!(render.reveal_text_input(Some((
            Rect::from_xywh(390., 775., 1., 20.),
            Rect::from_xywh(0., 0., 400., 800.)
        ))));
        assert_eq!(render.offset(), (8., 24.));
        let safe = Rect::from_xywh(13., 47., 370., 724.);
        for indicator in [
            render.horizontal_scrollbar_rect(Point::ZERO, true),
            render.vertical_scrollbar_rect(Point::ZERO, true),
        ]
        .into_iter()
        .flatten()
        {
            assert!(
                indicator.left() >= safe.left()
                    && indicator.top() >= safe.top()
                    && indicator.right() <= safe.right()
                    && indicator.bottom() <= safe.bottom()
            );
        }
    }
}

#[cfg(test)]
#[path = "scroll_content_tests.rs"]
mod content_tests;
