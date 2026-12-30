//! Child reconciliation shared by component and render elements.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::event::{Event, FocusEvent, Phase};
use crate::pipeline::MountContext;
use crate::view::{View, ViewKey};

use super::{Element, ElementId, UpdateResult, focused_descendant_path, restore_focus_at_path};

fn keys_match(element: &dyn Element, view: &dyn View) -> bool {
    element.view_key() == view.key()
}

#[cfg(feature = "std")]
std::thread_local! {
    static DESCRIBES_ALL: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}
#[cfg(not(feature = "std"))]
static DESCRIBES_ALL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn describe_all(all: bool) -> bool {
    #[cfg(feature = "std")]
    {
        DESCRIBES_ALL.replace(all)
    }
    #[cfg(not(feature = "std"))]
    {
        DESCRIBES_ALL.swap(all, core::sync::atomic::Ordering::Relaxed)
    }
}

fn describes_all() -> bool {
    #[cfg(feature = "std")]
    {
        DESCRIBES_ALL.get()
    }
    #[cfg(not(feature = "std"))]
    {
        DESCRIBES_ALL.load(core::sync::atomic::Ordering::Relaxed)
    }
}

/// While this exists and `all` is set, views are described again even if they
/// are the same as before: something changed that they cannot tell.
pub(crate) struct Describing(bool);

impl Describing {
    pub(crate) fn new(all: bool) -> Self {
        Self(describe_all(all))
    }
}

impl Drop for Describing {
    fn drop(&mut self) {
        describe_all(self.0);
    }
}

/// Whether an element showing `current`, described in `environment`, can be left
/// as it is. States that it listens to update it by themselves.
pub(super) fn update_changes_nothing(
    new: &dyn View,
    current: &dyn View,
    environment: &crate::environment::Values,
) -> bool {
    new.is_unchanged_from(current)
        && environment.is_current()
        // Running animations have to end.
        && !crate::animation::current_transaction().disables_animations
        && !describes_all()
}

fn update_retained_child(
    child: &mut Box<dyn Element>,
    view: &dyn View,
    mount_context: Option<MountContext>,
) -> UpdateResult {
    let queued = mount_context.and_then(|context| {
        let owner = context.pipeline_id();
        crate::animation::pending::transaction_for_child(owner, child.id())
            .map(|transaction| (owner, transaction))
    });
    if let Some((owner, transaction)) = queued {
        crate::animation::pending::with_element_transaction(owner, transaction, || {
            child.update(view)
        })
    } else {
        child.update(view)
    }
}

fn replace_child(
    child: &mut Option<Box<dyn Element>>,
    new_view: &dyn View,
    mount_context: Option<MountContext>,
    preserve_focus: bool,
) {
    let focused_path = preserve_focus
        .then(|| {
            child
                .as_ref()
                .and_then(|element| focused_descendant_path(element.as_ref()))
        })
        .flatten();

    if let Some(mut old_child) = child.take()
        && mount_context.is_some()
    {
        old_child.unmount();
    }

    let mut new_child = new_view.create_element();
    if let Some(context) = mount_context {
        new_child.mount(&context);
        if let Some(path) = focused_path.as_deref() {
            restore_focus_at_path(new_child.as_mut(), path);
        }
    }
    *child = Some(new_child);
}

/// A leaving view is out of the model although it is still painted: it gives up
/// focus, and sheets it presents leave together with it.
fn retire(element: &mut dyn Element, context: MountContext) {
    if element.wants_keyboard_focus() {
        element.handle_event(&Event::Focus(FocusEvent::Lost), Phase::Target);
    }
    if element
        .render_object()
        .and_then(|object| {
            object
                .as_any()
                .downcast_ref::<crate::views::modal::PresenterRenderObject>()
        })
        .is_some_and(|presenter| presenter.is_presented())
    {
        crate::pipeline::mark_presentations_changed(context.pipeline_id());
    }
    for child in element.children_mut() {
        retire(child.as_mut(), context);
    }
}

/// Take a view out of the model. Returns the Element while its exit transition
/// still has to be presented; otherwise it is unmounted here.
fn remove_child(
    mut child: Box<dyn Element>,
    mount_context: Option<MountContext>,
    keep_leaving: bool,
) -> Option<Box<dyn Element>> {
    let context = mount_context?;
    let finish_now = crate::animation::current_transaction().disables_animations;
    let keep = if child.is_leaving() {
        !finish_now && !child.removal_finished()
    } else {
        keep_leaving && child.begin_removal()
    };
    if keep {
        retire(child.as_mut(), context);
        Some(child)
    } else {
        child.unmount();
        None
    }
}

