//! Element trait - the core runtime component abstraction
//!
//! Elements are the actual runtime objects that get mounted, laid out, and rendered.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

use crate::geometry::{Point, Rect, Size};
use crate::pipeline::MountContext;
use crate::view::{View, ViewKey};

use super::id::ElementId;

/// Implemented by the elements of this library.
pub trait Sealed {}

/// Stable content identity and its origin within a scrolling content element.
#[derive(Clone, Debug)]
pub struct ScrollAnchor {
    pub key: ViewKey,
    pub position: Point,
}

/// Result of an Element update operation
///
/// Indicates whether the Element was updated, replaced, or unchanged
/// after attempting to reconcile with a new View.
pub enum UpdateResult {
    /// Properties were updated (Element reused)
    Updated,
    /// Element was replaced (new Element created)
    Replaced,
    /// No changes detected (Element unchanged)
    NoChange,
}

/// Layout constraints for Elements
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LayoutConstraints {
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    pub max_height: f32,
}

/// Per-window size limits.
///
/// `None` means "unset".
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct WindowSizeLimits {
    pub min: Option<Size>,
    pub max: Option<Size>,
    pub resizable: bool,
}

/// Text-input state exposed by focused editable elements.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TextInputElementState {
    /// Retained editor identity, assigned by the element tree at the platform boundary.
    pub editor_id: Option<ElementId>,
    /// Editable bounds: local in elements; window-relative and intersected with
    /// ancestor clips at the platform boundary. Empty when fully clipped.
    pub input_rect: Rect,
    /// Caret rectangle in element-local coordinates.
    pub cursor_rect: Rect,
    /// Text surrounding the caret that is exposed to the platform IME.
    pub surrounding_text: String,
    /// Byte offset of the caret within `surrounding_text`.
    pub cursor_byte: u32,
    /// Byte offset of the selection anchor within `surrounding_text`.
    pub anchor_byte: u32,
    /// Whether focus may automatically show a software keyboard. This does not
    /// disable hardware keyboard input, selection, IME, or an explicit panel request.
    pub automatic_software_keyboard: bool,
}

impl TextInputElementState {
    /// An editor with these bounds, no text, and the caret at their origin.
    ///
    /// Focus may show a software keyboard.
    pub const fn new(bounds: Rect) -> Self {
        Self {
            editor_id: None,
            input_rect: bounds,
            cursor_rect: Rect::new(bounds.origin, Size::ZERO),
            surrounding_text: String::new(),
            cursor_byte: 0,
            anchor_byte: 0,
            automatic_software_keyboard: true,
        }
    }
}

impl WindowSizeLimits {
    /// A window that cannot be resized.
    pub const fn fixed(size: Size) -> Self {
        Self {
            min: Some(size),
            max: Some(size),
            resizable: false,
        }
    }

    /// A window between two sizes. `None` sets no limit.
    ///
    /// Unlike with `WindowSizeLimits::default()`, the window can be resized.
    pub const fn between(min: Option<Size>, max: Option<Size>) -> Self {
        Self {
            min,
            max,
            resizable: true,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }

    pub fn to_u32_limits(self) -> (u32, u32, u32, u32) {
        let min_width = self.min.map(|size| size.width.max(0.0) as u32).unwrap_or(0);
        let min_height = self
            .min
            .map(|size| size.height.max(0.0) as u32)
            .unwrap_or(0);
        let max_width = self.max.map(|size| size.width.max(0.0) as u32).unwrap_or(0);
        let max_height = self
            .max
            .map(|size| size.height.max(0.0) as u32)
            .unwrap_or(0);
        (min_width, min_height, max_width, max_height)
    }
}

impl LayoutConstraints {
    /// Whether these differ at most in width, height or both.
    pub(crate) fn is_same_except(self, other: Self, (width, height): (bool, bool)) -> bool {
        (width || (self.min_width, self.max_width) == (other.min_width, other.max_width))
            && (height
                || (self.min_height, self.max_height) == (other.min_height, other.max_height))
    }

    pub const fn new(min_width: f32, max_width: f32, min_height: f32, max_height: f32) -> Self {
        Self {
            min_width,
            max_width,
            min_height,
            max_height,
        }
    }

