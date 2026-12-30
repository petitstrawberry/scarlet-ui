//! Layouts that applications define.

use super::ViewTuple;
use super::measured::{Child, Measured};
use crate::element::layout_state::invalidate_subtree;
use crate::element::{
    ChildViews, Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::view::View;
use crate::views::modifiers::LayoutValueRenderObject;
use crate::views::preference::content_of;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::Cell;

/// Arranges several children.
///
/// Implement this for a small value that holds the parameters, and give it
/// children with [`children`](Self::children).
///
/// For each offer from the parent, [`begin`](Self::begin), [`size`](Self::size)
/// and [`place`](Self::place) run once each, in this order. They have to be
/// functions of the parameters, the offer and the children, as their result is
/// kept until one of these changes. The environment is not known in them: read
/// it where the view is described, and keep it in a field.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// /// Each child starts farther right than the one above it.
/// #[derive(Clone, PartialEq)]
/// struct Steps {
///     indent: f32,
/// }
///
/// impl Layout for Steps {
///     type Cache = ();
///
///     fn size(
///         &self,
///         proposal: LayoutConstraints,
///         children: &mut LayoutChildren<'_>,
///         _: &mut (),
///     ) -> Size {
///         let offer = LayoutConstraints::loose(proposal.max_width, f32::INFINITY);
///         let mut total = Size::ZERO;
///         for (index, mut child) in children.iter_mut().enumerate() {
///             let size = child.measure(offer);
///             total.width = total.width.max(index as f32 * self.indent + size.width);
///             total.height += size.height;
///         }
///         total
///     }
///
///     fn place(&self, _: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
///         let mut origin = Point::ZERO;
///         for mut child in children.iter_mut() {
///             child.place(origin);
///             origin.x += self.indent;
///             origin.y += child.size().height;
///         }
///     }
///
///     fn is_same_as(&self, other: &Self) -> bool {
///         self == other
///     }
/// }
///
/// let steps = Steps { indent: 16.0 }.children((Text::new("One"), Text::new("Two")));
/// ```
pub trait Layout: Clone + 'static {
    /// What [`size`](Self::size) found that [`place`](Self::place) needs. Use
    /// `()` for nothing.
    type Cache: Default + 'static;

    /// Prepare the cache. By default it is emptied. Override this to keep the
    /// buffers of the last run, and clear them here.
    fn begin(&self, children: &mut LayoutChildren<'_>, cache: &mut Self::Cache) {
        let _ = children;
        *cache = Self::Cache::default();
    }

    /// Choose the size for an offer. The result is limited to the offer. Where
    /// the offer has no limit, an infinite result counts as the minimum.
    ///
    /// An offer can be infinite, for example inside a scroll view. A frame of a
    /// fixed size offers up to that size and aligns what is chosen. If this
    /// [`fills`](Self::fills), or a child takes all the space there is, the
    /// frame offers exactly its size.
    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        cache: &mut Self::Cache,
    ) -> Size;

    /// Place every child. `bounds` starts at zero and has the size chosen.
    ///
    /// A child that is not placed is centered. One outside of the bounds is
    /// shown and can be hit there.
    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, cache: &mut Self::Cache);

    /// Whether this takes all the width and height that a stack or a frame
    /// offers, as `frame(f32::INFINITY, ..)` does. An only child that fills
    /// makes the layout fill as well, as in a stack.
    fn fills(&self) -> (bool, bool) {
        (false, false)
    }

    /// Whether `other` arranges children in the same way. Then describing the
    /// view again needs no layout, and this one is kept instead of `other`. For
    /// a `PartialEq` type return `self == other`.
    fn is_same_as(&self, other: &Self) -> bool {
        let _ = other;
        false
    }

    /// The view that arranges `content`, a tuple or a `Vec` of views as for the
    /// stacks, with this layout.
    fn children<C: ViewTuple + 'static>(self, content: C) -> LayoutView<Self, C> {
        LayoutView {
            layout: self,
            content: Arc::new(content),
        }
    }
}

