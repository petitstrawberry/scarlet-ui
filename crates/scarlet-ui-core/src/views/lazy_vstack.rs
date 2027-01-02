//! LazyVStack - virtualized vertical stack.
//!
//! `LazyVStack` is intended for large scrollable lists. It keeps element
//! instances only for the items near the current viewport hint provided by
//! `ScrollView`.

use crate::accessibility::{
    AccessibilityActions, AccessibilityInfo, AccessibilityProperties, AccessibilityRole,
    DescribeItem, IsSelected, ListItems,
};
use crate::element::{Element, ElementId, LayoutConstraints, UpdateResult};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::geometry::{Point, Rect, Size};
use crate::pipeline::MountContext;
use crate::state::State;
use crate::view::View;
use crate::views::list::AnyView;
use crate::views::section_headers::{HeaderPlace, SectionHeaders, WithHeader};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;

const DEFAULT_CACHE_EXTENT: f32 = 512.0;

type LazyItemBuilder = Rc<dyn Fn(usize) -> Box<dyn View>>;

/// Virtualized vertical stack, for the content of a [`ScrollView`](super::ScrollView).
///
/// With [`new`](Self::new) all items have one height. With
/// [`fitting`](Self::fitting) each is as high as its content, such as the
/// messages of a chat:
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let messages = ["Hello!", "A longer message, which can take several lines."];
/// let chat = ScrollView::new(LazyVStack::fitting(messages.len(), 40.0, move |index| {
///     RichText::markdown(messages[index]).padding(8.0)
/// }));
/// ```
#[derive(Clone)]
pub struct LazyVStack {
    item_count: usize,
    item_height: f32,
    /// Whether the items are as high as their content.
    fits: bool,
    spacing: f32,
    cache_extent: f32,
    builder: LazyItemBuilder,
    item_key: Option<Rc<dyn Fn(usize) -> crate::view::ViewKey>>,
    /// The selection of the list that draws these items.
    selected: Option<IsSelected>,
    item_role: AccessibilityRole,
    /// What assistive technology can do with an item, whatever it draws.
    item_actions: AccessibilityActions,
    describe_item: Option<DescribeItem>,
    reach_end: Option<super::list_end::ReachEnd>,
    headers: Option<Rc<SectionHeaders>>,
}

impl LazyVStack {
    /// Create a lazy vertical stack.
    ///
    /// `builder` is called only for items that are near the current viewport.
    pub fn new<V>(
        item_count: usize,
        item_height: f32,
        builder: impl Fn(usize) -> V + 'static,
    ) -> Self
    where
        V: View + 'static,
    {
        Self {
            item_count,
            item_height: item_height.max(1.0),
            fits: false,
            spacing: 0.0,
            cache_extent: DEFAULT_CACHE_EXTENT,
            builder: Rc::new(move |index| Box::new(builder(index))),
            item_key: None,
            selected: None,
            item_role: AccessibilityRole::ListItem,
            item_actions: AccessibilityActions::NONE,
            describe_item: None,
            reach_end: None,
            headers: None,
        }
    }

    /// Create a lazy vertical stack whose items are as high as their content.
    ///
    /// `estimated_height` stands for the height of the items that have not
    /// been near the viewport yet. The better it is, the less the scroll bar
    /// moves by itself. What is visible stays in place either way.
    pub fn fitting<V>(
        item_count: usize,
        estimated_height: f32,
        builder: impl Fn(usize) -> V + 'static,
    ) -> Self
    where
        V: View + 'static,
    {
        Self {
            fits: true,
            ..Self::new(item_count, estimated_height, builder)
        }
    }

    /// Stable model keys preserve the visible item when content is inserted or
    /// removed above it. Keys must be unique and independent of the item index.
    pub fn item_key(mut self, key: impl Fn(usize) -> crate::view::ViewKey + 'static) -> Self {
        self.item_key = Some(Rc::new(key));
        self
    }

    /// Set spacing between items.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }

    /// Set extra logical pixels to materialize above and below the viewport.
    pub fn cache_extent(mut self, extent: f32) -> Self {
        self.cache_extent = extent.max(0.0);
        self
    }

    /// Call `load` when less than one more viewport is left to scroll in the
    /// [`ScrollView`](super::ScrollView) around this stack. See
    /// [`ListView::on_reach_end`](super::ListView::on_reach_end).
    pub fn on_reach_end(mut self, load: impl Fn() + Send + Sync + 'static) -> Self {
        self.reach_end = Some(alloc::sync::Arc::new(load));
        self
    }