    /// Create tight constraints (exact size)
    pub const fn tight(width: f32, height: f32) -> Self {
        Self {
            min_width: width,
            max_width: width,
            min_height: height,
            max_height: height,
        }
    }

    /// Create unconstrained constraints (0 to infinity)
    pub const fn unconstrained() -> Self {
        Self {
            min_width: 0.0,
            max_width: f32::INFINITY,
            min_height: 0.0,
            max_height: f32::INFINITY,
        }
    }

    /// Create loose constraints (0 to specified max)
    pub const fn loose(max_width: f32, max_height: f32) -> Self {
        Self {
            min_width: 0.0,
            max_width,
            min_height: 0.0,
            max_height,
        }
    }

    /// Check if width is constrained to a specific value
    pub fn is_tight_width(&self) -> bool {
        self.min_width == self.max_width
    }

    /// Check if height is constrained to a specific value
    pub fn is_tight_height(&self) -> bool {
        self.min_height == self.max_height
    }

    /// Check if both dimensions are tight
    pub fn is_tight(&self) -> bool {
        self.is_tight_width() && self.is_tight_height()
    }

    /// The height to share out: the limit, or with no limit the height that has
    /// to be filled. Scrolled content gets the latter, so that a spacer or a
    /// nested list still fills the viewport while everything fits.
    pub(crate) fn height_to_fill(&self) -> f32 {
        if self.max_height.is_finite() {
            self.max_height
        } else {
            self.min_height
        }
    }

    /// The width to share out; see [`Self::height_to_fill`].
    pub(crate) fn width_to_fill(&self) -> f32 {
        if self.max_width.is_finite() {
            self.max_width
        } else {
            self.min_width
        }
    }

    /// Whether the height has a lower limit only, as in a vertical ScrollView.
    pub(crate) fn grows_height(&self) -> bool {
        self.max_height == f32::INFINITY && self.min_height > 0.0
    }

    /// Whether the width has a lower limit only, as in a horizontal ScrollView.
    pub(crate) fn grows_width(&self) -> bool {
        self.max_width == f32::INFINITY && self.min_width > 0.0
    }

    /// Constrain a size to fit within these constraints
    ///
    /// A minimum above the maximum wins.
    pub fn constrain(&self, size: Size) -> Size {
        size.constrain(
            Size::new(self.min_width, self.min_height),
            Size::new(self.max_width, self.max_height),
        )
    }
}

/// Core Element trait - runtime objects in the element tree
///
/// Elements are mutable and handle layout, rendering, and event handling.
/// They are created by Views and managed by the ElementTree.
///
/// Other crates call the methods, but cannot implement the trait: a type that
/// hands on to another element would miss each method added later. Use a
/// modifier, a [`ComponentElement`](super::ComponentElement) or a
/// [`RenderObject`](super::RenderObject) instead.
///
/// ```compile_fail,E0277
/// use scarlet_ui_core::element::Element;
///
/// struct Forwarding(Box<dyn Element>);
///
/// impl Element for Forwarding {
///     // ...
/// }
/// ```
pub trait Element: Sealed {
    /// Advance a registered visual property animation without rebuilding Views.
    #[doc(hidden)]
    fn advance_visual_animation(&mut self, _elapsed: core::time::Duration) -> bool {
        false
    }

    /// Resolve a visual animation to its model target when motion is cancelled.
    #[doc(hidden)]
    fn finish_visual_animation(&mut self) -> bool {
        false
    }

    /// Receive unconsumed safe-area reservations from the parent layout scope.
    /// Custom elements that create children during layout should retain this
    /// value and deliver it to those children before laying them out.
    fn set_safe_area_insets(&mut self, insets: crate::geometry::EdgeInsets) {
        let child_insets = if let Some(render) = self.render_object_mut() {
            render.set_safe_area_insets(insets);
            render.child_safe_area_insets(insets)
        } else {
            insets
        };
        for child in self.children_mut() {
            child.set_safe_area_insets(child_insets);
        }
    }

    /// Get the unique ID of this Element
    fn id(&self) -> ElementId;

    /// Get the type name of this Element for debugging
    fn type_name(&self) -> &str {
        "Element"
    }

    /// Return the key of the View currently represented by this Element.
    fn view_key(&self) -> Option<&ViewKey> {
        None
    }

