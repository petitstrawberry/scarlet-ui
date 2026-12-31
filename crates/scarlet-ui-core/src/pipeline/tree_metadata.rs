//! Cached scene/input facts. Paint invalidations refresh only their live branch;
//! layout and external tree access retain a conservative full-tree fallback.
use super::owner::PrepaintChanges;
use crate::element::layout_state;
use crate::element::{Element, ElementId, ElementTree};
use crate::event::InputObserver;
use crate::views::modifiers::{FocusMark, FocusedRenderObject};
use alloc::boxed::Box;
use alloc::vec::Vec;
use hashbrown::{HashMap, HashSet};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Facts {
    backdrop: bool,
    extension: bool,
    opacity: bool,
    focusable: bool,
    focused: bool,
    popup: bool,
    select: bool,
    window: bool,
    /// What a view that reports the focus inside it asks for.
    focus_mark: Option<FocusMark>,
    watches_hover: bool,
    watches_modifiers: bool,
    scroll: (bool, bool, bool),
}
impl Facts {
    fn read(element: &dyn Element) -> Self {
        let object = element.render_object();
        let select = object.and_then(|r| {
            r.as_any()
                .downcast_ref::<crate::views::SelectRenderObject>()
        });
        let observer = object.and_then(|r| r.input_observer());
        Self {
            backdrop: object.is_some_and(|r| r.reads_backdrop()),
            extension: object.is_some_and(|r| r.emits_paint_extension()),
            opacity: object.is_some_and(|r| r.has_opacity_scope()),
            focusable: element.accepts_keyboard_focus(),
            focused: element.wants_keyboard_focus(),
            scroll: (
                element.view_key().is_some(),
                object.is_some_and(|r| r.depends_on_viewport()),
                object.is_some_and(|r| r.owns_child_viewport()),
            ),
            popup: select.is_some_and(|r| r.shows_popup()),
            select: select.is_some(),
            window: object.is_some_and(|r| r.as_any().is::<crate::views::WindowRenderObject>()),
            focus_mark: FocusedRenderObject::of(element).map(|object| object.read_mark()),
            watches_hover: matches!(observer, Some(InputObserver::Hover(_))),
            watches_modifiers: matches!(observer, Some(InputObserver::Modifiers(_))),
        }
    }
}
impl Facts {
    fn asks_for_focus(&self) -> bool {
        self.focus_mark
            .is_some_and(|(request, _)| request.is_some())
    }
}

/// How many views report the focus inside them, and how many of these ask for
/// something. That can be more than there are, but not less.
#[derive(Clone, Copy)]
pub(crate) struct FocusMarks {
    pub total: usize,
    pub requests: usize,
}

/// How many views watch the pointer over them, and how many the modifier keys.
#[derive(Clone, Copy, Default)]
pub(crate) struct InputObservers {
    pub hover: usize,
    pub modifiers: usize,
}

/// What to look at below an element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Below {
    /// Only children that it did not have.
    New,
    /// What was laid out or reported since the last look at the whole tree.
    Changed,
    All,
}

/// How many children are the same at the start and at the end. Most changes are
/// in one place, with the same children around it.
fn unchanged_ends(old: &[ElementId], new: &[Box<dyn Element>]) -> (usize, usize) {
    let same = |(old, new): &(&ElementId, &Box<dyn Element>)| **old == new.id();
    let before = old.iter().zip(new).take_while(same).count();
    let after = (old[before..].iter().rev().zip(new[before..].iter().rev()))
        .take_while(same)
        .count();
    (before, after)
}

/// The former children that are not among the current ones.
fn absent(
    old: &[ElementId],
    new: &[Box<dyn Element>],
    (before, after): (usize, usize),
) -> Vec<ElementId> {
    let (old, new) = (&old[before..old.len() - after], &new[before..]);
    if old.is_empty() {
        return Vec::new();
    }
    let new: HashSet<_> = new[..new.len() - after].iter().map(|c| c.id()).collect();
    old.iter().copied().filter(|id| !new.contains(id)).collect()
}