fn insert_child(
    view: &dyn View,
    mount_context: Option<MountContext>,
    focus: Option<&[usize]>,
) -> Box<dyn Element> {
    let mut child = view.create_element();
    if let Some(context) = mount_context {
        child.mount(&context);
        child.begin_insertion();
        if let Some(path) = focus {
            restore_focus_at_path(child.as_mut(), path);
        }
    }
    child
}

/// Children were inserted, removed or reordered: let containers present the
/// resulting positions with the animation of the change, if it has one.
fn structure_changed(mount_context: Option<MountContext>) {
    if let Some(context) = mount_context
        && let Some(animation) = crate::animation::current_transaction().effective_animation()
    {
        crate::animation::animate_next_layout(context.pipeline_id(), animation);
    }
}

/// Unmount children whose exit has ended; returns whether there were any.
pub(crate) fn release_removed(children: &mut Vec<Box<dyn Element>>) -> bool {
    let count = children.len();
    children.retain_mut(|child| {
        let finished = child.removal_finished();
        if finished {
            child.unmount();
        }
        !finished
    });
    children.len() != count
}

/// Reuse a child that is still leaving for a view that has come back.
fn revive_child(
    leaving: &mut [Box<dyn Element>],
    view: &dyn View,
    mount_context: Option<MountContext>,
) -> Option<usize> {
    let index = (0..leaving.len()).rev().find(|&index| {
        keys_match(leaving[index].as_ref(), view)
            && !matches!(
                update_retained_child(&mut leaving[index], view, mount_context),
                UpdateResult::Replaced
            )
    })?;
    leaving[index].cancel_removal();
    Some(index)
}

/// The child of a component, plus earlier children that are still animating
/// out. The ordinary single child needs no list allocation.
pub(crate) enum ChildSlot {
    Single(Option<Box<dyn Element>>),
    /// Leaving children first, painted below the current child if there is one.
    Leaving {
        children: Vec<Box<dyn Element>>,
        current: bool,
    },
}

impl ChildSlot {
    fn new(current: Option<Box<dyn Element>>, mut leaving: Vec<Box<dyn Element>>) -> Self {
        if leaving.is_empty() {
            return Self::Single(current);
        }
        let has_current = current.is_some();
        leaving.extend(current);
        Self::Leaving {
            children: leaving,
            current: has_current,
        }
    }

    #[allow(clippy::type_complexity)]
    fn take(&mut self) -> (Option<Box<dyn Element>>, Vec<Box<dyn Element>>) {
        match core::mem::replace(self, Self::Single(None)) {
            Self::Single(child) => (child, Vec::new()),
            Self::Leaving {
                mut children,
                current,
            } => (current.then(|| children.pop()).flatten(), children),
        }
    }

    pub fn as_slice(&self) -> &[Box<dyn Element>] {
        match self {
            Self::Single(child) => child.as_slice(),
            Self::Leaving { children, .. } => children,
        }
    }

    pub fn as_mut_slice(&mut self) -> &mut [Box<dyn Element>] {
        match self {
            Self::Single(child) => child.as_mut_slice(),
            Self::Leaving { children, .. } => children,
        }
    }

    pub fn current(&self) -> Option<&dyn Element> {
        match self {
            Self::Single(child) => child.as_deref(),
            Self::Leaving { children, current } => children
                .last()
                .filter(|_| *current)
                .map(|child| child.as_ref()),
        }
    }

    pub fn current_mut(&mut self) -> Option<&mut Box<dyn Element>> {
        match self {
            Self::Single(child) => child.as_mut(),
            Self::Leaving { children, current } => children.last_mut().filter(|_| *current),
        }
    }

    pub fn has_leaving(&self) -> bool {
        matches!(self, Self::Leaving { .. })
    }

    pub fn release_removed(&mut self) -> bool {
        if !self.has_leaving() {
            return false;
        }
        let (current, mut leaving) = self.take();
        let released = release_removed(&mut leaving);
        *self = Self::new(current, leaving);
        released
    }

    pub fn update(
        &mut self,
        view: Option<&dyn View>,
        mount_context: Option<MountContext>,
    ) -> UpdateResult {
        let mut focus = None;
        match (self.current_mut(), view) {
            (None, None) => return UpdateResult::NoChange,
            (Some(child), Some(view)) if keys_match(child.as_ref(), view) => {
                match update_retained_child(child, view, mount_context) {
                    UpdateResult::Replaced => focus = focused_descendant_path(child.as_ref()),
                    UpdateResult::Updated => {
                        // See update_child: keep the changed child itself dirty.
                        if let Some(context) = mount_context {
                            crate::pipeline::mark_element_needs_layout(
                                context.pipeline_id(),
                                child.id(),
                            );
                        }
                        return UpdateResult::Updated;
                    }
                    UpdateResult::NoChange => return UpdateResult::NoChange,
                }
            }
            _ => {}
        }
        let (old, mut leaving) = self.take();
        let revived = view
            .and_then(|view| revive_child(&mut leaving, view, mount_context))
            .map(|index| leaving.remove(index));
        let leaving: Vec<_> = leaving
            .into_iter()
            .chain(old)
            .filter_map(|child| remove_child(child, mount_context, true))
            .collect();
        let current = revived
            .or_else(|| view.map(|view| insert_child(view, mount_context, focus.as_deref())));
        *self = Self::new(current, leaving);
        structure_changed(mount_context);
        UpdateResult::Updated
    }
}