    /// Put a header above each section of the items.
    ///
    /// `starts` has the index of the first item of each section, and `header`
    /// builds the header of the section with a number, counted from zero. All
    /// headers are `height` high and as wide as the items. In a
    /// [`ScrollView`](super::ScrollView) with
    /// [`sticky_headers`](super::ScrollView::sticky_headers) each stays in view
    /// as long as its section does.
    ///
    /// Only then does [`scroll_to_index`](super::ScrollView::scroll_to_index)
    /// know of the headers. Otherwise give it a range that counts them.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let months = ["January", "February", "March"];
    /// let days = LazyVStack::new(90, 44.0, |day| Text::new(format!("Day {}", day + 1)))
    ///     .section_headers([0, 31, 59], 28.0, move |section| {
    ///         Text::new(months[section]).background(Color::WHITE)
    ///     });
    /// let calendar = ScrollView::new(days).sticky_headers(true);
    /// ```
    pub fn section_headers<V: View>(
        self,
        starts: impl IntoIterator<Item = usize>,
        height: f32,
        header: impl Fn(usize) -> V + 'static,
    ) -> Self {
        let count = self.item_count;
        let build = Rc::new(move |section| Box::new(header(section)) as Box<dyn View>);
        let headers = SectionHeaders::new(starts.into_iter().collect(), count, height, build);
        self.headers(Some(Rc::new(headers)))
    }

    pub(crate) fn headers(mut self, headers: Option<Rc<SectionHeaders>>) -> Self {
        self.headers = headers;
        self
    }

    pub(crate) fn reach_end(mut self, load: Option<super::list_end::ReachEnd>) -> Self {
        self.reach_end = load;
        self
    }

    /// Return the item count.
    pub fn item_count(&self) -> usize {
        self.item_count
    }

    /// Return the fixed or estimated item height.
    pub fn item_height(&self) -> f32 {
        self.item_height
    }

    /// Name the selected item to assistive technology. It is read on demand
    /// and does not rebuild anything.
    pub(crate) fn selection(self, selected: State<Option<usize>>) -> Self {
        self.selected_items(move |index| selected.get() == Some(index))
    }

    pub(crate) fn selected_items(mut self, selected: impl Fn(usize) -> bool + 'static) -> Self {
        self.selected = Some(Rc::new(selected));
        self
    }

    /// What the items are. The rows of a table can be selected.
    pub(crate) fn item_role(mut self, role: AccessibilityRole) -> Self {
        self.item_role = role;
        self
    }

    /// Offer actions, which the items carry out.
    pub(crate) fn item_actions(mut self, actions: AccessibilityActions) -> Self {
        self.item_actions = actions;
        self
    }

    /// Tell assistive technology more about the items.
    pub(crate) fn describe_items(
        mut self,
        describe: impl Fn(usize, &mut AccessibilityProperties) + 'static,
    ) -> Self {
        self.describe_item = Some(Rc::new(describe));
        self
    }

    fn stride(&self) -> f32 {
        self.item_height + self.spacing
    }

    fn total_height(&self) -> f32 {
        if self.item_count == 0 {
            0.0
        } else {
            self.item_count as f32 * self.item_height
                + self.item_count.saturating_sub(1) as f32 * self.spacing
                + self.headers.as_ref().map_or(0.0, |headers| headers.total())
        }
    }

    /// Build an item, and the header above it unless that is shown elsewhere.
    fn build_item(&self, index: usize, with_header: bool) -> Box<dyn View> {
        let item = (self.builder)(index);
        let headers = self.headers.as_ref().filter(|_| with_header);
        match headers.and_then(|headers| Some((headers.height(), headers.build_above(index)?))) {
            Some((height, header)) => Box::new(WithHeader {
                header: AnyView::new(header),
                height,
                item: AnyView::new(item),
            }),
            None => item,
        }
    }
}