    /// Get detailed type information for debugging
    ///
    /// Returns a String with detailed type information.
    /// Default implementation calls type_name(), but concrete types
    /// can override to provide more detailed information.
    #[doc(hidden)]
    fn type_name_debug(&self) -> alloc::string::String {
        alloc::string::String::from(self.type_name())
    }

    /// Get this Element as Any for downcasting
    fn as_any(&self) -> &dyn Any;

    /// Get this Element as Any mut for downcasting (mutable)
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// Whether children are independently retained virtual items.
    #[doc(hidden)]
    fn retains_virtual_items(&self) -> bool {
        false
    }

    /// Whether scrolling can affect virtual children or keyed anchors. Custom
    /// elements conservatively participate; ordinary retained controls cache
    /// this structural property and need no per-scroll viewport traversal.
    #[doc(hidden)]
    fn has_scroll_dependencies(&self) -> bool {
        true
    }

    /// Whether this or anything below it takes viewport hints. Those with none
    /// are passed over when their surroundings scroll.
    #[doc(hidden)]
    fn takes_viewport_hint(&self) -> bool {
        self.has_scroll_dependencies()
    }

    /// Whether a select, whose open list lies over everything else, can be this
    /// or below it.
    #[doc(hidden)]
    fn holds_select(&self) -> bool {
        true
    }

    /// Whether something that reads preferences can be this or below it.
    #[doc(hidden)]
    fn holds_preference_readers(&self) -> bool {
        true
    }

    /// Whether something that gives preferences can be this or below it.
    #[doc(hidden)]
    fn holds_preference_writers(&self) -> bool {
        true
    }

    /// Bring what shows preferences up to date. Returns whether anything below
    /// was laid out for that.
    #[doc(hidden)]
    fn resolve_preferences(
        &mut self,
        result: &mut crate::views::preference::ResolvePreferences,
    ) -> bool {
        // What leaves stays as it was.
        if !self.holds_preference_readers() || self.is_leaving() {
            return false;
        }
        crate::views::preference::count_visit();
        let mut changed = false;
        for child in self.visit_children_mut() {
            changed |= child.resolve_preferences(result);
        }
        if changed {
            self.invalidate_layout();
        }
        changed
    }

    /// Select a keyed visible item. Nested scrolling viewports are isolated.
    #[doc(hidden)]
    fn scroll_anchor(&self, viewport: Rect) -> Option<ScrollAnchor> {
        if !self.has_scroll_dependencies() {
            return None;
        }
        if self
            .render_object()
            .is_some_and(|object| object.owns_child_viewport())
        {
            return None;
        }
        if let Some(key) = self.view_key() {
            return Some(ScrollAnchor {
                key: key.clone(),
                position: Point::ZERO,
            });
        }
        for child in &self.children()[self.children_near(viewport)] {
            let position = child.position();
            let size = child.bounds().size;
            if position.x + size.width <= viewport.origin.x
                || position.y + size.height <= viewport.origin.y
                || position.x >= viewport.origin.x + viewport.size.width
                || position.y >= viewport.origin.y + viewport.size.height
            {
                continue;
            }
            let local = Rect::new(
                Point::new(
                    viewport.origin.x - position.x,
                    viewport.origin.y - position.y,
                ),
                viewport.size,
            );
            if let Some(mut anchor) = child.scroll_anchor(local) {
                anchor.position.x += position.x;
                anchor.position.y += position.y;
                return Some(anchor);
            }
        }
        None
    }
    /// Resolve a key after the model/layout changed. Virtual collections can
    /// override this to find an offscreen item without building its view.
    #[doc(hidden)]
    fn resolve_scroll_anchor(&self, key: &ViewKey) -> Option<Point> {
        if self
            .render_object()
            .is_some_and(|object| object.owns_child_viewport())
        {
            return None;
        }
        if self.view_key() == Some(key) {
            return Some(Point::ZERO);
        }
        for child in self.children() {
            if let Some(point) = child.resolve_scroll_anchor(key) {
                return Some(Point::new(
                    point.x + child.position().x,
                    point.y + child.position().y,
                ));
            }
        }
        None
    }