/// Names a value that children give to the [`Layout`] around them with
/// [`ViewExt::layout_value`](crate::ViewExt::layout_value).
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// /// How much of the free width a column takes.
/// struct Share;
///
/// impl LayoutValueKey for Share {
///     type Value = f32;
///
///     fn default_value() -> f32 {
///         1.0
///     }
/// }
///
/// let wide = Text::new("Name").layout_value::<Share>(2.0);
/// ```
pub trait LayoutValueKey: 'static {
    type Value: Clone + PartialEq + 'static;

    /// The value of a child that has none.
    fn default_value() -> Self::Value;
}

/// Children arranged by a [`Layout`], from [`Layout::children`].
pub struct LayoutView<L: Layout, C> {
    layout: L,
    /// Shared, because the element keeps the view that describes it.
    content: Arc<C>,
}

impl<L: Layout, C> Clone for LayoutView<L, C> {
    fn clone(&self) -> Self {
        Self {
            layout: self.layout.clone(),
            content: Arc::clone(&self.content),
        }
    }
}

impl<L: Layout, C: ViewTuple + 'static> View for LayoutView<L, C> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| LayoutRenderObject {
                layout: view.layout.clone(),
                cache: L::Cache::default(),
                size: Size::ZERO,
                insets: EdgeInsets::ZERO,
                measured: Measured::default(),
                states: Vec::new(),
                watching: Cell::new(false),
                refreshed: Cell::new(false),
            },
            Some(|object: &mut LayoutRenderObject<L>, view: &Self| {
                if object.layout.is_same_as(&view.layout) {
                    return UpdateResult::NoChange;
                }
                object.layout = view.layout.clone();
                UpdateResult::Updated
            }),
            ChildViews::List(|view| view.content.view_refs()),
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        let mut listenables = Vec::new();
        self.content.collect_listenables(&mut listenables);
        listenables
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// How many sizes of a child are known during one layout.
const KEPT_SIZES: usize = 4;

/// What one layout knows of a child.
#[derive(Default)]
struct ChildState {
    sizes: [Option<(LayoutConstraints, Size)>; KEPT_SIZES],
    next: usize,
    /// The last offer that was asked about, and its answer.
    wanted: Option<(LayoutConstraints, Size)>,
    /// The offer that the child was last laid out with.
    given: Option<LayoutConstraints>,
    origin: Option<Point>,
}

/// The children during one layout, in the order they were described.
///
/// Optional views without content, and children that are animating out, are not
/// among them. So do not rely on an index after an optional child; give it a
/// [layout value](LayoutValueKey) instead.
pub struct LayoutChildren<'a> {
    elements: &'a mut [Box<dyn Element>],
    states: &'a mut [ChildState],
    records: &'a mut [Child],
    watching: &'a Cell<bool>,
    refreshed: &'a Cell<bool>,
    insets: EdgeInsets,
}

impl LayoutChildren<'_> {
    pub fn len(&self) -> usize {
        self.elements.len()
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    pub fn get(&mut self, index: usize) -> Option<LayoutChild<'_>> {
        Some(LayoutChild {
            element: self.elements.get_mut(index)?.as_mut(),
            state: self.states.get_mut(index)?,
            record: self.records.get_mut(index)?,
            watching: self.watching,
            refreshed: self.refreshed,
        })
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = LayoutChild<'_>> {
        let (watching, refreshed) = (self.watching, self.refreshed);
        (self.elements.iter_mut())
            .zip(self.states.iter_mut())
            .zip(self.records.iter_mut())
            .map(move |((element, state), record)| LayoutChild {
                element: element.as_mut(),
                state,
                record,
                watching,
                refreshed,
            })
    }

    /// Reservations at the edges that no ancestor has handled. The children
    /// receive the same. Put a layout that has to keep out of them into
    /// [`safe_area_padding`](crate::ViewExt::safe_area_padding).
    pub fn safe_area_insets(&self) -> EdgeInsets {
        self.insets
    }
}

/// One of the [`LayoutChildren`].
pub struct LayoutChild<'a> {
    element: &'a mut dyn Element,
    state: &'a mut ChildState,
    record: &'a mut Child,
    watching: &'a Cell<bool>,
    refreshed: &'a Cell<bool>,
}

