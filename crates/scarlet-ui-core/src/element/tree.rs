//! ElementTree - manages the element tree
//!
//! ElementTree owns the root Element and manages the element lifecycle.
//! StateRegistry is now managed by PipelineOwner to ensure there's only
//! one registry per application.


use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::element::{Element, ElementId, Space, TextInputElementState, layout_state};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::pipeline::{MountContext, PipelineId};
use crate::state::Binding;
use crate::views::modifiers::FocusedRenderObject;
use crate::views::section_headers::HeaderLayerElement;

/// What a view with [`Focused`](crate::views::modifiers::Focused) asks for.
pub(crate) struct FocusRequest {
    pub id: ElementId,
    pub binding: Binding<bool>,
    /// Whether it asks for the focus, and not to give it up.
    pub wanted: bool,
    /// The first control in it that Tab can reach.
    pub target: Option<ElementId>,
}

/// What a walk through the controls that Tab can reach finds.
#[derive(Default)]
struct Candidates {
    ids: Vec<ElementId>,
    /// Only if they are looked for.
    requests: Option<Vec<FocusRequest>>,
    /// Which of the requests are around the current element.
    open: Vec<usize>,
}

impl Candidates {
    /// Returns whether `element` asks for something.
    fn enter(&mut self, element: &dyn Element) -> bool {
        let Some(requests) = &mut self.requests else {
            return false;
        };
        let Some(object) = FocusedRenderObject::of(element) else {
            return false;
        };
        let Some(wanted) = object.request() else {
            return false;
        };
        self.open.push(requests.len());
        requests.push(FocusRequest {
            id: element.id(),
            binding: object.binding().clone(),
            wanted,
            target: None,
        });
        true
    }

    fn add(&mut self, ids: &[ElementId]) {
        self.ids.extend(ids);
        if let (Some(requests), Some(first)) = (&mut self.requests, ids.first()) {
            for index in &self.open {
                requests[*index].target.get_or_insert(*first);
            }
        }
    }
}

/// Global counter for generating unique Element IDs
static ELEMENT_ID_COUNTER: AtomicU32 = AtomicU32::new(0);