    /// The keyed item that is at the top of what a scroll view shows, and what
    /// holds it, as others can have items with the same keys.
    ///
    /// There is none where something without a key is above it: that would move
    /// when what is between them grows, although it is what is being looked at.
    #[doc(hidden)]
    fn scroll_anchor_within(&self, viewport: Rect) -> Option<(ElementId, ScrollAnchor)> {
        if !self.has_scroll_dependencies()
            || (self.render_object()).is_some_and(|object| object.owns_child_viewport())
        {
            return None;
        }
        if self.retains_virtual_items() {
            return Some((self.id(), self.scroll_anchor(viewport)?));
        }
        let mut covered = f32::INFINITY;
        for child in &self.children()[self.children_near(viewport)] {
            let (position, size) = (child.position(), child.bounds().size);
            let bottom = position.y + size.height;
            if position.x + size.width <= viewport.left()
                || bottom <= viewport.top()
                || position.x >= viewport.right()
                || position.y >= viewport.bottom()
                || position.y >= covered
            {
                continue;
            }
            let found = if let Some(key) = child.view_key() {
                let position = Point::ZERO;
                let key = key.clone();
                Some((self.id(), ScrollAnchor { key, position }))
            } else {
                let origin = Point::new(viewport.left() - position.x, viewport.top() - position.y);
                child.scroll_anchor_within(Rect::new(origin, viewport.size))
            };
            if let Some((holder, mut anchor)) = found {
                anchor.position.x += position.x;
                anchor.position.y += position.y;
                return Some((holder, anchor));
            }
            if size.height > 0.0 {
                covered = covered.min(bottom);
            }
        }
        None
    }

    /// Where an item that `scroll_anchor_within` found is now.
    #[doc(hidden)]
    fn resolve_scroll_anchor_within(&self, holder: ElementId, key: &ViewKey) -> Option<Point> {
        if self.id() == holder {
            if self.retains_virtual_items() {
                return self.resolve_scroll_anchor(key);
            }
            return (self.children().iter())
                .find(|child| child.view_key() == Some(key))
                .map(|child| child.position());
        }
        if (self.render_object()).is_some_and(|object| object.owns_child_viewport()) {
            return None;
        }
        self.children().iter().find_map(|child| {
            let found = child.resolve_scroll_anchor_within(holder, key)?;
            let position = child.position();
            Some(Point::new(found.x + position.x, found.y + position.y))
        })
    }

    /// Whether this child takes part in its parent's layout. Children that are
    /// animating out and optional views without content do not.
    #[doc(hidden)]
    fn occupies_layout(&self) -> bool {
        true
    }

    /// Whether a layout has already given this child a position worth animating
    /// from.
    #[doc(hidden)]
    fn has_layout_position(&self) -> bool {
        self.last_layout_constraints().is_some()
    }

    /// Whether this child was removed and only finishes its exit transition. It
    /// is painted but receives no input or focus.
    #[doc(hidden)]
    fn is_leaving(&self) -> bool {
        false
    }

    /// Whether the exit of a leaving child has ended.
    #[doc(hidden)]
    fn removal_finished(&self) -> bool {
        false
    }

    /// Start an insertion transition after being mounted as a new child.
    #[doc(hidden)]
    fn begin_insertion(&mut self) {}

    /// Start an exit transition instead of being unmounted. Returning false asks
    /// the parent to unmount immediately.
    #[doc(hidden)]
    fn begin_removal(&mut self) -> bool {
        false
    }

    /// Return from an unfinished exit because the view was inserted again.
    #[doc(hidden)]
    fn cancel_removal(&mut self) {}

    /// Unmount children whose exit has ended; returns whether any was released.
    #[doc(hidden)]
    fn release_removed_children(&mut self) -> bool {
        false
    }

    /// Whether descendants can currently draw outside this element's bounds
    /// because of a presentation property.
    #[doc(hidden)]
    fn presentation_affects_subtree_bounds(&self) -> bool {
        self.render_object()
            .is_some_and(|object| object.presentation_affects_subtree_bounds())
    }

    /// Get child Elements
    fn children(&self) -> &[Box<dyn Element>];

    /// Get mutable child Elements
    fn children_mut(&mut self) -> &mut [Box<dyn Element>];

    /// The same for a walk that replaces no child and changes nothing that a
    /// layout depends on without reporting it.
    #[doc(hidden)]
    fn visit_children_mut(&mut self) -> &mut [Box<dyn Element>] {
        self.children_mut()
    }