impl LayoutChild<'_> {
    /// The size that the child takes of this offer.
    ///
    /// Asking again for one of the last four offers costs nothing. The last
    /// offer is the one the child is placed with. A child that is never asked
    /// is offered up to the size of the layout.
    pub fn measure(&mut self, offer: LayoutConstraints) -> Size {
        let offer = usable(offer);
        let known = (self.state.sizes.iter().flatten()).find(|(known, _)| *known == offer);
        let size = match known {
            Some((_, size)) => *size,
            None => {
                let size = self.record.layout(self.element, offer);
                self.state.given = Some(offer);
                self.state.sizes[self.state.next] = Some((offer, size));
                self.state.next = (self.state.next + 1) % KEPT_SIZES;
                size
            }
        };
        self.state.wanted = Some((offer, size));
        size
    }

    /// Lay the child out for the last offer, if that was not the last layout.
    fn settle(&mut self) {
        if let Some((offer, _)) = self.state.wanted
            && self.state.given != Some(offer)
        {
            self.record.layout(self.element, offer);
            self.state.given = Some(offer);
        }
    }

    /// Put the child at `origin` with the size it was last measured at.
    pub fn place(&mut self, origin: Point) {
        self.state.origin = Some(origin);
    }

    /// Offer the child exactly this size and put it at this origin. A child
    /// that takes less, such as a text, stays at the upper left.
    pub fn place_in(&mut self, rect: Rect) {
        self.measure(LayoutConstraints::tight(rect.size.width, rect.size.height));
        self.place(rect.origin);
    }

    /// The size of the last [`measure`](Self::measure), or zero before the
    /// first.
    pub fn size(&self) -> Size {
        self.state.wanted.map_or(Size::ZERO, |(_, size)| size)
    }

    /// The value set with [`layout_value`](crate::ViewExt::layout_value), or
    /// the default.
    ///
    /// Content that is only described when it is laid out, such as that of a
    /// `GeometryReader`, has to be measured first.
    pub fn value<K: LayoutValueKey>(&self) -> K::Value {
        self.watching.set(true);
        find_value::<K>(self.element).map_or_else(K::default_value, Clone::clone)
    }

    /// Whether the child takes all the width there is.
    pub fn fill_width(&self) -> bool {
        self.element.fill_width()
    }

    /// Whether the child takes all the height there is.
    pub fn fill_height(&self) -> bool {
        self.element.fill_height()
    }

    /// The first render object of type `R` in the child, depth first, as its
    /// last [`measure`](Self::measure) left it. This is for layouts that depend
    /// on more than a size, such as on the lines of a `TextView`.
    ///
    /// This layout then runs again after each layout below the child, but not
    /// after changes that need none: a `TextView` takes a new text, selection
    /// or scroll offset without one. Describe the layout again when such a
    /// value changes.
    pub fn render_object<R: ElementRenderObject>(&mut self) -> Option<&R> {
        fn find<R: ElementRenderObject>(element: &dyn Element) -> Option<&R> {
            (element.render_object())
                .and_then(|object| object.as_any().downcast_ref())
                .or_else(|| {
                    let mut children = element.children().iter();
                    children.find_map(|child| find(child.as_ref()))
                })
        }
        self.watching.set(true);
        self.settle();
        find(self.element)
    }

    /// Lay the child out and paint it again even if it gets the same offer.
    ///
    /// Call this before [`measure`](Self::measure) or
    /// [`place_in`](Self::place_in) if this layout changed something that the
    /// child shows without a `State`.
    pub fn refresh(&mut self) {
        self.refreshed.set(true);
        self.state.sizes = Default::default();
        self.state.given = None;
        invalidate_subtree(self.element);
    }
}

/// The outermost value for a key that belongs to a child of a layout.
fn find_value<K: LayoutValueKey>(mut element: &dyn Element) -> Option<&K::Value> {
    loop {
        if let Some(content) = content_of(element) {
            element = content;
            continue;
        }
        if let Some(object) = element.render_object() {
            let any = object.as_any();
            if let Some(value) = any.downcast_ref::<LayoutValueRenderObject>()
                && let Some(value) = value.get::<K>()
            {
                return Some(value);
            }
            // Values below these are for them, even if they have one child.
            if object.takes_layout_values() {
                return None;
            }
        } else if element.retains_virtual_items() {
            return None;
        }
        let mut children = (element.children().iter()).filter(|child| child.occupies_layout());
        let only = children.next()?;
        if children.next().is_some() {
            return None;
        }
        element = only.as_ref();
    }
}

