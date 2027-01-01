//! Headers above the sections of a list, and what keeps them in view.
//!
//! The items leave room for the headers. In a scrolling view that keeps them in
//! view, the headers themselves are not among the items but in a layer above
//! them, where scrolling places each by itself. Neither they nor the items are
//! measured or drawn again for that.

use super::list::AnyView;
use super::modifiers::RepaintBoundary;
use crate::element::{
    Element, ElementId, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
    update_child,
};
use crate::environment::{EnvironmentKey, Values};
use crate::geometry::{Point, Rect, Size};
use crate::pipeline::MountContext;
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};
use core::ops::Range;

/// What stands above some of the items.
pub(crate) struct SectionHeaders {
    /// The first item of each section, in order.
    starts: Vec<usize>,
    height: f32,
    build: Rc<dyn Fn(usize) -> Box<dyn View>>,
}

impl SectionHeaders {
    pub fn new(
        mut starts: Vec<usize>,
        count: usize,
        height: f32,
        build: Rc<dyn Fn(usize) -> Box<dyn View>>,
    ) -> Self {
        starts.sort_unstable();
        starts.dedup();
        starts.truncate(starts.partition_point(|start| *start < count));
        Self {
            starts,
            height: if height.is_finite() {
                height.max(1.0)
            } else {
                1.0
            },
            build,
        }
    }