struct Node {
    parent: Option<ElementId>,
    children: Vec<ElementId>,
    facts: Facts,
}
#[derive(Default)]
pub(super) struct TreeMetadata {
    root: Option<ElementId>,
    nodes: HashMap<ElementId, Node>,
    counts: [usize; 10],
    path_scratch: Vec<ElementId>,
    branch_scratch: Vec<ElementId>,
    refreshed_scratch: Vec<ElementId>,
    /// The layout pass that began after the last look at the whole tree.
    synced: u32,
    /// What was reported as changed, and everything around it.
    open: HashSet<ElementId>,
    /// Those reported with everything below them.
    subtrees: HashSet<ElementId>,
    #[cfg(test)]
    pub visits: usize,
}
#[derive(Default)]
pub(super) struct Changes {
    pub input: bool,
    pub topology: bool,
    pub popup: bool,
    pub scroll: bool,
    /// Whether elements changed that had no layout.
    pub settled: bool,
}
impl Changes {
    /// Let elements look again at what may have changed below them.
    pub fn note(&self) {
        if self.settled {
            crate::element::invalidate_scroll_structure();
        } else if self.topology || self.scroll {
            crate::element::note_layout();
        }
    }
}
impl TreeMetadata {
    pub fn clear(&mut self) {
        self.root = None;
        self.nodes.clear();
        self.counts = [0; 10];
    }
    pub fn dependencies(&self) -> (bool, bool, bool) {
        (
            self.counts[0] != 0,
            self.counts[1] != 0,
            self.counts[2] != 0,
        )
    }
    #[cfg(test)]
    pub fn counts(&self) -> [usize; 6] {
        core::array::from_fn(|index| self.counts[index])
    }
    /// How many elements want keyboard focus.
    pub fn focus_claims(&self) -> usize {
        self.counts[3]
    }
    pub fn focus_marks(&self) -> FocusMarks {
        FocusMarks {
            total: self.counts[6],
            requests: self.counts[7],
        }
    }
    pub fn input_observers(&self) -> InputObservers {
        InputObservers {
            hover: self.counts[8],
            modifiers: self.counts[9],
        }
    }
    /// Look again at a view that reports the focus, after its request was dealt
    /// with. Otherwise it would count until it is next described.
    pub fn refresh_focus_mark(&mut self, element: &dyn Element) {
        let mark = FocusedRenderObject::of(element).map(|object| object.read_mark());
        if let Some(node) = self.nodes.get_mut(&element.id()) {
            let asked = node.facts.asks_for_focus();
            node.facts.focus_mark = mark;
            match (asked, node.facts.asks_for_focus()) {
                (true, false) => self.counts[7] -= 1,
                (false, true) => self.counts[7] += 1,
                _ => {}
            }
        }
    }
    /// How many selects and windows there are, unless the tree is not known.
    pub fn selects_and_windows(&self, tree: &ElementTree) -> Option<(usize, usize)> {
        let known = self.root.is_some() && self.root == tree.root().map(|root| root.id());
        known.then_some((self.counts[4], self.counts[5]))
    }
    fn count(&mut self, facts: Facts, add: bool) {
        for (total, present) in self.counts.iter_mut().zip([
            facts.backdrop,
            facts.extension,
            facts.opacity,
            facts.focused,
            facts.select,
            facts.window,
            facts.focus_mark.is_some(),
            facts.asks_for_focus(),
            facts.watches_hover,
            facts.watches_modifiers,
        ]) {
            if present {
                if add {
                    *total += 1;
                } else {
                    *total -= 1;
                }
            }
        }
    }
    fn remove(&mut self, id: ElementId, changes: &mut Changes) {
        if let Some(node) = self.nodes.remove(&id) {
            self.count(node.facts, false);
            changes.input |=
                node.facts.focusable || node.facts.focused || node.facts.focus_mark.is_some();
            changes.popup |= node.facts.popup;
            changes.topology = true;
            for child in node.children {
                if self
                    .nodes
                    .get(&child)
                    .is_some_and(|node| node.parent == Some(id))
                {
                    self.remove(child, changes);
                }
            }
        }
    }
    /// Take over an element that is new or changed. Return whether that concerns
    /// its place or its children, and how many of these are the same as before
    /// at the start and at the end.
    fn replace(
        &mut self,
        element: &dyn Element,
        parent: Option<ElementId>,
        facts: Facts,
        changes: &mut Changes,
    ) -> (bool, (usize, usize)) {
        let id = element.id();
        let mut same = (0, 0);
        let mut previous = self.nodes.remove(&id);
        let mut topology = previous.as_ref().is_none_or(|node| {
            node.parent != parent
                || !node
                    .children
                    .iter()
                    .copied()
                    .eq(element.children().iter().map(|child| child.id()))
        });
        if let Some(old) = &previous {
            self.count(old.facts, false);
            changes.input |= old.facts.focusable != facts.focusable
                || old.facts.focused != facts.focused
                || old.facts.focus_mark != facts.focus_mark;
            changes.popup |= old.facts.popup != facts.popup;
            changes.scroll |= old.facts.scroll != facts.scroll;
            changes.settled |= (topology || old.facts.scroll != facts.scroll)
                && layout_state::unchanged_since(element, self.synced);
            same = unchanged_ends(&old.children, element.children());
            if topology {
                for old_child in absent(&old.children, element.children(), same) {
                    let node = self.nodes.get(&old_child);
                    if node.is_some_and(|node| node.parent == Some(id)) {
                        self.remove(old_child, changes);
                    }
                }
            }
        } else {
            changes.input |= facts.focusable || facts.focused || facts.focus_mark.is_some();
            changes.popup |= facts.popup;
        }
        self.count(facts, true);
        changes.topology |= topology;
        // Self-paint does not promise topology changes, but detect changed direct
        // children anyway so a custom element cannot leave stale scene flags.
        topology |= previous.is_none();
        let mut children = previous
            .as_mut()
            .map_or_else(Vec::new, |node| core::mem::take(&mut node.children));
        if topology {
            children.clear();
            children.extend(element.children().iter().map(|child| child.id()));
        }
        self.nodes.insert(
            id,
            Node {
                parent,
                children,
                facts,
            },
        );
        (topology, same)
    }
    fn sync_branch(
        &mut self,
        element: &dyn Element,
        parent: Option<ElementId>,
        below: Below,
        changes: &mut Changes,
    ) {
        #[cfg(test)]
        {
            self.visits += 1;
        }
        let id = element.id();
        if below == Below::Changed
            && self.nodes.get(&id).is_some_and(|n| n.parent == parent)
            && !self.open.contains(&id)
            && layout_state::same_structure_since(element, self.synced)
        {
            return;
        }
        let facts = Facts::read(element);
        let same = self.nodes.get(&id).is_some_and(|node| {
            node.parent == parent
                && node.facts == facts
                && (node.children.iter().copied())
                    .eq(element.children().iter().map(|child| child.id()))
        });
        let (topology, (before, after)) = if same {
            (false, (element.children().len(), 0))
        } else {
            self.replace(element, parent, facts, changes)
        };
        let below = match below {
            Below::New if topology => Below::All,
            Below::New => return,
            below => below,
        };
        let all = below == Below::All || self.subtrees.contains(&id);
        let below = if all { Below::All } else { below };
        let after = element.children().len() - after;
        for (index, child) in element.children().iter().enumerate() {
            // One that was here before is known to belong here.
            if below == Below::Changed
                && (index < before || index >= after)
                && !self.open.contains(&child.id())
                && layout_state::same_structure_since(child.as_ref(), self.synced)
            {
                continue;
            }
            self.sync_branch(child.as_ref(), Some(id), below, changes);
        }
    }
    fn depth(&self, id: ElementId) -> usize {
        let mut depth = 0;
        let mut current = Some(id);
        while let Some(id) = current {
            depth += 1;
            let Some(node) = self.nodes.get(&id) else {
                return usize::MAX;
            };
            current = node.parent;
        }
        depth
    }
    fn path_into(&self, tree: &ElementTree, id: ElementId, path: &mut Vec<ElementId>) -> bool {
        path.clear();
        let mut current = Some(id);
        while let Some(id) = current {
            path.push(id);
            let Some(node) = self.nodes.get(&id) else {
                return tree.find_path_ids_into(*path.first().unwrap(), path);
            };
            current = node.parent;
        }
        path.reverse();
        true
    }
    /// Compare the tree, passing over what `scope` rules out as unchanged. Look
    /// at all of it without one.
    fn rebuild(&mut self, root: &dyn Element, scope: Option<&PrepaintChanges>) -> Changes {
        if self.root != Some(root.id()) {
            self.clear();
        }
        self.root = Some(root.id());
        let mut changes = Changes::default();
        // A conservative metadata refresh is not itself a structural change.
        // Compare existing facts even on dense paint and ancestry recovery.
        self.open.clear();
        self.subtrees.clear();
        if let Some(scope) = scope {
            for id in scope.branches.iter().chain(&scope.self_paint) {
                let mut next = Some(*id);
                while let Some(id) = next.filter(|id| self.open.insert(*id)) {
                    next = self.nodes.get(&id).and_then(|node| node.parent);
                }
            }
            self.subtrees.extend(
                scope
                    .branches
                    .iter()
                    .filter(|id| scope.laid_out.binary_search(id).is_err()),
            );
        }
        let below = if scope.is_some() {
            Below::Changed
        } else {
            Below::All
        };
        self.sync_branch(root, None, below, &mut changes);
        self.synced = layout_state::begin_pass();
        changes.input |= changes.topology;
        // Do not retain a formerly large virtual page indefinitely after removal.
        if self.nodes.capacity() > self.nodes.len().saturating_mul(4).max(256) {
            self.nodes.shrink_to(self.nodes.len().saturating_mul(2));
        }
        changes
    }
    pub fn sync(&mut self, tree: &ElementTree, scope: &PrepaintChanges) -> Changes {
        let mut changes = Changes::default();
        let Some(root) = tree.root() else {
            changes.topology = self.root.is_some();
            changes.input = changes.topology;
            self.clear();
            return changes;
        };
        if self.root != Some(root.id()) || scope.geometry || scope.branches.len() > 64 {
            return self.rebuild(root, Some(scope));
        }
        // Shallow branches first coalesce parent/child invalidations. Reuse
        // scratch even for ordinary paint, so a motion burst does not replace
        // the removed tree walks with per-frame ancestry allocations.
        let mut branches = core::mem::take(&mut self.branch_scratch);
        branches.clear();
        branches.extend_from_slice(&scope.branches);
        branches.sort_unstable_by_key(|id| self.depth(*id));
        let mut refreshed = core::mem::take(&mut self.refreshed_scratch);
        refreshed.clear();
        let mut path = core::mem::take(&mut self.path_scratch);
        let mut invalid = false;
        for id in &branches {
            if !self.path_into(tree, *id, &mut path) {
                continue;
            }
            if path.iter().any(|id| refreshed.contains(id)) {
                continue;
            }
            if let Some((element, _)) = tree.element_and_absolute_origin_for_path(&path) {
                self.sync_branch(
                    element,
                    path.iter().rev().nth(1).copied(),
                    Below::All,
                    &mut changes,
                );
                refreshed.push(*id);
            } else {
                invalid = true;
                break;
            }
        }
        if !invalid {
            for id in &scope.self_paint {
                if !self.path_into(tree, *id, &mut path) {
                    continue;
                }
                if path.iter().any(|id| refreshed.contains(id)) {
                    continue;
                }
                if let Some((element, _)) = tree.element_and_absolute_origin_for_path(&path) {
                    self.sync_branch(
                        element,
                        path.iter().rev().nth(1).copied(),
                        Below::New,
                        &mut changes,
                    );
                } else {
                    invalid = true;
                    break;
                }
            }
        }
        self.path_scratch = path;
        self.branch_scratch = branches;
        self.refreshed_scratch = refreshed;
        // Reparenting/custom reconciliation invalidates cached ancestry. Do one
        // conservative refresh rather than silently trusting an obsolete route.
        if invalid {
            return self.rebuild(root, None);
        }
        changes.input |= changes.topology;
        changes
    }
}