    /// Whether this shows `view` and notices by itself when any of the
    /// listenables of `view` changes.
    #[doc(hidden)]
    fn follows(&self, _view: &dyn View) -> bool {
        false
    }

    /// Update this Element from a new View
    ///
    /// Called when a View changes due to State updates.
    /// Returns UpdateResult indicating whether the Element was updated,
    /// replaced, or unchanged.
    #[doc(hidden)]
    fn update(&mut self, new_view: &dyn View) -> UpdateResult;

    /// Rebuild this Element from its stored View
    ///
    /// Called when the Element is marked dirty due to State changes.
    /// Component and render elements build fresh child View descriptions and
    /// reconcile them with their retained child Elements. A compatible child
    /// is updated in place; only an incompatible child is replaced.
    ///
    /// Returns UpdateResult indicating whether the Element was rebuilt,
    /// replaced, or unchanged.
    #[doc(hidden)]
    fn rebuild(&mut self) -> UpdateResult;

    /// Mount the Element into the tree
    ///
    /// Called when the Element is first added to the tree.
    /// Subscribers should be set up here.
    #[doc(hidden)]
    fn mount(&mut self, _ctx: &MountContext) {}

    /// Unmount the Element from the tree
    ///
    /// Called when the Element is removed from the tree.
    /// Clean up resources here.
    #[doc(hidden)]
    fn unmount(&mut self) {}

    /// Layout the Element and return its size
    ///
    /// parent_size is the available space from the parent.
    fn layout(&mut self, constraints: LayoutConstraints) -> Size;

    /// Announce that the parent is about to lay out this element, once or by
    /// offering it different spaces in turn.
    #[doc(hidden)]
    fn begin_layout(&mut self) {}

    /// Whether this is text, or a stack that has no child to give more width or
    /// height to. A fixed frame around it then leaves it at the size of its content.
    #[doc(hidden)]
    fn hugs_content(&self) -> (bool, bool) {
        (false, false)
    }

    /// Tell whether every change below is reported by [`Self::invalidate_layout`]
    /// before a layout. If so, the last one can be kept.
    #[doc(hidden)]
    fn set_layout_reuse(&mut self, _reuse: bool) {}

    /// Something in this element or below it needs a layout.
    #[doc(hidden)]
    fn invalidate_layout(&mut self) {}

    /// Whether the last layout is also the one for these constraints, which
    /// are then taken over. Without certainty, nothing changes.
    #[doc(hidden)]
    fn keeps_layout(&mut self, _constraints: LayoutConstraints) -> bool {
        false
    }

    /// The pass of the last layout that was not answered by an earlier one.
    /// Without layouts since then and other reports, everything below is as it
    /// was. `None` if that is unknown, or if a layout is due.
    #[doc(hidden)]
    fn layout_pass(&self) -> Option<u32> {
        None
    }

    /// Whether nothing at or below this element did more in its last layout than
    /// [`RenderObject::has_plain_layout`](crate::element::RenderObject)
    /// allows. False if a layout is due.
    #[doc(hidden)]
    fn has_plain_layout(&self) -> bool {
        false
    }

    /// Whether a point outside of the bounds of this element can hit neither it
    /// nor anything below it. False if that is not certain.
    #[doc(hidden)]
    fn keeps_hits_inside(&self) -> bool {
        false
    }

    /// The range outside of which no child has bounds that touch `area`, which is
    /// given in the coordinates of the children.
    #[doc(hidden)]
    fn children_near(&self, _area: Rect) -> core::ops::Range<usize> {
        0..self.children().len()
    }

    /// The pass in which something at or below this element was last reported as
    /// changed. `None` if a layout can have changed more than sizes.
    #[doc(hidden)]
    fn reported_pass(&self) -> Option<u32> {
        None
    }

    /// Whether the last layout offered different spaces in turn. The last of
    /// them can then follow from the size chosen for an earlier one.
    #[doc(hidden)]
    fn was_offered_repeatedly(&self) -> bool {
        false
    }

    /// Lay out the child at `index` again after a change below it. Return
    /// whether this element and its other children stay as they are. Unless it
    /// is certain that they do, this element needs a layout.
    #[doc(hidden)]
    fn relayout_child(&mut self, _index: usize) -> Option<bool> {
        None
    }