/// Reconcile one optional Element with one optional View description.
pub(crate) fn update_child(
    child: &mut Option<Box<dyn Element>>,
    new_view: Option<&dyn View>,
    mount_context: Option<MountContext>,
) -> UpdateResult {
    match (child.as_mut(), new_view) {
        (None, None) => UpdateResult::NoChange,
        (Some(_), None) => {
            if let Some(mut old_child) = child.take()
                && mount_context.is_some()
            {
                old_child.unmount();
            }
            UpdateResult::Updated
        }
        (None, Some(view)) => {
            replace_child(child, view, mount_context, false);
            UpdateResult::Updated
        }
        (Some(old_child), Some(view)) if keys_match(old_child.as_ref(), view) => {
            match update_retained_child(old_child, view, mount_context) {
                UpdateResult::Replaced => {
                    replace_child(child, view, mount_context, true);
                    UpdateResult::Updated
                }
                UpdateResult::Updated => {
                    // Reconciliation can begin at an ancestor outside a
                    // RepaintBoundary while the actual changed RenderObject is
                    // nested inside it. Keep the changed child's identity in
                    // the dirty queues; otherwise only the ancestor is painted
                    // and a retained descendant boundary can legally reuse
                    // stale content.
                    if let Some(context) = mount_context {
                        crate::pipeline::mark_element_needs_layout(
                            context.pipeline_id(),
                            old_child.id(),
                        );
                    }
                    UpdateResult::Updated
                }
                UpdateResult::NoChange => UpdateResult::NoChange,
            }
        }
        (Some(_), Some(view)) => {
            replace_child(child, view, mount_context, false);
            UpdateResult::Updated
        }
    }
}

fn matching_old_child(
    old_children: &VecDeque<Box<dyn Element>>,
    new_key: Option<&ViewKey>,
) -> Option<usize> {
    old_children
        .iter()
        .position(|child| child.view_key() == new_key && !child.is_leaving())
}

/// Return leaving children to a list, each after the sibling it used to follow,
/// so that they keep their place in paint order.
fn restore_leaving(
    children: &mut Vec<Box<dyn Element>>,
    leaving: Vec<Box<dyn Element>>,
    old_order: &[ElementId],
) {
    for child in leaving {
        let old_index = old_order.iter().position(|id| *id == child.id());
        let index = old_order[..old_index.unwrap_or(0)]
            .iter()
            .rev()
            .find_map(|id| children.iter().position(|child| child.id() == *id))
            .map_or(0, |index| index + 1);
        children.insert(index, child);
    }
}