#[cfg(test)]
std::thread_local! {
    /// Elements looked at by the tree walks that search for one element.
    static TREE_VISITS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn note_tree_visit(count: usize) {
    let _ = TREE_VISITS.try_with(|visits| visits.set(visits.get() + count));
}

#[cfg(test)]
pub(crate) fn reset_tree_visits() {
    let _ = TREE_VISITS.try_with(|visits| visits.set(0));
}

#[cfg(test)]
pub(crate) fn take_tree_visits() -> usize {
    TREE_VISITS.try_with(|visits| visits.take()).unwrap_or(0)
}

/// Generate a new unique Element ID
pub fn generate_element_id() -> u32 {
    ELEMENT_ID_COUNTER.fetch_add(1, Ordering::SeqCst)
}

/// The same as [`ElementTree::invalidate_layouts`] for a part of a tree.
pub(crate) fn invalidate_layouts_below(
    root: &mut dyn Element,
    ids: &BTreeSet<ElementId>,
    found: &mut dyn FnMut(&[ElementId]),
) {
    fn visit(
        element: &mut dyn Element,
        ids: &BTreeSet<ElementId>,
        remaining: &mut usize,
        path: &mut Vec<ElementId>,
        found: &mut dyn FnMut(&[ElementId]),
    ) -> bool {
        let id = element.id();
        path.push(id);
        let mut changed = ids.contains(&id);
        if changed {
            *remaining -= 1;
            found(path);
        }
        for child in element.visit_children_mut() {
            if *remaining == 0 {
                break;
            }
            changed |= visit(child.as_mut(), ids, remaining, path, found);
        }
        if changed {
            element.invalidate_layout();
        }
        path.pop();
        changed
    }
    let mut remaining = ids.len();
    if remaining > 0 {
        visit(root, ids, &mut remaining, &mut Vec::new(), found);
    }
}

/// ElementTree - owns and manages the element tree
///
/// ElementTree is responsible for:
/// - Owning the root Element
/// - Managing the element lifecycle
/// - Providing access to elements by ID
pub struct ElementTree {
    root: Option<Box<dyn Element>>,
    pipeline_id: PipelineId,
    safe_area_insets: EdgeInsets,
    /// The places of the children that lead to the element found last, and
    /// maybe on to one inside of it that was found before.
    found: RefCell<Vec<usize>>,
}

impl ElementTree {
    /// Create a new empty ElementTree
    pub fn new() -> Self {
        Self::with_pipeline_id(PipelineId::generate())
    }

    /// Create a new empty ElementTree owned by a rendering pipeline.
    pub fn with_pipeline_id(pipeline_id: PipelineId) -> Self {
        Self {
            root: None,
            pipeline_id,
            safe_area_insets: EdgeInsets::ZERO,
            found: RefCell::default(),
        }
    }

    /// Set the root Element
    ///
    /// This will unmount the previous root (if any) and mount the new root.
    pub fn set_root(&mut self, root: Box<dyn Element>) {
        // Unmount the old root
        if let Some(ref mut old_root) = self.root {
            old_root.unmount();
        }

        // Set and mount the new root
        self.root = Some(root);
        if let Some(ref mut new_root) = self.root {
            let ctx = MountContext::new(self.pipeline_id);
            new_root.mount(&ctx);
        }
        // The new root notices by now what these change.
        crate::after_update::run_after_removal();
    }

    /// Return the owner pipeline ID.
    pub const fn pipeline_id(&self) -> PipelineId {
        self.pipeline_id
    }

    /// Unmount and remove the root element.
    pub fn clear_root(&mut self) {
        if let Some(ref mut root) = self.root {
            root.unmount();
        }
        self.root = None;
        crate::after_update::run_after_removal();
    }

    /// Get the root Element
    pub fn root(&self) -> Option<&(dyn Element + '_)> {
        self.root.as_deref()
    }

    /// Get mutable reference to the root Element
    ///
    /// Note: This is a simplified version. For full mutable access,
    /// use the layout method or work with the tree directly.
    pub fn root_mut(&mut self) -> Option<&mut Box<dyn Element>> {
        self.root.as_mut()
    }

    /// Layout the entire tree
    ///
    /// This performs a layout pass starting from the root, and then runs the
    /// actions that wait for its end, such as those of `on_appear`.
    pub fn layout(&mut self, constraints: crate::element::LayoutConstraints) -> Size {
        let pass = layout_state::begin_pass();
        let size = self.layout_reusing(constraints, false, pass);
        if crate::pipeline::has_preference_readers(self.pipeline_id) {
            self.resolve_preferences();
        }
        crate::after_update::run_after_update();
        size
    }

    /// Layout the tree again, except where the last layout still holds. All
    /// changes since then must have been passed to `invalidate_layouts`.
    pub(crate) fn relayout(
        &mut self,
        constraints: crate::element::LayoutConstraints,
        pass: u32,
    ) -> Size {
        self.layout_reusing(constraints, true, pass)
    }

    /// Bring what shows preferences in line with the layout and with where
    /// everything is. Returns what that laid out, each with whether the same
    /// elements are still in it.
    pub(crate) fn resolve_preferences(&mut self) -> Vec<(ElementId, bool)> {
        let Some(root) = self.root.as_deref_mut() else {
            return Vec::new();
        };
        // What is shown follows its anchor and does not glide after it.
        crate::animation::clear_layout_animation(self.pipeline_id);
        let pass = layout_state::begin_pass();
        let mut result = crate::views::preference::ResolvePreferences::default();
        root.resolve_preferences(&mut result);
        for (id, _) in &result.laid_out {
            self.flush_layout_notifications_for(*id, pass);
        }
        result.laid_out
    }

    /// Layout the tree in the middle of an update. The caller has to see to it
    /// that what waits for the end of the update runs.
    pub(crate) fn layout_reusing(
        &mut self,
        constraints: crate::element::LayoutConstraints,
        reuse: bool,
        pass: u32,
    ) -> Size {
        self.apply_safe_area_insets();
        if let Some(ref mut root) = self.root {
            root.set_layout_reuse(reuse);
            root.begin_layout();
            let size = root.layout(constraints);
            Self::flush_layout_notifications_in(root.as_mut(), pass);
            size
        } else {
            Size::ZERO
        }
    }

    /// Note that these elements need a layout, and with them what encloses
    /// them. `found` receives the path to each one that is in the tree.
    pub(crate) fn invalidate_layouts(
        &mut self,
        ids: &BTreeSet<ElementId>,
        found: &mut dyn FnMut(&[ElementId]),
    ) {
        if let Some(root) = self.root.as_deref_mut() {
            invalidate_layouts_below(root, ids, found);
        }
    }

    /// The platform safe area owned by this tree's window, in logical pixels.
    pub fn safe_area_insets(&self) -> EdgeInsets {
        self.safe_area_insets
    }

    pub(crate) fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        self.safe_area_insets = insets;
        self.apply_safe_area_insets();
    }

    // Reapply after rebuilding; layout scopes retain their own inherited value.
    pub(crate) fn apply_safe_area_insets(&mut self) {
        if let Some(root) = self.root.as_deref_mut() {
            root.set_safe_area_insets(self.safe_area_insets);
        }
    }

    /// Deliver geometry changes in a subtree after a layout pass.
    pub(crate) fn flush_layout_notifications_for(&mut self, id: ElementId, pass: u32) {
        if let Some(element) = self.find_element_mut(id) {
            Self::flush_layout_notifications_in(element.as_mut(), pass);
        }
    }

    fn flush_layout_notifications_in(element: &mut dyn Element, pass: u32) {
        if layout_state::unchanged_since(element, pass) || element.has_plain_layout() {
            return;
        }
        if let Some(render_object) = element.render_object_mut() {
            render_object.flush_layout_notifications();
        }
        for child in element.visit_children_mut() {
            Self::flush_layout_notifications_in(child.as_mut(), pass);
        }
    }

    /// Find the path of Element IDs from root to the target element.
    pub fn find_path_ids(&self, target: ElementId) -> Option<Vec<ElementId>> {
        let mut path = Vec::new();
        self.find_path_ids_into(target, &mut path).then_some(path)
    }

    /// Fill `out` with the path of Element IDs from root to `target`.
    ///
    /// The caller owns the vector so repeated frame-path queries can reuse its
    /// allocation. `out` is always cleared before the search starts.
    pub fn find_path_ids_into(&self, target: ElementId, out: &mut Vec<ElementId>) -> bool {
        out.clear();
        let Some(root) = self.root.as_deref() else {
            return false;
        };
        let mut found = self.found.borrow_mut();
        let Some(depth) = Self::locate(root, target, &mut found) else {
            return false;
        };
        out.push(root.id());
        let mut element = root;
        for &index in &found[..depth] {
            element = element.children()[index].as_ref();
            out.push(element.id());
        }
        true
    }

    /// Find an element by its ID.
    pub fn find_element(&self, id: ElementId) -> Option<&dyn Element> {
        let root = self.root.as_deref()?;
        let mut found = self.found.borrow_mut();
        let depth = Self::locate(root, id, &mut found)?;
        (found[..depth].iter()).try_fold(root, |element, index| {
            element.children().get(*index).map(|child| child.as_ref())
        })
    }

    /// Visit the elements with the given distinct IDs in one walk, in tree
    /// order. Looking up each ID by itself is quadratic when many change.
    pub(crate) fn visit_elements(&self, ids: &[ElementId], visit: &mut dyn FnMut(&dyn Element)) {
        // Mostly one that was just looked for, such as the content that scrolls.
        if let [id] = ids {
            if let Some(element) = self.find_element(*id) {
                visit(element);
            }
            return;
        }
        fn walk(
            element: &dyn Element,
            ids: &[ElementId],
            remaining: &mut usize,
            visit: &mut dyn FnMut(&dyn Element),
        ) {
            if ids.binary_search(&element.id()).is_ok() {
                *remaining -= 1;
                visit(element);
            }
            for child in element.children() {
                if *remaining == 0 {
                    return;
                }
                walk(child.as_ref(), ids, remaining, visit);
            }
        }

        let Some(root) = self.root.as_deref() else {
            return;
        };
        let mut ids = Vec::from(ids);
        ids.sort_unstable();
        ids.dedup();
        let mut remaining = ids.len();
        if remaining > 0 {
            walk(root, &ids, &mut remaining, visit);
        }
    }

    /// Resolve a root-to-element path and return the target plus absolute origin.
    ///
    /// This follows only the supplied path, so callers that already have a dirty
    /// element path can avoid walking unrelated subtrees just to compute bounds.
    pub(crate) fn element_and_absolute_origin_for_path(
        &self,
        path: &[ElementId],
    ) -> Option<(&dyn Element, Point)> {
        let mut element = self.root.as_deref()?;
        let mut absolute_origin = Point::ZERO;
        for (index, id) in path.iter().copied().enumerate() {
            if element.id() != id {
                return None;
            }
            absolute_origin = Point::new(
                absolute_origin.x + element.position().x,
                absolute_origin.y + element.position().y,
            );
            if index + 1 == path.len() {
                return Some((element, absolute_origin));
            }
            element = self.child_on_path(element, index, path[index + 1])?;
        }
        None
    }

    /// Follow a retained input route without searching unrelated subtrees.
    /// If a rebuild changed its ancestry, preserve ID-based delivery until the
    /// dispatcher reconciles the route, just as for an uncached ID lookup.
    pub(crate) fn element_mut_for_path(
        &mut self,
        path: &[ElementId],
    ) -> Option<&mut Box<dyn Element>> {
        if self.element_and_absolute_origin_for_path(path).is_none() {
            return self.find_event_target(*path.last()?);
        }
        // That left the way there.
        let mut element = self.root.as_mut()?;
        for index in &self.found.get_mut()[..path.len() - 1] {
            element = element.visit_children_mut().get_mut(*index)?;
        }
        Some(element)
    }

    /// The child `next` of the element that is `depth` below the root, on a walk
    /// that went from the root to that element with this.
    pub(crate) fn child_on_path<'a>(
        &self,
        element: &'a dyn Element,
        depth: usize,
        next: ElementId,
    ) -> Option<&'a dyn Element> {
        let children = element.children();
        let mut found = self.found.borrow_mut();
        if let Some(child) = found.get(depth).and_then(|index| children.get(*index))
            && child.id() == next
        {
            #[cfg(test)]
            note_tree_visit(1);
            return Some(child.as_ref());
        }
        let index = children.iter().position(|child| child.id() == next)?;
        #[cfg(test)]
        note_tree_visit(index + 1);
        found.truncate(depth);
        found.push(index);
        Some(children[index].as_ref())
    }

    /// Collect the current spaces along a retained route in one descent.
    pub(crate) fn spaces_for_path(&self, path: &[ElementId], out: &mut Vec<Space>) -> bool {
        out.clear();
        let Some(mut element) = self.root.as_deref() else {
            return false;
        };
        let mut space = Space::WINDOW;
        for (index, id) in path.iter().enumerate() {
            if element.id() != *id {
                return false;
            }
            let own = space.enter(element);
            out.push(own);
            space = own.children_of(element);
            if index + 1 == path.len() {
                return true;
            }
            let Some(child) = self.child_on_path(element, index, path[index + 1]) else {
                return false;
            };
            element = child;
        }
        false
    }

    /// Return the deepest repaint boundary in a root-to-target path.
    pub fn find_nearest_repaint_boundary_in_path(&self, path: &[ElementId]) -> Option<ElementId> {
        path.iter().rev().copied().find(|id| {
            self.find_element(*id)
                .and_then(|element| element.render_object())
                .and_then(|render_object| render_object.repaint_boundary_size())
                .is_some()
        })
    }

    /// Fill `path` and return the deepest repaint-boundary ancestor of `target`.
    pub fn find_nearest_repaint_boundary_ancestor_into(
        &self,
        target: ElementId,
        path: &mut Vec<ElementId>,
    ) -> Option<ElementId> {
        self.find_path_ids_into(target, path)
            .then(|| self.find_nearest_repaint_boundary_in_path(path))
            .flatten()
    }

    /// Find the path to the element that currently wants keyboard focus.
    pub fn find_keyboard_focus_path_ids(&self) -> Option<Vec<ElementId>> {
        let root = self.root.as_deref()?;
        let mut path = Vec::new();
        if Self::find_keyboard_focus_recursive(root, &mut path) {
            Some(path)
        } else {
            None
        }
    }

    /// Path to the layer of the modal that takes this window's input, if any.
    pub(crate) fn active_modal_path(&self) -> Option<Vec<ElementId>> {
        let mut path = Vec::new();
        let mut element = self.root.as_deref()?;
        let mut found = false;
        loop {
            path.push(element.id());
            if element.render_object().is_some_and(|object| {
                object
                    .as_any()
                    .is::<crate::views::modal::ModalLayerRenderObject>()
            }) {
                return found.then_some(path);
            }
            let start = element.modal_start();
            found |= start > 0;
            // Only single wrappers stand above a window or a modal layer.
            element = match &element.children()[start..] {
                [child] => child.as_ref(),
                [child, ..] if start > 0 => child.as_ref(),
                _ => return None,
            };
        }
    }

    /// Mounted elements requesting focus, in declaration order. Reconciliation
    /// uses this to adopt autofocus requests and clear competing focus state.
    pub(crate) fn keyboard_focus_claims(&self) -> Vec<ElementId> {
        self.first_keyboard_focus_claims(usize::MAX)
    }

    /// The same where it is known that there are at most `limit`.
    pub(crate) fn first_keyboard_focus_claims(&self, limit: usize) -> Vec<ElementId> {
        fn collect(element: &dyn Element, limit: usize, claims: &mut Vec<ElementId>) {
            #[cfg(test)]
            note_tree_visit(1);
            if claims.len() >= limit {
                return;
            }
            if element.wants_keyboard_focus() {
                claims.push(element.id());
            }
            for child in element.children() {
                collect(child.as_ref(), limit, claims);
            }
        }
        let mut claims = Vec::new();
        if let Some(root) = self.root.as_deref() {
            collect(root, limit, &mut claims);
        }
        claims
    }

    /// Return enabled focus targets in declaration order, those included that
    /// come into view by scrolling. Only the currently mounted branch
    /// participates, so of a virtual list only the rows near the visible ones.
    pub(crate) fn keyboard_focus_candidates(&self) -> Vec<ElementId> {
        let mut found = Candidates::default();
        self.find_keyboard_focus_candidates(&mut found);
        found.ids
    }

    /// The views that report the focus inside them and ask for something, in
    /// declaration order, each with the first control in it that Tab can reach.
    /// Those behind a modal or leaving are not among them.
    pub(crate) fn focus_requests(&self) -> Vec<FocusRequest> {
        let mut found = Candidates {
            requests: Some(Vec::new()),
            ..Candidates::default()
        };
        self.find_keyboard_focus_candidates(&mut found);
        found.requests.unwrap_or_default()
    }

    fn find_keyboard_focus_candidates(&self, found: &mut Candidates) {
        if let Some(root) = self.root.as_deref() {
            Self::collect_keyboard_focus_candidates(
                root,
                Point::ZERO,
                root.bounds(),
                &mut Vec::new(),
                found,
            );
        }
    }

    /// Text that is only selectable takes focus from a click, not from Tab.
    fn is_tab_stop(element: &dyn Element) -> bool {
        element.accepts_keyboard_focus() && !element.text_is_read_only()
    }

    fn collect_keyboard_focus_candidates(
        element: &dyn Element,
        parent_origin: Point,
        viewport: Rect,
        // What comes before an element although it is somewhere else.
        before: &mut Vec<(ElementId, Vec<ElementId>)>,
        found: &mut Candidates,
    ) {
        #[cfg(test)]
        note_tree_visit(1);
        while let Some(index) = before.iter().position(|it| it.0 == element.id()) {
            found.add(&before.remove(index).1);
        }
        if element.is_leaving() {
            return;
        }
        let bounds = element.bounds();
        let origin = Point::new(
            parent_origin.x + bounds.origin.x,
            parent_origin.y + bounds.origin.y,
        );
        let bounds = Rect::new(origin, bounds.size);
        if !bounds.size.width.is_finite()
            || !bounds.size.height.is_finite()
            || bounds.size.width <= 0.0
            || bounds.size.height <= 0.0
        {
            return;
        }
        let viewport = if let Some((clip, _)) = element
            .render_object()
            .and_then(|render| render.clip_bounds(origin))
        {
            let left = viewport.left().max(clip.left());
            let top = viewport.top().max(clip.top());
            let right = viewport.right().min(clip.right());
            let bottom = viewport.bottom().min(clip.bottom());
            if right <= left || bottom <= top {
                return;
            }
            match element
                .accessibility()
                .and_then(|info| info.properties.scroll)
            {
                // Everything that can be scrolled to can be reached.
                Some(scroll) => Rect::from_xywh(
                    left - scroll.offset.x,
                    top - scroll.offset.y,
                    right - left + scroll.max.x,
                    bottom - top + scroll.max.y,
                ),
                None => Rect::from_xywh(left, top, right - left, bottom - top),
            }
        } else {
            viewport
        };
        let asks = found.enter(element);
        if Self::is_tab_stop(element) && bounds.overlaps(&viewport) {
            found.add(&[element.id()]);
        }
        let around = before.len();
        let layer = element.children().get(1);
        let layer = layer.and_then(|layer| HeaderLayerElement::of(layer.as_ref()));
        if let Some(layer) = layer {
            // Section headers come before the items below them.
            for (header, item) in layer.headers() {
                // What is around the list hears of them only where they belong.
                let outside = core::mem::take(&mut found.ids);
                let around = core::mem::take(&mut found.open);
                Self::collect_keyboard_focus_candidates(
                    header,
                    origin,
                    viewport,
                    &mut Vec::new(),
                    found,
                );
                let inside = core::mem::replace(&mut found.ids, outside);
                found.open = around;
                if !inside.is_empty() {
                    before.push((item, inside));
                }
            }
        }
        for child in &element.children()[element.modal_start()..] {
            if layer.is_none_or(|layer| layer.id() != child.id()) {
                Self::collect_keyboard_focus_candidates(
                    child.as_ref(),
                    origin,
                    viewport,
                    before,
                    found,
                );
            }
        }
        if layer.is_some() {
            let left = before.split_off(around.min(before.len()));
            for (_, inside) in left {
                found.add(&inside);
            }
        }
        if asks {
            found.open.pop();
        }
    }

    /// Return text-input state for the focused editable element, if any.
    pub fn focused_text_input_state(&self) -> Option<TextInputElementState> {
        let root = self.root.as_deref()?;
        Self::focused_text_input_state_recursive(root, Space::WINDOW, None)
    }

    /// Perform a hit test to find the element at a point
    pub fn hit_test(&self, point: crate::geometry::Point) -> Option<&dyn Element> {
        let root = self.root.as_deref()?;
        self.hit_test_select_overlay_recursive(root, point)
            .or_else(|| self.hit_test_recursive(root, point))
    }

    /// Find an element by its ID
    pub fn find_element_mut(&mut self, id: ElementId) -> Option<&mut Box<dyn Element>> {
        let root = self.root.as_mut()?;
        let found = self.found.get_mut();
        let depth = Self::locate(root.as_ref(), id, found)?;
        // Only what encloses the target can be changed through it.
        (found[..depth].iter()).try_fold(root, |element, index| {
            element.children_mut().get_mut(*index)
        })
    }

    /// Find an element to give an event to. What the event changes is reported,
    /// so what the elements around it know about their content stays.
    pub(crate) fn find_event_target(&mut self, id: ElementId) -> Option<&mut Box<dyn Element>> {
        let root = self.root.as_mut()?;
        let found = self.found.get_mut();
        let depth = Self::locate(root.as_ref(), id, found)?;
        (found[..depth].iter()).try_fold(root, |element, index| {
            element.visit_children_mut().get_mut(*index)
        })
    }

    /// Find the nearest focusable element in a path, preferring the deepest one.
    pub fn nearest_focusable_in_path(&mut self, path: &[ElementId]) -> Option<ElementId> {
        for id in path.iter().rev() {
            if self
                .find_element(*id)
                .is_some_and(|element| element.accepts_keyboard_focus())
            {
                return Some(*id);
            }
        }
        None
    }

    /// Return whether an element currently wants keyboard focus.
    pub fn element_wants_keyboard_focus(&mut self, id: ElementId) -> bool {
        self.find_element(id)
            .is_some_and(|element| element.wants_keyboard_focus())
    }

    /// Turn the places that lead to one element into those that lead to
    /// `target`. Returns how many of them do. Elements that are looked up
    /// one after the other are mostly near each other, so this looks around the
    /// former one first. What follows an element that encloses the former one
    /// stays, as the next is often in there again.
    fn locate(root: &dyn Element, target: ElementId, path: &mut Vec<usize>) -> Option<usize> {
        fn is_below(element: &dyn Element, target: ElementId, path: &mut Vec<usize>) -> bool {
            #[cfg(test)]
            note_tree_visit(1);
            element.id() == target
                || (element.children().iter().enumerate()).any(|(index, child)| {
                    path.push(index);
                    let found = is_below(child.as_ref(), target, path);
                    if !found {
                        path.pop();
                    }
                    found
                })
        }

        /// Looks in here, which has the former place at `depth` of `path`.
        fn around(
            element: &dyn Element,
            target: ElementId,
            path: &mut Vec<usize>,
            depth: usize,
        ) -> Option<usize> {
            #[cfg(test)]
            note_tree_visit(1);
            if element.id() == target {
                return Some(depth);
            }
            let children = element.children();
            let former = path.get(depth).copied().filter(|at| *at < children.len());
            if let Some(former) = former
                && let Some(found) = around(children[former].as_ref(), target, path, depth + 1)
            {
                return Some(found);
            }
            path.truncate(depth);
            // Outwards from the former one, to both sides in turn.
            let mut before = 0..former.unwrap_or(0);
            let mut after = former.map_or(0, |former| former + 1)..children.len();
            while let (next, previous) = (after.next(), before.next_back())
                && (next.is_some() || previous.is_some())
            {
                for index in next.into_iter().chain(previous) {
                    path.push(index);
                    if is_below(children[index].as_ref(), target, path) {
                        return Some(path.len());
                    }
                    path.pop();
                }
            }
            None
        }

        around(root, target, path, 0)
    }

    fn hit_test_recursive<'a>(
        &'a self,
        element: &'a dyn Element,
        point: crate::geometry::Point,
    ) -> Option<&'a dyn Element> {
        if !Self::point_inside_element_clip(element, point) {
            return None;
        }

        let local_point = super::space::point_for_children(element, point);
        // Check children first (reverse order for z-index)
        let near = super::children_at(element, local_point);
        for child in element.children()[near].iter().rev() {
            if let Some(found) = self.hit_test_recursive(child.as_ref(), local_point) {
                return Some(found);
            }
        }

        // Check this element
        if super::is_hit(element, point) {
            return Some(element);
        }

        None
    }

    fn hit_test_select_overlay_recursive<'a>(
        &'a self,
        element: &'a dyn Element,
        point: crate::geometry::Point,
    ) -> Option<&'a dyn Element> {
        if element.is_leaving() {
            return None;
        }
        let local_point = super::space::point_for_children(element, point);

        for child in element.children()[element.modal_start()..].iter().rev() {
            if let Some(found) = self.hit_test_select_overlay_recursive(child.as_ref(), local_point)
            {
                return Some(found);
            }
        }

        let is_expanded_select = element
            .render_object()
            .and_then(|render_object| {
                render_object
                    .as_any()
                    .downcast_ref::<crate::views::SelectRenderObject>()
            })
            .is_some_and(|select| select.is_expanded());
        if is_expanded_select && super::is_hit(element, point) {
            return Some(element);
        }

        None
    }

    fn point_inside_element_clip(element: &dyn Element, point: crate::geometry::Point) -> bool {
        if element.is_leaving() {
            return false;
        }
        let Some(render_object) = element.render_object() else {
            return true;
        };
        let position = element.position();
        let local = crate::geometry::Point::new(point.x - position.x, point.y - position.y);
        if !render_object.allows_hit_testing() || !render_object.accepts_point(local) {
            return false;
        }
        let Some((clip_rect, _radius)) = render_object.clip_bounds(element.position()) else {
            return true;
        };
        clip_rect.contains(point)
    }

    fn find_keyboard_focus_recursive(element: &dyn Element, path: &mut Vec<ElementId>) -> bool {
        #[cfg(test)]
        note_tree_visit(1);
        if element.is_leaving() {
            return false;
        }
        path.push(element.id());
        if element.wants_keyboard_focus() {
            return true;
        }

        for child in element.children() {
            if Self::find_keyboard_focus_recursive(child.as_ref(), path) {
                return true;
            }
        }

        path.pop();
        false
    }

    fn focused_text_input_state_recursive(
        element: &dyn Element,
        around: Space,
        ancestor_clip: Option<Rect>,
    ) -> Option<TextInputElementState> {
        let space = around.enter(element);
        let absolute_origin = space.origin;

        let intersect = |a: Rect, b: Rect| {
            let left = a.left().max(b.left());
            let top = a.top().max(b.top());
            Rect::from_xywh(
                left,
                top,
                (a.right().min(b.right()) - left).max(0.0),
                (a.bottom().min(b.bottom()) - top).max(0.0),
            )
        };
        let local_clip = element
            .render_object()
            .and_then(|render| render.clip_bounds(absolute_origin))
            .map(|(rect, _)| space.to_window(rect));
        let clip = match (ancestor_clip, local_clip) {
            (Some(a), Some(b)) => Some(intersect(a, b)),
            (a, b) => a.or(b),
        };
        if element.wants_keyboard_focus()
            && let Some(mut state) = element.text_input_state()
        {
            state.editor_id = Some(element.id());
            state.input_rect.origin.x += absolute_origin.x;
            state.input_rect.origin.y += absolute_origin.y;
            state.input_rect = space.to_window(state.input_rect);
            if let Some(clip) = clip {
                state.input_rect = intersect(state.input_rect, clip);
            }
            // Keep the caret un-clipped so platform keyboard avoidance can
            // still reveal an editor that has moved outside its viewport.
            state.cursor_rect.origin.x += absolute_origin.x;
            state.cursor_rect.origin.y += absolute_origin.y;
            state.cursor_rect = space.to_window(state.cursor_rect);
            return Some(state);
        }

        let around = space.children_of(element);
        for child in element.children() {
            if let Some(state) =
                Self::focused_text_input_state_recursive(child.as_ref(), around, clip)
            {
                return Some(state);
            }
        }

        None
    }

    /// Dump the element tree structure for debugging
    pub fn dump(&self) {
        if !crate::debug::is_enabled() {
            return;
        }
        crate::logln!("[ElementTree] Dumping element tree:");
        if let Some(root) = self.root.as_deref() {
            self.dump_element(root, 0);
        } else {
            crate::logln!("  (empty)");
        }
        crate::logln!("[ElementTree] End of tree dump");
    }

    fn dump_element(&self, element: &dyn Element, depth: usize) {
        // Build indent string
        let mut indent = alloc::string::String::new();
        for _ in 0..depth {
            indent.push_str("  ");
        }

        let type_name = element.type_name_debug();
        let id = element.id().get();
        let children = element.children();

        crate::logln!(
            "{}[{}] id={} (children={})",
            indent,
            type_name,
            id,
            children.len()
        );

        for child in children {
            self.dump_element(child.as_ref(), depth + 1);
        }
    }
}