    /// Return the last layout constraints used for this element, if tracked.
    #[doc(hidden)]
    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        None
    }

    /// Set the last layout constraints for this element.
    #[doc(hidden)]
    fn set_last_layout_constraints(&mut self, _constraints: LayoutConstraints) {}

    /// Get the current position of this Element
    fn position(&self) -> Point {
        Point::ZERO
    }

    /// Set the position of this Element
    fn set_position(&mut self, _position: Point) {}

    /// Provide a content-local viewport hint to virtualized descendants.
    ///
    /// Scroll containers call this when the visible content rect changes so
    /// lazy containers can materialize only the children near the viewport.
    #[doc(hidden)]
    fn set_viewport_hint(&mut self, _viewport: Rect) -> bool {
        false
    }

    /// Get the current bounds of this Element
    fn bounds(&self) -> Rect {
        Rect {
            origin: self.position(),
            size: Size::ZERO, // Subclasses should override
        }
    }

    /// Hit test - check if a point is within this Element
    fn hit_test(&self, point: Point) -> bool {
        self.bounds().contains(point)
    }

    /// What surrounds this element, which its render object can read while it
    /// draws. `None` for elements that do not know.
    #[doc(hidden)]
    fn environment(&self) -> Option<&crate::environment::Values> {
        None
    }

    /// Get the RenderObject for this Element (if any)
    ///
    /// Elements that wrap RenderObjects (e.g., RenderElement) should return
    /// a reference here so the render tree can be built.
    fn render_object(&self) -> Option<&dyn super::render::RenderObject> {
        None
    }

    /// Get the RenderObject mutably for this Element (if any)
    fn render_object_mut(&mut self) -> Option<&mut dyn super::render::RenderObject> {
        None
    }

    /// Handle input events
    ///
    /// Returns true if the event was handled.
    ///
    /// The phase parameter indicates which phase of event dispatch is occurring:
    /// - Capture: Event is traveling from root to target
    /// - Target: Event is at the target element
    /// - Bubble: Event is traveling from target back to root
    #[doc(hidden)]
    fn handle_event(&mut self, _event: &crate::event::Event, _phase: crate::event::Phase) -> bool {
        false
    }

    /// Take a gesture that was recognized for this element.
    #[doc(hidden)]
    fn handle_gesture(&mut self, _gesture: &crate::event::GestureInput) -> bool {
        false
    }

    /// Timing requested by a press-activated repeating control.
    #[doc(hidden)]
    fn press_repeat_timing(&self) -> Option<(core::time::Duration, core::time::Duration)> {
        None
    }

    /// Invoke the action owned by a press-activated repeating control.
    #[doc(hidden)]
    fn invoke_press_repeat(&self) -> bool {
        false
    }

    /// Take window action if available
    ///
    /// Called after handle_event if it returned true.
    /// Returns Some(WindowEvent) if the element wants to request a window action.
    /// Default implementation returns None.
    #[doc(hidden)]
    fn take_window_action(&mut self) -> Option<crate::event::WindowEvent> {
        None
    }

    /// Flex factor for space distribution in stacks
    ///
    /// - `0` (default): the element is laid out at its natural size
    /// - `>0`: the element participates in distributing remaining space in VStack/HStack
    fn flex_factor(&self) -> u32 {
        0
    }

    /// Whether a captured pointer drag needs timed updates (for example, text
    /// selection scrolling while the pointer is held outside the viewport).
    #[doc(hidden)]
    fn pointer_drag_needs_animation(&self) -> bool {
        false
    }

    /// Advance a captured pointer drag; return whether visible state changed.
    #[doc(hidden)]
    fn advance_pointer_drag(&mut self, _elapsed: core::time::Duration) -> bool {
        false
    }

    /// Get window information if this Element represents a Window
    ///
    /// Returns window information if this element is a window.
    #[doc(hidden)]
    fn get_window_info(&self) -> Option<crate::views::WindowInfo> {
        None
    }

    /// Whether this is a window, which [`Self::get_window_info`] describes.
    #[doc(hidden)]
    fn is_window(&self) -> bool {
        self.get_window_info().is_some()
    }

    /// Replace the layers this window presents above its content, in order from
    /// back to front. Returns false, leaving `views` alone, for other elements.
    #[doc(hidden)]
    fn set_modal_views(&mut self, _views: &mut Vec<Box<dyn View>>) -> bool {
        false
    }