    /// The same headers with something around each.
    pub fn wrapped(&self, wrap: impl Fn(AnyView) -> Box<dyn View> + 'static) -> Self {
        let build = self.build.clone();
        Self {
            starts: self.starts.clone(),
            height: self.height,
            build: Rc::new(move |section| wrap(AnyView::new(build(section)))),
        }
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    /// Whether each item has the place it has with the others.
    pub fn has_layout_of(&self, other: &Self) -> bool {
        self.height == other.height && self.starts == other.starts
    }

    /// The height of all headers.
    pub fn total(&self) -> f32 {
        self.starts.len() as f32 * self.height
    }

    /// How many sections begin before an item.
    fn before(&self, index: usize) -> usize {
        self.starts.partition_point(|start| *start < index)
    }

    /// How many sections begin before an item or with it.
    fn up_to(&self, index: usize) -> usize {
        self.starts.partition_point(|start| *start <= index)
    }

    /// The height of the headers above the one that an item can have.
    pub fn above(&self, index: usize) -> f32 {
        self.before(index) as f32 * self.height
    }

    /// The height of the header of an item, if it is the first of a section.
    pub fn own(&self, index: usize) -> f32 {
        if self.starts.binary_search(&index).is_ok() {
            self.height
        } else {
            0.0
        }
    }

    /// The item at a height among items that are all as high as `stride`, and
    /// whether it is the header above it.
    pub fn item_at(&self, y: f32, stride: f32) -> (usize, bool) {
        let top =
            |section: usize| self.starts[section] as f32 * stride + section as f32 * self.height;
        let (mut first, mut after) = (0, self.starts.len());
        while first < after {
            let middle = first + (after - first) / 2;
            if top(middle) <= y {
                first = middle + 1;
            } else {
                after = middle;
            }
        }
        if let Some(section) = first.checked_sub(1)
            && y < top(section) + self.height
        {
            return (self.starts[section], true);
        }
        let index = ((y - first as f32 * self.height) / stride).max(0.0) as usize;
        // Rounding must not lead beyond the next header.
        let last = self.starts.get(first).map_or(usize::MAX, |next| next - 1);
        (index.min(last), false)
    }

    /// The items in the same section as this one.
    pub fn section(&self, index: usize, count: usize) -> Range<usize> {
        let next = self.up_to(index);
        let start = next.checked_sub(1).map_or(0, |own| self.starts[own]);
        start..self.starts.get(next).copied().unwrap_or(count)
    }

    pub fn build(&self, section: usize) -> Box<dyn View> {
        (self.build)(section)
    }

    /// The header of the section that an item begins.
    pub fn build_above(&self, index: usize) -> Option<Box<dyn View>> {
        let section = self.starts.binary_search(&index).ok()?;
        Some(self.build(section))
    }
}

/// The headers of a list, which its content finds out.
pub(crate) type HeadersOfList = Rc<RefCell<Option<Rc<SectionHeaders>>>>;

/// Finds the headers for the items of a list.
pub(crate) type FindHeaders<T> = Rc<dyn Fn(&[T]) -> Rc<SectionHeaders>>;

/// A section is a run of items with the same `key`. The headers stay the same
/// ones as long as the sections do.
pub(crate) fn headers_by_key<T: 'static, S: PartialEq + 'static, V: View>(
    height: f32,
    key: impl Fn(&T) -> S + 'static,
    header: impl Fn(&S) -> V + 'static,
) -> FindHeaders<T> {
    let header = Rc::new(header);
    let known = RefCell::new(None::<(Rc<Vec<S>>, Rc<SectionHeaders>)>);
    Rc::new(move |items| {
        let (mut starts, mut keys) = (Vec::new(), Vec::new());
        for (index, item) in items.iter().enumerate() {
            let key = key(item);
            if keys.last() != Some(&key) {
                starts.push(index);
                keys.push(key);
            }
        }
        let mut known = known.borrow_mut();
        if let Some((old_keys, headers)) = &*known
            && **old_keys == keys
            && headers.starts == starts
        {
            return headers.clone();
        }
        let keys = Rc::new(keys);
        let build = Rc::new({
            let (keys, header) = (keys.clone(), header.clone());
            move |section: usize| Box::new(header(&keys[section])) as Box<dyn View>
        });
        let headers = Rc::new(SectionHeaders::new(starts, items.len(), height, build));
        *known = Some((keys, headers.clone()));
        headers
    })
}

/// An item below the header of its section, where headers do not stay in view.
#[derive(Clone)]
pub(crate) struct WithHeader {
    pub header: AnyView,
    pub height: f32,
    pub item: AnyView,
}

impl View for WithHeader {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| WithHeaderRenderObject {
                height: view.height,
                size: Size::ZERO,
            },
            |object, view| {
                if core::mem::replace(&mut object.height, view.height) == view.height {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| vec![Box::new(view.header.clone()), Box::new(view.item.clone())],
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct WithHeaderRenderObject {
    height: f32,
    size: Size,
}

impl RenderObject for WithHeaderRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.layout(constraints);
        if let [header, item] = children {
            header.layout(LayoutConstraints::tight(self.size.width, self.height));
            let item_size = item.layout(LayoutConstraints {
                min_height: (constraints.min_height - self.height).max(0.0),
                max_height: (constraints.max_height - self.height).max(0.0),
                ..constraints
            });
            item.set_position(Point::new(0.0, self.height));
            self.size.height = self.height + item_size.height;
        }
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The headers near the visible region, as the stack with the items has them.
struct Shown {
    headers: Rc<SectionHeaders>,
    environment: Values,
    width: f32,
    /// The section of the first one.
    first: usize,
    /// Where each belongs in the stack, and where the last section ends.
    tops: Vec<f32>,
    /// The element of an item that comes right after each.
    items: Vec<ElementId>,
}

/// Where a stack tells the scrolling view around it about its headers. This is
/// the key in the environment as well.
#[derive(Default)]
pub(crate) struct HeaderPlace {
    /// Only one stack can have its headers here.
    stack: Cell<Option<ElementId>>,
    shown: RefCell<Option<Shown>>,
    /// The visible region in the coordinates of the stack.
    viewport: Cell<Rect>,
    /// Where in the scrolling view headers stay.
    line: Cell<f32>,
    layer: Cell<Option<(MountContext, ElementId)>>,
    /// Whether the caret that is about to be revealed is in a header.
    holds_caret: Cell<bool>,
}

impl EnvironmentKey for HeaderPlace {
    type Value = Option<Rc<HeaderPlace>>;

    fn default_value() -> Self::Value {
        None
    }
}

/// Whether it is the same one.
impl PartialEq for HeaderPlace {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::eq(self, other)
    }
}

impl HeaderPlace {
    /// Whether the headers of this stack are shown here.
    pub fn claim(&self, stack: ElementId) -> bool {
        if self.stack.get().is_none() {
            self.stack.set(Some(stack));
        }
        self.stack.get() == Some(stack)
    }

    pub fn leave(&self, stack: ElementId) {
        if self.stack.get() == Some(stack) {
            self.stack.set(None);
            self.shown.replace(None);
        }
    }

    pub fn set_viewport(&self, viewport: Rect) {
        self.viewport.set(viewport);
    }

    pub fn set_line(&self, line: f32) {
        self.line.set(line);
    }

    /// Show the headers of the sections with these items, which are mounted and
    /// in order. `top` tells where in the stack an item begins, with its header.
    pub fn show(
        &self,
        headers: &Rc<SectionHeaders>,
        environment: &Values,
        width: f32,
        (items, elements): (&[usize], &[Box<dyn Element>]),
        (top, end): (impl Fn(usize) -> f32, f32),
    ) {
        let mut shown = self.shown.borrow_mut();
        let (Some(first), Some(last)) = (items.first(), items.last()) else {
            *shown = None;
            return;
        };
        let sections = headers.up_to(*first).saturating_sub(1)..headers.up_to(*last);
        let mut lists = shown.take().map_or_else(Default::default, |shown| {
            let Shown { tops, items, .. } = shown;
            (tops, items)
        });
        let (tops, before) = &mut lists;
        tops.clear();
        before.clear();
        let starts = &headers.starts;
        tops.extend(starts[sections.clone()].iter().map(|start| top(*start)));
        tops.push(starts.get(sections.end).map_or(end, |start| top(*start)));
        before.extend(starts[sections.clone()].iter().map(|start| {
            let position = items.partition_point(|item| item < start);
            elements[position].id()
        }));
        *shown = Some(Shown {
            headers: headers.clone(),
            environment: environment.clone(),
            width,
            first: sections.start,
            tops: lists.0,
            items: lists.1,
        });
    }

    /// Have the layer look at the headers again, although nothing has moved.
    pub fn describe_again(&self) {
        if let Some((context, layer)) = self.layer.get() {
            crate::pipeline::mark_element_needs_layout(context.pipeline_id(), layer);
        }
    }

    pub fn headers(&self) -> Option<Rc<SectionHeaders>> {
        (self.shown.borrow().as_ref()).map(|shown| shown.headers.clone())
    }

    /// How much a header covers of what is below it.
    pub fn covered(&self) -> f32 {
        let shown = self.shown.borrow();
        shown.as_ref().map_or(0.0, |shown| {
            if shown.items.is_empty() {
                0.0
            } else {
                shown.headers.height
            }
        })
    }

    /// The same for a caret, which can be in a header itself.
    pub fn covered_for_caret(&self) -> f32 {
        if self.holds_caret.take() {
            0.0
        } else {
            self.covered()
        }
    }
}

/// The headers of the content of a scrolling view, above that content.
#[derive(Clone)]
pub(crate) struct HeaderLayer(pub Rc<HeaderPlace>);

impl View for HeaderLayer {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(HeaderLayerElement {
            id: ElementId::generate(),
            place: self.0.clone(),
            children: Vec::new(),
            first: 0,
            described: None,
            header_size: Size::ZERO,
            position: Point::ZERO,
            size: Size::ZERO,
            last_constraints: None,
            mount_context: None,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct HeaderLayerElement {
    id: ElementId,
    place: Rc<HeaderPlace>,
    children: Vec<Box<dyn Element>>,
    /// The section of the first child.
    first: usize,
    /// What the children were made from.
    described: Option<(Rc<SectionHeaders>, Values)>,
    header_size: Size,
    position: Point,
    size: Size,
    last_constraints: Option<LayoutConstraints>,
    mount_context: Option<MountContext>,
}

impl HeaderLayerElement {
    /// The layer, if this is one.
    pub fn of(element: &dyn Element) -> Option<&Self> {
        element.as_any().downcast_ref()
    }

    /// The headers, each with the element of the item that it is read before.
    pub fn headers(&self) -> Vec<(&dyn Element, ElementId)> {
        let shown = self.place.shown.borrow();
        let items = shown.as_ref().map_or(&[][..], |shown| &shown.items[..]);
        let children = self.children.iter().map(|child| child.as_ref());
        children.zip(items.iter().copied()).collect()
    }

    /// Have the headers that belong near the visible region, each in its place.
    /// Return whether they are others than before.
    fn follow(&mut self) -> bool {
        let place = self.place.clone();
        let shown = place.shown.borrow();
        let Some(shown) = shown.as_ref() else {
            for child in &mut self.children {
                child.unmount();
            }
            self.described = None;
            return !core::mem::take(&mut self.children).is_empty();
        };
        let is_same = self.described.as_ref().is_some_and(|(headers, values)| {
            Rc::ptr_eq(headers, &shown.headers) && values.is_same_as(&shown.environment)
        });
        let count = shown.items.len();
        let mut changed = false;
        if !is_same || self.first != shown.first || self.children.len() != count {
            changed = self.materialize(shown, is_same);
        }
        let size = Size::new(shown.width, shown.headers.height);
        if core::mem::replace(&mut self.header_size, size) != size {
            self.lay_out();
        }
        let (viewport, line) = (place.viewport.get(), place.line.get());
        let mut moved = false;
        for (child, tops) in self.children.iter_mut().zip(shown.tops.windows(2)) {
            let top = tops[0] - viewport.top();
            // It stays until the end of its section pushes it out.
            let last = (tops[1] - viewport.top() - size.height).max(top);
            let position = Point::new(-viewport.left(), top.max(line).min(last));
            if child.position() != position {
                child.set_position(position);
                moved = true;
            }
        }
        if let Some(context) = self.mount_context.filter(|_| moved && !changed) {
            crate::pipeline::mark_element_needs_composite(context.pipeline_id(), self.id);
        }
        changed
    }

    fn materialize(&mut self, shown: &Shown, is_same: bool) -> bool {
        let _environment = shown.environment.enter();
        let old_first = self.first;
        let sections = shown.first..shown.first + shown.items.len();
        let mut changed = false;
        let mut old = (core::mem::take(&mut self.children).into_iter().enumerate())
            .map(|(index, child)| (old_first + index, child))
            .peekable();
        for section in sections {
            while let Some((_, mut child)) = old.next_if(|(old, _)| *old < section) {
                child.unmount();
                changed = true;
            }
            let retained = old.next_if(|(old, _)| *old == section);
            let mut child = retained.map(|(_, child)| child);
            if child.is_none() || !is_same {
                let header = AnyView::new(shown.headers.build(section));
                let header = RepaintBoundary::new(header);
                let result = update_child(&mut child, Some(&header), self.mount_context);
                changed |= !matches!(result, UpdateResult::NoChange);
                if let Some(child) = &mut child {
                    lay_out(child.as_mut(), self.header_size);
                }
            }
            self.children.extend(child);
        }
        for (_, mut child) in old {
            child.unmount();
            changed = true;
        }
        self.first = shown.first;
        self.described = Some((shown.headers.clone(), shown.environment.clone()));
        changed
    }

    fn lay_out(&mut self) {
        for child in &mut self.children {
            lay_out(child.as_mut(), self.header_size);
        }
    }
}

fn lay_out(header: &mut dyn Element, size: Size) {
    header.begin_layout();
    header.layout(LayoutConstraints::tight(size.width, size.height));
}

impl crate::element::Sealed for HeaderLayerElement {}

impl Element for HeaderLayerElement {
    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "HeaderLayerElement"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn retains_virtual_items(&self) -> bool {
        true
    }

    fn scroll_anchor(&self, _viewport: Rect) -> Option<crate::element::ScrollAnchor> {
        None
    }

    fn resolve_scroll_anchor(&self, _key: &crate::view::ViewKey) -> Option<Point> {
        None
    }

    fn children(&self) -> &[Box<dyn Element>] {
        &self.children
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        &mut self.children
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(HeaderLayer(place)) = new_view.as_any().downcast_ref::<HeaderLayer>() else {
            return UpdateResult::Replaced;
        };
        if !Rc::ptr_eq(&self.place, place) {
            self.place.layer.set(None);
            self.place = place.clone();
            self.enter_place();
        }
        self.rebuild()
    }

    fn rebuild(&mut self) -> UpdateResult {
        if self.last_constraints.is_some()
            && self.follow()
            && let Some(context) = self.mount_context
        {
            crate::pipeline::mark_element_children_changed(context.pipeline_id(), self.id);
        }
        UpdateResult::NoChange
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.mount_context = Some(*ctx);
        self.enter_place();
        for child in &mut self.children {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        for child in &mut self.children {
            child.unmount();
        }
        self.mount_context = None;
        self.place.layer.set(None);
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.last_constraints = Some(constraints);
        self.size = constraints.constrain(Size::ZERO);
        self.follow();
        self.lay_out();
        self.size
    }

    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        self.last_constraints
    }

    fn set_last_layout_constraints(&mut self, constraints: LayoutConstraints) {
        self.last_constraints = Some(constraints);
    }

    fn position(&self) -> Point {
        self.position
    }

    fn set_position(&mut self, position: Point) {
        self.position = position;
    }

    /// The scrolling view calls this once the stack knows what is visible.
    fn set_viewport_hint(&mut self, _viewport: Rect) -> bool {
        self.last_constraints.is_some() && self.follow()
    }

    fn bounds(&self) -> Rect {
        Rect::new(self.position, self.size)
    }

    /// The items below a header do not get what is meant for it.
    fn hit_test(&self, point: Point) -> bool {
        let point = Point::new(point.x - self.position.x, point.y - self.position.y);
        (self.children.iter()).any(|header| header.bounds().contains(point))
    }

    fn avoid_input_occlusion(&mut self, _: Option<Rect>, caret: Option<Rect>, _: bool) -> bool {
        self.place.holds_caret.set(caret.is_some());
        false
    }

    fn reveal_text_input(&mut self, request: Option<(Rect, Rect)>) -> bool {
        self.place.holds_caret.set(request.is_some());
        false
    }
}

impl HeaderLayerElement {
    fn enter_place(&self) {
        let layer = self.mount_context.map(|context| (context, self.id));
        self.place.layer.set(layer);
    }
}

#[cfg(test)]
#[path = "section_headers_tests.rs"]
mod tests;