impl Default for ElementTree {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod text_input_tests {
    use super::*;
    use crate::element::LayoutConstraints;
    use crate::event::{Event, EventDispatcher, MouseEvent, ScrollSource, WheelPhase};
    use crate::state::State;
    use crate::view::{View, ViewExt};
    use crate::views::{ScrollView, TextField};

    #[test]
    fn input_bounds_respect_scroll_clip_without_clipping_caret_or_losing_identity() {
        let text = State::new("long text beyond viewport ".repeat(8));
        let root = ScrollView::new(
            TextField::new(text.clone())
                .autofocus(true)
                .frame(200.0, 60.0),
        )
        .both_axes()
        .content_size(200.0, 200.0)
        .frame(100.0, 40.0)
        .padding(10.0);
        let mut tree = ElementTree::new();
        tree.set_root(root.create_element());
        tree.layout(LayoutConstraints::tight(120.0, 60.0));
        let initial = tree.focused_text_input_state().unwrap();
        assert_eq!(initial.input_rect, Rect::from_xywh(10.0, 10.0, 100.0, 40.0));
        assert!(initial.cursor_rect.right() > initial.input_rect.right());
        assert_eq!(
            initial.editor_id,
            tree.find_keyboard_focus_path_ids().unwrap().last().copied()
        );
        tree.layout(LayoutConstraints::tight(120.0, 60.0));
        assert_eq!(
            tree.focused_text_input_state().unwrap().editor_id,
            initial.editor_id
        );

        let mut dispatcher = EventDispatcher::new();
        dispatcher.set_root(tree.root().unwrap().id());
        dispatcher.dispatch(
            &mut tree,
            &Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -1000.0,
                x: 20.0,
                y: 20.0,
                phase: WheelPhase::Started,
                source: ScrollSource::Trackpad,
            }),
        );
        let scrolled = tree.focused_text_input_state().unwrap();
        assert_eq!(scrolled.editor_id, initial.editor_id);
        assert_eq!(scrolled.input_rect.size.height, 0.0);
        assert!(!scrolled.input_rect.contains(Point::new(20.0, 20.0)));
        assert!(scrolled.cursor_rect.origin.y < initial.cursor_rect.origin.y);

        tree.set_root(TextField::new(text).autofocus(true).create_element());
        tree.layout(LayoutConstraints::tight(120.0, 60.0));
        assert_ne!(
            tree.focused_text_input_state().unwrap().editor_id,
            initial.editor_id
        );
    }
}