impl View for LazyVStack {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(LazyVStackElement::new(self.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct LazyVStackElement {
    id: ElementId,
    view: LazyVStack,
    children: Vec<Box<dyn Element>>,
    child_indices: Vec<usize>,
    position: Point,
    size: Size,
    viewport_hint: Option<Rect>,
    last_constraints: Option<LayoutConstraints>,
    mount_context: Option<MountContext>,
    /// What surrounds the items, which are built during layout.
    environment: crate::environment::Values,
    children_need_update: bool,
    children_needing_layout: Vec<usize>,
    /// Where each item starts, and the end, if they have different heights.
    tops: Vec<f64>,
    /// The keys of the children, if they have different heights.
    child_keys: Vec<crate::view::ViewKey>,
    /// Keys of the removed rows that are still finishing their exit, in the
    /// same order as the elements after the real children in `children`.
    leaving_keys: Vec<crate::view::ViewKey>,
    end: super::list_end::EndWatch,
    /// Where the headers are shown, if they stay in view.
    header_place: Option<Rc<HeaderPlace>>,
}

impl LazyVStackElement {
    fn new(view: LazyVStack) -> Self {
        Self {
            id: ElementId::generate(),
            view,
            children: Vec::new(),
            child_indices: Vec::new(),
            position: Point::ZERO,
            size: Size::ZERO,
            viewport_hint: None,
            last_constraints: None,
            mount_context: None,
            environment: crate::environment::current(),
            children_need_update: false,
            children_needing_layout: Vec::new(),
            tops: Vec::new(),
            child_keys: Vec::new(),
            leaving_keys: Vec::new(),
            end: Default::default(),
            header_place: None,
        }
    }

    /// The height of the headers above an item, except for its own.
    fn headers_above(&self, index: usize) -> f32 {
        (self.view.headers.as_ref()).map_or(0.0, |headers| headers.above(index))
    }

    /// The height of the header of an item, if it has one.
    fn own_header(&self, index: usize) -> f32 {
        (self.view.headers.as_ref()).map_or(0.0, |headers| headers.own(index))
    }

    /// The part of that which is no part of the child, but left free above it.
    fn room_for_header(&self, index: usize) -> f32 {
        if self.header_place.is_some() {
            self.own_header(index)
        } else {
            0.0
        }
    }

    /// Find out where the headers go, before items are built.
    fn settle_headers(&mut self) {
        if self.view.headers.is_none() && self.header_place.is_none() {
            return;
        }
        let place = (self.view.headers.as_ref()).and_then(|_| {
            let _environment = self.environment.enter();
            HeaderPlace::current().filter(|place| place.claim(self.id))
        });
        if place != self.header_place {
            if let Some(old) = core::mem::replace(&mut self.header_place, place) {
                old.leave(self.id);
            }
            self.children_need_update = true;
        }
    }

    fn show_headers(&self) {
        let (Some(place), Some(headers)) = (&self.header_place, &self.view.headers) else {
            return;
        };
        if let Some(viewport) = self.viewport_hint {
            place.set_viewport(viewport);
        }
        place.show(
            headers,
            &self.environment,
            self.size.width,
            (&self.child_indices, &self.children),
            (|index| self.top(index), self.total_height()),
        );
    }

    fn visible_range(&self) -> core::ops::Range<usize> {
        if self.view.item_count == 0 {
            return 0..0;
        }

        let viewport = self.viewport_hint.unwrap_or_else(|| {
            Rect::from_xywh(
                0.0,
                0.0,
                self.size.width,
                self.view.cache_extent.max(self.view.item_height),
            )
        });
        if self.view.fits && self.viewport_hint.is_none() {
            // It is not in a scroll view, so all of it can be visible.
            return 0..self.view.item_count;
        }
        let start_y = (viewport.top() - self.view.cache_extent).max(0.0);
        let end_y = (viewport.bottom() + self.view.cache_extent).max(start_y);
        if self.view.fits {
            let start = self.index_at(start_y);
            let end = self.count_tops(|top| top < f64::from(end_y));
            return start..end.clamp(start + 1, self.view.item_count.max(start + 1));
        }
        if self.view.headers.is_some() {
            let start = self.index_at(start_y);
            return start..(self.index_at(end_y) + 2).min(self.view.item_count);
        }
        let stride = self.view.stride().max(1.0);
        let start = (libm::floorf(start_y / stride) as usize).min(self.view.item_count);
        let end = (libm::ceilf(end_y / stride) as usize + 1).min(self.view.item_count);
        start..end.max(start)
    }

    /// The item at a height in the stack.
    fn index_at(&self, y: f32) -> usize {
        let last = self.view.item_count.saturating_sub(1);
        if self.view.fits {
            let after = self.count_tops(|top| top <= f64::from(y));
            after.saturating_sub(1).min(last)
        } else if let Some(headers) = &self.view.headers {
            headers.item_at(y, self.view.stride()).0.min(last)
        } else {
            (libm::floorf(y / self.view.stride()).max(0.0) as usize).min(last)
        }
    }

    /// How many items start at heights that are true for `before`, which
    /// is so for the first ones.
    fn count_tops(&self, before: impl Fn(f64) -> bool) -> usize {
        if self.view.headers.is_none() {
            return self.tops.partition_point(|top| before(*top));
        }
        let (mut first, mut after) = (0, self.tops.len());
        while first < after {
            let middle = first + (after - first) / 2;
            if before(self.tops[middle] + f64::from(self.headers_above(middle))) {
                first = middle + 1;
            } else {
                after = middle;
            }
        }
        first
    }

    /// Where an item starts, with its header.
    fn top(&self, index: usize) -> f32 {
        let top = if self.view.fits {
            self.tops.get(index).copied().unwrap_or(0.0) as f32
        } else {
            index as f32 * self.view.stride()
        };
        top + self.headers_above(index)
    }

    fn total_height(&self) -> f32 {
        if self.view.fits && self.view.item_count > 0 {
            self.top(self.view.item_count) - self.view.spacing
        } else {
            self.view.total_height()
        }
    }

    /// Have a place for each item. Those that were known keep their height.
    fn place_items(&mut self) {
        if !self.view.fits {
            return;
        }
        if self.tops.is_empty() {
            self.tops.push(0.0);
        }
        let count = self.view.item_count;
        self.tops.truncate(count + 1);
        self.tops.reserve(count + 1 - self.tops.len());
        let stride = f64::from(self.view.stride());
        let mut top = *self.tops.last().unwrap();
        while self.tops.len() <= count {
            top += stride;
            self.tops.push(top);
        }
    }

    /// Follow the children to where their keys are now, after items were added
    /// or removed before them.
    fn follow_children(&mut self) {
        let Some(key_for) = self.view.item_key.as_ref().filter(|_| self.view.fits) else {
            return;
        };
        let count = self.view.item_count;
        let Some((&first, key)) = self.child_indices.first().zip(self.child_keys.first()) else {
            return;
        };
        // Mostly nothing has moved.
        if first < count && key_for(first) == *key {
            return;
        }
        let known: BTreeMap<_, _> = (self.child_keys.iter())
            .enumerate()
            .rev()
            .map(|(child, key)| (key, child))
            .collect();
        let found = (0..count).filter_map(|index| Some((*known.get(&key_for(index))?, index)));
        let Some((child, new)) = found.min() else {
            return;
        };
        let old = self.child_indices[child];
        if new == old {
            return;
        }
        let before = self.top(old);
        if new > old {
            let added = new - old;
            let stride = f64::from(self.view.stride());
            let shift = stride * added as f64;
            self.tops.iter_mut().for_each(|top| *top += shift);
            let tops = (0..added).map(|index| stride * index as f64);
            self.tops.splice(0..0, tops);
        } else {
            let removed = old - new;
            let shift = self.tops[removed];
            self.tops.drain(..removed);
            self.tops.iter_mut().for_each(|top| *top -= shift);
        }
        // Those that are now before the first item are gone.
        let gone = (self.child_indices).partition_point(|index| index + new < old);
        for mut child in self.children.drain(..gone) {
            child.unmount();
        }
        self.child_indices.drain(..gone);
        for index in &mut self.child_indices {
            *index = *index + new - old;
        }
        let moved = self.top(new) - before;
        if let Some(viewport) = &mut self.viewport_hint {
            viewport.origin.y += moved;
        }
    }

    /// Take over the heights that the children have now. Return whether the
    /// ones after them have moved.
    fn adopt_heights(&mut self) -> bool {
        let Some(&first) = self.child_indices.first() else {
            return false;
        };
        let anchor = (self.viewport_hint).map(|viewport| self.index_at(viewport.top()));
        let anchor = anchor.map(|index| (index, self.top(index)));
        let spacing = f64::from(self.view.spacing);
        let mut top = self.tops[first];
        let mut moved = 0.0;
        for (child, index) in self.children.iter().zip(&self.child_indices) {
            self.tops[*index] = top;
            let header = self.own_header(*index) - self.room_for_header(*index);
            top += f64::from(child.bounds().size.height - header) + spacing;
        }
        let after = first + self.children.len();
        if let Some(next) = self.tops.get(after) {
            moved = top - next;
        }
        if moved.abs() < 0.001 {
            return false;
        }
        for top in &mut self.tops[after..] {
            *top += moved;
        }
        // The scroll view is going to keep this item in its place.
        if let (Some(viewport), Some((index, before))) = (self.viewport_hint, anchor) {
            let y = viewport.origin.y + self.top(index) - before;
            self.viewport_hint = Some(Rect::new(Point::new(viewport.origin.x, y), viewport.size));
        }
        true
    }

    /// Names an item without a key while this stack exists.
    fn own_key(&self, index: usize) -> crate::view::ViewKey {
        alloc::format!("{:?}/{index}", self.id).into()
    }

    fn own_index(&self, key: &crate::view::ViewKey) -> Option<usize> {
        let crate::view::ViewKey::Named(name) = key else {
            return None;
        };
        let (id, index) = name.rsplit_once('/')?;
        let index = index.parse().ok()?;
        let is_own = self.view.fits && id == alloc::format!("{:?}", self.id);
        (is_own && index < self.view.item_count).then_some(index)
    }

    fn check_end(&mut self) {
        let height = self.total_height();
        let view = &self.view;
        self.end.check(
            view.reach_end.as_ref(),
            self.viewport_hint,
            height,
            view.item_count,
            || Some(view.item_key.as_ref()?(view.item_count.checked_sub(1)?)),
        );
    }

    /// Match rows by item key. Rows whose key is gone stay after the real
    /// children while their exit transition finishes.
    fn materialize_keyed(
        &mut self,
        range: core::ops::Range<usize>,
        with_header: bool,
        update_existing: bool,
    ) -> bool {
        let key_for = self.view.item_key.as_ref().expect("keyed stack");
        let old_children = core::mem::take(&mut self.children);
        let old_indices = core::mem::take(&mut self.child_indices);
        let old_keys = core::mem::take(&mut self.child_keys);
        let leaving_keys = core::mem::take(&mut self.leaving_keys);
        let mut rest = old_children.into_iter();
        let real: Vec<_> = rest.by_ref().take(old_indices.len()).collect();
        let mut leaving_old: Vec<(crate::view::ViewKey, Box<dyn Element>)> =
            leaving_keys.into_iter().zip(rest).collect();
        let mut old_by_key: BTreeMap<crate::view::ViewKey, (usize, Box<dyn Element>)> =
            BTreeMap::new();
        for ((key, old_index), child) in
            old_keys.into_iter().zip(old_indices.iter().copied()).zip(real)
        {
            // Duplicate keys break the contract, but never drop an element silently.
            if let Some((_, mut displaced)) = old_by_key.insert(key, (old_index, child)) {
                displaced.unmount();
            }
        }
        self.children_needing_layout.clear();
        let mut new_children = Vec::with_capacity(range.len());
        let mut new_indices = Vec::with_capacity(range.len());
        let mut changed = false;
        for index in range {
            let key = key_for(index);
            let mut moved = None;
            let mut child = old_by_key.remove(&key).map(|(old_index, child)| {
                moved = Some(old_index != index);
                child
            });
            let mut revived = false;
            if child.is_none()
                && let Some(at) = leaving_old.iter().position(|(old_key, _)| *old_key == key)
            {
                child = Some(leaving_old.remove(at).1);
                revived = true;
            }
            match child {
                Some(mut old_child) => {
                    // The same row at a new place must repaint there and where it was.
                    if moved == Some(true)
                        && let Some(ctx) = self.mount_context
                    {
                        crate::pipeline::mark_element_needs_paint(ctx.pipeline_id(), old_child.id());
                    }
                    if update_existing {
                        self.children_needing_layout.push(index);
                        let item_view = self.view.build_item(index, with_header);
                        let mut slot = Some(old_child);
                        let result = crate::element::update_child(
                            &mut slot,
                            Some(item_view.as_ref()),
                            self.mount_context,
                        );
                        if revived && !matches!(result, UpdateResult::Replaced) {
                            if let Some(child) = slot.as_mut() {
                                child.cancel_removal();
                            }
                        }
                        if !matches!(result, UpdateResult::NoChange) {
                            changed = true;
                        }
                        if let Some(child) = slot {
                            new_children.push(child);
                        }
                    } else {
                        if revived {
                            old_child.cancel_removal();
                        }
                        new_children.push(old_child);
                    }
                }
                None => {
                    self.children_needing_layout.push(index);
                    let item_view = self.view.build_item(index, with_header);
                    let mut child = item_view.create_element();
                    if let Some(ctx) = self.mount_context {
                        child.mount(&ctx);
                    }
                    new_children.push(child);
                    changed = true;
                }
            }
            new_indices.push(index);
        }
        // Only a key that is gone from the model is a deletion. A row that
        // merely scrolled out of the materialized range is just unmounted,
        // and if it comes back while leaving it is revived above.
        let mut model_keys: Option<alloc::collections::BTreeSet<crate::view::ViewKey>> = None;
        for (key, (_, child)) in old_by_key {
            changed = true;
            let deleted = update_existing && {
                let keys = model_keys.get_or_insert_with(|| {
                    (0..self.view.item_count).map(|index| key_for(index)).collect()
                });
                !keys.contains(&key)
            };
            if !deleted {
                let mut child = child;
                child.unmount();
                continue;
            }
            // A row deleted outside the viewport has nothing to fade: after
            // anchoring it would only flash over the row below it.
            let outside = self.viewport_hint.is_some_and(|visible| {
                let top = child.position().y;
                let bottom = top + child.bounds().size.height;
                bottom <= visible.origin.y || top >= visible.origin.y + visible.size.height
            });
            if outside {
                let mut child = child;
                child.unmount();
                continue;
            }
            if let Some(child) = crate::element::remove_child(child, self.mount_context, true) {
                leaving_old.push((key, child));
            }
        }
        let mut keys = Vec::with_capacity(leaving_old.len());
        for (key, child) in leaving_old {
            keys.push(key);
            new_children.push(child);
        }
        self.leaving_keys = keys;
        self.children = new_children;
        self.child_indices = new_indices;
        self.child_keys = self
            .child_indices
            .iter()
            .map(|index| key_for(*index))
            .collect();
        self.children_need_update = false;
        changed
    }

    fn materialize_visible_children(&mut self) -> bool {
        self.settle_headers();
        let range = self.visible_range();
        if self.child_indices.len() == range.len()
            && self.child_indices.first().copied() == range.clone().next()
            && !self.children_need_update
        {
            return false;
        }

        let _environment = self.environment.enter();
        let with_header = self.header_place.is_none();
        let update_existing = self.children_need_update;
        // Fixed-height stacks with item keys match rows by key, so a removed
        // row can finish its exit instead of being reused for the next item.
        if !self.view.fits
            && self.view.headers.is_none()
            && self.header_place.is_none()
            && self.view.item_key.is_some()
            && self.child_keys.len() == self.child_indices.len()
        {
            return self.materialize_keyed(range, with_header, update_existing);
        }
        let mut old_children = core::mem::take(&mut self.children);
        let old_indices = core::mem::take(&mut self.child_indices);
        // Leaving rows from keyed matching sit after the real children.
        // This path does not keep them, so unmount them instead of dropping.
        if old_children.len() > old_indices.len() {
            for mut child in old_children.drain(old_indices.len()..) {
                child.unmount();
            }
            self.leaving_keys.clear();
        }
        let mut old = old_indices.into_iter().zip(old_children).peekable();
        self.children_needing_layout.clear();
        let mut new_children = Vec::with_capacity(range.len());
        let mut new_indices = Vec::with_capacity(range.len());
        let mut changed = false;

        // Both index streams are sorted. Merge them without repeatedly shifting
        // or searching every retained row when the viewport advances.
        for index in range {
            while old.peek().is_some_and(|(old_index, _)| *old_index < index) {
                let (_, mut child) = old.next().unwrap();
                child.unmount();
                changed = true;
            }
            if old.peek().is_some_and(|(old_index, _)| *old_index == index) {
                let (_, old_child) = old.next().unwrap();
                if update_existing {
                    self.children_needing_layout.push(index);
                    let item_view = self.view.build_item(index, with_header);
                    let mut child = Some(old_child);
                    let result = crate::element::update_child(
                        &mut child,
                        Some(item_view.as_ref()),
                        self.mount_context,
                    );
                    if !matches!(result, UpdateResult::NoChange) {
                        changed = true;
                    }
                    if let Some(child) = child {
                        new_children.push(child);
                    }
                } else {
                    new_children.push(old_child);
                }
            } else {
                self.children_needing_layout.push(index);
                let item_view = self.view.build_item(index, with_header);
                let mut child = item_view.create_element();
                if let Some(ctx) = self.mount_context {
                    child.mount(&ctx);
                }
                new_children.push(child);
                changed = true;
            }
            new_indices.push(index);
        }

        for (_, mut child) in old {
            changed = true;
            child.unmount();
        }

        self.children = new_children;
        self.child_indices = new_indices;
        self.child_keys.clear();
        if let Some(key) = self.view.item_key.as_ref() {
            (self.child_keys).extend(self.child_indices.iter().map(|index| key(*index)));
        }
        self.children_need_update = false;
        changed
    }

    fn layout_visible_children(&mut self, only_new: bool) {
        let width = self.size.width.max(0.0);
        let headers = self
            .view
            .headers
            .clone()
            .filter(|_| self.header_place.is_none());
        let constraints = |index| {
            if self.view.fits {
                LayoutConstraints::new(width, width, 0.0, f32::INFINITY)
            } else {
                let header = headers.as_ref().map_or(0.0, |headers| headers.own(index));
                LayoutConstraints::tight(width, self.view.item_height + header)
            }
        };
        for (child, index) in self.children.iter_mut().zip(&self.child_indices) {
            if !only_new || self.children_needing_layout.binary_search(index).is_ok() {
                child.begin_layout();
                child.layout(constraints(*index));
            }
        }
        if !only_new {
            self.place_children();
        }
    }

    fn place_children(&mut self) {
        // Leaving rows after the real children keep the place they had.
        for position in 0..self.child_indices.len() {
            let index = self.child_indices[position];
            let top = self.top(index) + self.room_for_header(index);
            self.children[position].set_position(Point::new(0.0, top));
        }
    }

    /// Whether the children are as high as was assumed.
    fn heights_are_known(&self) -> bool {
        !self.view.fits
            || (self.children.iter().zip(&self.child_indices)).all(|(child, &index)| {
                let height = self.tops[index + 1] - self.tops[index];
                let header = self.own_header(index) - self.room_for_header(index);
                let actual = f64::from(child.bounds().size.height - header + self.view.spacing);
                (height - actual).abs() < 0.001
            })
    }
}

impl crate::element::Sealed for LazyVStackElement {}

impl Element for LazyVStackElement {
    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "LazyVStackElement"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let mut info =
            AccessibilityInfo::from(AccessibilityProperties::new(match self.view.item_role {
                // The table around its rows describes itself.
                AccessibilityRole::Row => AccessibilityRole::Group,
                AccessibilityRole::TreeItem => AccessibilityRole::Tree,
                _ => AccessibilityRole::List,
            }));
        let enabled = {
            let _environment = self.environment.enter();
            IsEnabled::current()
        };
        info.items = Some(ListItems {
            first: self.child_indices.first().copied().unwrap_or(0),
            count: self.view.item_count,
            role: self.view.item_role,
            actions: self.view.item_actions,
            selected: self.view.selected.clone(),
            disabled: self.view.selected.is_some() && !enabled,
            describe: self.view.describe_item.clone(),
        });
        Some(info)
    }

    fn retains_virtual_items(&self) -> bool {
        true
    }

    fn scroll_anchor(&self, viewport: Rect) -> Option<crate::element::ScrollAnchor> {
        let own_key = |index| self.own_key(index);
        let key: &dyn Fn(usize) -> crate::view::ViewKey = match &self.view.item_key {
            Some(key) => key.as_ref(),
            None if self.view.fits => &own_key,
            None => return None,
        };
        self.view.item_count.checked_sub(1)?;
        let index = self.index_at(viewport.origin.y);
        Some(crate::element::ScrollAnchor {
            key: key(index),
            position: Point::new(0., self.top(index) + self.own_header(index)),
        })
    }
    fn resolve_scroll_anchor(&self, key: &crate::view::ViewKey) -> Option<Point> {
        let index = match &self.view.item_key {
            Some(key_for) => {
                // Look at what is visible first.
                let near = self.child_indices.iter().copied();
                near.chain(0..self.view.item_count)
                    .find(|index| *index < self.view.item_count && key_for(*index) == *key)?
            }
            None => self.own_index(key)?,
        };
        Some(Point::new(0., self.top(index) + self.own_header(index)))
    }

    fn children(&self) -> &[Box<dyn Element>] {
        &self.children
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        &mut self.children
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(new_view) = new_view.as_any().downcast_ref::<LazyVStack>() else {
            return UpdateResult::Replaced;
        };
        let same_layout = self.view.item_count == new_view.item_count
            && self.view.stride() == new_view.stride()
            && self.view.item_height == new_view.item_height
            && self.view.fits == new_view.fits
            && match (&self.view.headers, &new_view.headers) {
                (Some(old), Some(new)) => new.has_layout_of(old),
                (old, new) => old.is_none() && new.is_none(),
            };
        if self.view.fits != new_view.fits {
            self.tops.clear();
            self.child_keys.clear();
        }
        let old = core::mem::replace(&mut self.view, new_view.clone());
        self.children_need_update = true;
        let environment = crate::environment::current();
        let same_headers = environment.is_same_as(&self.environment)
            && match (&old.headers, &self.view.headers) {
                (Some(old), Some(new)) => Rc::ptr_eq(old, new),
                (old, new) => old.is_none() && new.is_none(),
            };
        self.environment = environment;
        self.follow_children();
        self.place_items();
        let rows_changed = self.materialize_visible_children();
        if let Some(constraints) = self.last_constraints {
            self.layout(constraints);
        }
        if let Some(place) = self.header_place.as_ref().filter(|_| !same_headers) {
            place.describe_again();
        }
        // Mounted rows that changed have asked for their own update.
        if same_layout && !rows_changed {
            UpdateResult::NoChange
        } else {
            UpdateResult::Updated
        }
    }

    fn rebuild(&mut self) -> UpdateResult {
        UpdateResult::NoChange
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.mount_context = Some(*ctx);
        for child in self.children.iter_mut() {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        for child in self.children.iter_mut() {
            child.unmount();
        }
        self.mount_context = None;
        if let Some(place) = self.header_place.take() {
            place.leave(self.id);
        }
        self.end.cancel();
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.last_constraints = Some(constraints);
        let width = if constraints.max_width.is_finite() {
            constraints.max_width.max(constraints.min_width)
        } else {
            constraints.min_width.max(0.0)
        };
        self.place_items();
        self.size = Size::new(width, self.total_height());
        self.materialize_visible_children();
        self.layout_visible_children(false);
        if self.view.fits {
            // Items that are lower than was assumed leave room for more.
            for _ in 0..8 {
                if !self.adopt_heights() || !self.materialize_visible_children() {
                    break;
                }
                self.layout_visible_children(true);
            }
            self.adopt_heights();
            self.place_children();
            self.size.height = self.total_height();
        }
        self.check_end();
        self.show_headers();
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

    fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
        if let Some(place) = &self.header_place {
            place.set_viewport(viewport);
        }
        if self.viewport_hint == Some(viewport) {
            return false;
        }
        self.viewport_hint = Some(viewport);
        if self.view.fits && self.last_constraints.is_none() {
            // The items get their places in the first layout.
            return false;
        }
        self.check_end();
        let changed = self.materialize_visible_children();
        if changed {
            // Scrolling changes position, not the constraints of retained rows.
            self.layout_visible_children(true);
            self.place_children();
            self.show_headers();
            if let Some(context) = self.mount_context.filter(|_| !self.heights_are_known()) {
                // The scroll view has to know, too.
                crate::pipeline::mark_element_needs_layout(context.pipeline_id(), self.id);
            }
        }
        changed
    }

    fn bounds(&self) -> Rect {
        Rect::new(self.position, self.size)
    }

    fn hit_test(&self, point: Point) -> bool {
        self.bounds().contains(point)
    }

    fn release_removed_children(&mut self) -> bool {
        let real = self.child_indices.len();
        let mut changed = false;
        let mut at = real;
        while at < self.children.len() {
            if self.children[at].removal_finished() {
                let mut child = self.children.remove(at);
                child.unmount();
                self.leaving_keys.remove(at - real);
                changed = true;
            } else {
                at += 1;
            }
        }
        changed
    }

    fn presentation_affects_subtree_bounds(&self) -> bool {
        self.render_object()
            .is_some_and(|object| object.presentation_affects_subtree_bounds())
            || !self.leaving_keys.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::Text;

    #[test]
    fn materializes_only_items_near_viewport() {
        let view = LazyVStack::new(1_000, 20.0, |index| Text::new(format!("Item {index}")));
        let mut element = LazyVStackElement::new(view);

        element.set_viewport_hint(Rect::from_xywh(0.0, 400.0, 200.0, 100.0));
        element.layout(LayoutConstraints::tight(200.0, 20_000.0));

        assert!(element.children().len() < 80);
        assert!(element.child_indices.first().copied().unwrap_or(0) < 20);
        assert!(element.child_indices.last().copied().unwrap_or(0) > 20);
    }
}

#[cfg(test)]
#[path = "lazy_vstack_tests.rs"]
mod fitting_tests;

#[cfg(test)]
mod performance_tests {
    use super::*;
    use crate::testing::layout_probe::LayoutProbe;
    use core::cell::Cell;
    #[test]
    fn scrolling_lays_out_only_entering_rows_and_resize_remeasures_retained_rows() {
        let calls = Rc::new(Cell::new(0));
        let layouts = calls.clone();
        let initial_layouts = layouts.clone();
        let mut element = LazyVStackElement::new(
            LazyVStack::new(50_000, 20., move |_| LayoutProbe(initial_layouts.clone()))
                .cache_extent(0.),
        );
        element.set_viewport_hint(Rect::from_xywh(0., 201., 200., 100.));
        element.layout(LayoutConstraints::tight(200., 100.));
        let ids: Vec<_> = element.children.iter().map(|child| child.id()).collect();
        calls.set(0);
        assert!(!element.set_viewport_hint(Rect::from_xywh(0., 202., 200., 100.)));
        assert_eq!(calls.get(), 0);
        assert!(element.set_viewport_hint(Rect::from_xywh(0., 221., 200., 100.)));
        assert_eq!(
            calls.get(),
            1,
            "Moving by one row must not measure the retained rows"
        );
        assert_eq!(element.children[0].id(), ids[1]);
        calls.set(0);
        element.layout(LayoutConstraints::tight(300., 100.));
        assert_eq!(calls.get(), element.children.len());
        assert!(
            element
                .children
                .iter()
                .all(|child| child.bounds().size.width == 300.)
        );
        calls.set(0);
        let view =
            LazyVStack::new(50_000, 30., move |_| LayoutProbe(layouts.clone())).cache_extent(0.);
        element.update(&view);
        assert!(calls.get() >= element.children.len());
        assert!(
            element
                .children
                .iter()
                .all(|child| child.bounds().size.height == 30.)
        );
        // Moving backwards also retains the overlapping rows in index order.
        calls.set(0);
        let previous = element.child_indices.clone();
        element.set_viewport_hint(Rect::from_xywh(0., 190., 300., 100.));
        let entering = element
            .child_indices
            .iter()
            .filter(|index| !previous.contains(index))
            .count();
        assert_eq!(calls.get(), entering);
    }
}