/// The same offer without numbers that no size has.
fn usable(offer: LayoutConstraints) -> LayoutConstraints {
    // NaN is not the larger one.
    let minimum = |min: f32| {
        if min < f32::INFINITY {
            min.max(0.0)
        } else {
            0.0
        }
    };
    let (min_width, min_height) = (minimum(offer.min_width), minimum(offer.min_height));
    LayoutConstraints::new(
        min_width,
        offer.max_width.max(min_width),
        min_height,
        offer.max_height.max(min_height),
    )
}

struct LayoutRenderObject<L: Layout> {
    layout: L,
    cache: L::Cache,
    size: Size,
    insets: EdgeInsets,
    measured: Measured,
    /// Used again by the next layout.
    states: Vec<ChildState>,
    /// Whether the last layout looked at more of the children than their sizes.
    watching: Cell<bool>,
    /// Whether it changed what children show.
    refreshed: Cell<bool>,
}

impl<L: Layout> ElementRenderObject for LayoutRenderObject<L> {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        !self.refreshed.get()
    }

    fn hugs_content(&self, children: &[Box<dyn Element>]) -> (bool, bool) {
        let (fills_width, fills_height) = self.layout.fills();
        let (hugs_width, hugs_height) = super::hugs_content(children);
        (hugs_width && !fills_width, hugs_height && !fills_height)
    }

    fn keeps_leaving_children(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn fill_width(&self) -> bool {
        self.layout.fills().0
    }

    fn fill_height(&self) -> bool {
        self.layout.fills().1
    }

    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        self.insets = insets;
    }

    fn hit_test(&self, _point: Point) -> bool {
        // A layout can cover an area to place one small thing in it. The rest
        // is for what is below.
        false
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layout_with_children(constraints, &mut [])
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        elements: &mut [Box<dyn Element>],
    ) -> Size {
        let constraints = usable(constraints);
        self.watching.set(false);
        self.refreshed.set(false);
        self.measured.begin(elements);
        self.states.clear();
        self.states.resize_with(elements.len(), ChildState::default);
        let mut children = LayoutChildren {
            elements,
            states: &mut self.states,
            records: self.measured.records(),
            watching: &self.watching,
            refreshed: &self.refreshed,
            insets: self.insets,
        };

        self.layout.begin(&mut children, &mut self.cache);
        let chosen = self
            .layout
            .size(constraints, &mut children, &mut self.cache);
        let extent = |chosen: f32, min: f32, max: f32| {
            let limited = chosen.min(max).max(min);
            if limited.is_finite() && !chosen.is_nan() {
                limited
            } else {
                min
            }
        };
        self.size = Size::new(
            extent(chosen.width, constraints.min_width, constraints.max_width),
            extent(
                chosen.height,
                constraints.min_height,
                constraints.max_height,
            ),
        );
        let bounds = Rect::new(Point::ZERO, self.size);
        self.layout.place(bounds, &mut children, &mut self.cache);

        for mut child in children.iter_mut() {
            let size = match child.state.wanted {
                Some((_, size)) => size,
                None => child.measure(LayoutConstraints::loose(self.size.width, self.size.height)),
            };
            // Another offer was tried after the one it is to be shown with.
            child.settle();
            let origin = child.state.origin.unwrap_or_else(|| {
                if crate::debug::is_enabled() {
                    crate::logln!("A layout did not place {}", child.element.type_name_debug());
                }
                Point::new(
                    (self.size.width - size.width) / 2.0,
                    (self.size.height - size.height) / 2.0,
                )
            });
            let coordinate = |value: f32| if value.is_finite() { value } else { 0.0 };
            child
                .element
                .set_position(Point::new(coordinate(origin.x), coordinate(origin.y)));
        }
        self.size
    }

    fn relayout_child(&mut self, index: usize, children: &mut [Box<dyn Element>]) -> Option<bool> {
        if self.watching.get() || !self.measured.knows(children.len()) {
            return None;
        }
        self.measured
            .relayout(index, children.get_mut(index)?.as_mut())
    }

    fn watches_layout_below(&self) -> bool {
        self.watching.get()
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

#[cfg(test)]
#[path = "custom_tests.rs"]
mod tests;