    /// The layers last set with [`Self::set_modal_views`], and leaving ones.
    #[doc(hidden)]
    fn modal_layers_mut(&mut self) -> &mut [Box<dyn Element>] {
        &mut []
    }

    /// Children before this index are covered by a modal: they stay visible but
    /// take no keyboard focus or popup input and are hidden from assistive
    /// technology. Zero unless this is a window presenting a modal.
    #[doc(hidden)]
    fn modal_start(&self) -> usize {
        0
    }

    /// Get per-window size limits if this element represents a Window.
    #[doc(hidden)]
    fn get_window_size_limits(&self) -> Option<WindowSizeLimits> {
        None
    }

    /// The key under which this window keeps its size and position.
    #[doc(hidden)]
    fn remembered_frame(&self) -> Option<String> {
        None
    }

    /// Reveal a caret inside a visible local viewport, or restore with `None`.
    #[doc(hidden)]
    fn reveal_text_input(&mut self, _request: Option<(Rect, Rect)>) -> bool {
        false
    }

    /// Describe this element to assistive technology, apart from its children.
    /// Called only while such technology is active.
    fn accessibility(&self) -> Option<crate::accessibility::AccessibilityInfo> {
        self.render_object()
            .and_then(|object| object.accessibility())
    }

    /// Carry out an action offered by [`Self::accessibility`], for the element
    /// (part zero) or one of its parts. Return whether anything was done.
    #[doc(hidden)]
    fn perform_accessibility_action(
        &mut self,
        part: u32,
        action: &crate::accessibility::AccessibilityAction,
    ) -> bool {
        self.render_object_mut()
            .is_some_and(|object| object.perform_accessibility_action(part, action))
    }

    /// Get text-input state if this element is the focused editable control.
    /// Editable snapshot for standard clipboard actions, including unfocused editors.
    #[doc(hidden)]
    fn text_edit_state(&self) -> Option<crate::clipboard::TextEditState> {
        None
    }

    /// Whether the text of [`Self::text_edit_state`] can only be selected and
    /// copied.
    #[doc(hidden)]
    fn text_is_read_only(&self) -> bool {
        false
    }

    /// Apply an already authorized edit. `text` is present only after a platform
    /// clipboard operation succeeds; `None` permits a custom callback.
    #[doc(hidden)]
    fn apply_text_edit(
        &mut self,
        _action: crate::clipboard::TextEditAction,
        _text: Option<&str>,
    ) -> bool {
        false
    }

    #[doc(hidden)]
    fn text_input_state(&self) -> Option<TextInputElementState> {
        None
    }

    /// Adjust scrolling for a keyboard overlay without changing layout size.
    /// Both rectangles use this element's local coordinates. `reveal` is false
    /// during manual scrolling, so the keyboard never pulls the caret back.
    #[doc(hidden)]
    fn avoid_input_occlusion(
        &mut self,
        _occlusion: Option<Rect>,
        _caret: Option<Rect>,
        _reveal: bool,
    ) -> bool {
        false
    }

    /// Whether this element wants to fill available width from its parent.
    fn fill_width(&self) -> bool {
        false
    }

    /// Whether this element wants to fill available height from its parent.
    fn fill_height(&self) -> bool {
        false
    }

    /// Whether this element currently wants keyboard focus.
    #[doc(hidden)]
    fn wants_keyboard_focus(&self) -> bool {
        false
    }

    /// Whether this element is a control that is disabled now.
    #[doc(hidden)]
    fn is_control_disabled(&self) -> bool {
        false
    }

    /// Mark this element as the one that the keyboard has gone to, or no longer.
    /// Focus from a click is not marked. Return whether it looks different.
    #[doc(hidden)]
    fn show_focus_ring(&mut self, _shown: bool) -> bool {
        false
    }

    /// Move keyboard focus to another part of this element, for Tab. Return
    /// false if there is none in this direction, so that it goes elsewhere.
    #[doc(hidden)]
    fn move_focus_within(&mut self, _backwards: bool) -> bool {
        false
    }

    /// Whether this element can receive keyboard focus.
    #[doc(hidden)]
    fn accepts_keyboard_focus(&self) -> bool {
        false
    }
}