/// Reconcile sibling Elements with a newly built list of View descriptions.
///
/// With `keep_leaving`, removed children that have an exit transition stay in
/// the list, outside layout, until it ends.
pub(crate) fn update_children(
    children: &mut Vec<Box<dyn Element>>,
    new_views: &[impl core::ops::Deref<Target = dyn View>],
    mount_context: Option<MountContext>,
    keep_leaving: bool,
) -> UpdateResult {
    // Most rebuilds keep the sibling order and keys. Update those slots in
    // place instead of allocating a new vector and shifting every remaining
    // sibling with remove(0). Keyed moves still use the general matcher below.
    if children.len() == new_views.len()
        && children
            .iter()
            .zip(new_views)
            .all(|(child, view)| keys_match(child.as_ref(), &**view) && !child.is_leaving())
    {
        let mut result = UpdateResult::NoChange;
        let mut leaving = Vec::new();
        for (index, view) in new_views.iter().enumerate() {
            match update_retained_child(&mut children[index], &**view, mount_context) {
                UpdateResult::NoChange => {}
                UpdateResult::Updated => {
                    if let Some(context) = mount_context {
                        crate::pipeline::mark_element_needs_layout(
                            context.pipeline_id(),
                            children[index].id(),
                        );
                    }
                    result = UpdateResult::Updated;
                }
                UpdateResult::Replaced => {
                    let old = children.remove(index);
                    let focus = focused_descendant_path(old.as_ref());
                    if let Some(old) = remove_child(old, mount_context, keep_leaving) {
                        leaving.push((index, old));
                    }
                    let child = insert_child(&**view, mount_context, focus.as_deref());
                    children.insert(index, child);
                    structure_changed(mount_context);
                    result = UpdateResult::Updated;
                }
            }
        }
        // Paint each leaving child just below its replacement.
        for (index, child) in leaving.into_iter().rev() {
            children.insert(index, child);
        }
        return result;
    }

    // Matches are mostly taken from the front.
    let mut old_children = VecDeque::from(core::mem::take(children));
    let old_order: Vec<ElementId> = old_children.iter().map(|child| child.id()).collect();
    let mut new_children = Vec::with_capacity(new_views.len());
    let mut leaving: Vec<Box<dyn Element>> = Vec::new();
    let mut result = UpdateResult::NoChange;
    let mut structure = false;

    for view in new_views {
        let old_index = matching_old_child(&old_children, view.key());
        structure |= old_index != Some(0);
        let child = old_index.and_then(|index| old_children.remove(index));
        let mut focus = None;
        let retained = child.and_then(|mut child| {
            match update_retained_child(&mut child, &**view, mount_context) {
                UpdateResult::NoChange => Some(child),
                UpdateResult::Updated => {
                    if let Some(context) = mount_context {
                        crate::pipeline::mark_element_needs_layout(
                            context.pipeline_id(),
                            child.id(),
                        );
                    }
                    result = UpdateResult::Updated;
                    Some(child)
                }
                UpdateResult::Replaced => {
                    focus = focused_descendant_path(child.as_ref());
                    leaving.extend(remove_child(child, mount_context, keep_leaving));
                    structure = true;
                    None
                }
            }
        });
        // Only an explicit key says that a leaving sibling is the same item.
        let retained = retained.or_else(|| {
            view.key()
                .and_then(|_| revive_child(old_children.make_contiguous(), &**view, mount_context))
                .and_then(|index| old_children.remove(index))
        });
        new_children.push(
            retained.unwrap_or_else(|| insert_child(&**view, mount_context, focus.as_deref())),
        );
    }

    for child in old_children {
        structure |= !child.is_leaving();
        leaving.extend(remove_child(child, mount_context, keep_leaving));
    }
    if structure {
        structure_changed(mount_context);
        result = UpdateResult::Updated;
    }
    if !leaving.is_empty() {
        // Replacements were collected before the leftovers; restore old order.
        leaving.sort_by_key(|child| old_order.iter().position(|id| *id == child.id()));
        restore_leaving(&mut new_children, leaving, &old_order);
    }

    *children = new_children;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::ViewExt;
    use crate::views::Text;

    #[test]
    fn matching_key_preserves_element_identity() {
        let first = Text::new("before").key(7usize);
        let mut child = Some(first.create_element());
        let original_id = child.as_ref().expect("child should exist").id();

        let next = Text::new("after").key(7usize);
        assert!(matches!(
            update_child(&mut child, Some(&next), None),
            UpdateResult::Updated
        ));
        assert_eq!(
            child.as_ref().expect("child should exist").id(),
            original_id
        );
    }

    #[test]
    fn changed_key_replaces_element_identity() {
        let first = Text::new("before").key(7usize);
        let mut child = Some(first.create_element());
        let original_id = child.as_ref().expect("child should exist").id();

        let next = Text::new("after").key(8usize);
        update_child(&mut child, Some(&next), None);

        assert_ne!(
            child.as_ref().expect("child should exist").id(),
            original_id
        );
    }

    #[test]
    fn stable_siblings_preserve_identity_around_type_replacement() {
        let mut children: Vec<Box<dyn Element>> = (0usize..128)
            .map(|i| Text::new("old").key(i).create_element())
            .collect();
        let ids: Vec<_> = children.iter().map(|c| c.id()).collect();
        let views: Vec<Box<dyn View>> = (0usize..128)
            .map(|i| {
                if i == 64 {
                    Box::new(crate::views::Spacer::new().key(i)) as Box<dyn View>
                } else {
                    Box::new(Text::new("new").key(i)) as Box<dyn View>
                }
            })
            .collect();
        assert!(matches!(
            update_children(&mut children, &views, None, false),
            UpdateResult::Updated
        ));
        for (i, child) in children.iter().enumerate() {
            if i == 64 {
                assert_ne!(child.id(), ids[i]);
            } else {
                assert_eq!(child.id(), ids[i]);
            }
        }
    }

    #[test]
    fn keyed_sibling_move_preserves_each_identity() {
        let first = Text::new("one").key(1usize);
        let second = Text::new("two").key(2usize);
        let mut children = alloc::vec![first.create_element(), second.create_element()];
        let first_id = children[0].id();
        let second_id = children[1].id();

        let result = update_children(
            &mut children,
            &[
                Box::new(Text::new("two updated").key(2usize)) as Box<dyn View>,
                Box::new(Text::new("one updated").key(1usize)),
            ],
            None,
            false,
        );

        assert!(matches!(result, UpdateResult::Updated));
        assert_eq!(children[0].id(), second_id);
        assert_eq!(children[1].id(), first_id);
    }
}
