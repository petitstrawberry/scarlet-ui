//! Layout of what changed, up to the first ancestor that it does not affect.

use crate::element::{Element, ElementId, ElementTree};
use crate::geometry::Size;
use alloc::vec::Vec;

/// Largest branch that is laid out on the chance that it keeps its size.
const MAX_BRANCH: usize = 512;

/// A branch whose layout is done, with nothing outside it affected.
pub(super) struct Settled {
    pub root: ElementId,
    /// Whether only its own elements have to be looked at again.
    pub contained: bool,
}

/// Lay out the part of the tree that a change at the end of `path` affects. Return
/// `None` if that is the whole tree.
pub(super) fn settle(
    tree: &mut ElementTree,
    path: &[ElementId],
    settled: &[Settled],
) -> Option<Settled> {
    let target = *path.last()?;
    if let Some(done) = settled
        .iter()
        .find(|done| done.root != target && path.contains(&done.root))
    {
        return Some(Settled {
            root: done.root,
            contained: done.contained,
        });
    }
    match settle_below(tree.root_mut()?.as_mut(), &path[1..], true, false) {
        Reach::Settled(settled) => Some(settled),
        Reach::Open(_) | Reach::Everything => None,
    }
}

enum Reach {
    Settled(Settled),
    /// The size of this element may have changed. Holds how many elements may
    /// be added to its branch, or `None` if it has to be laid out from above.
    Open(Option<usize>),
    /// An ancestor does not know how it was laid out.
    Everything,
}

/// `steady` tells whether every ancestor was offered one space only, `framed`
/// whether what this offers can depend on whether it hugs its content.
fn settle_below(
    element: &mut dyn Element,
    path: &[ElementId],
    steady: bool,
    framed: bool,
) -> Reach {
    element.set_layout_reuse(true);
    let steady = steady && !element.was_offered_repeatedly();
    let Some((next, rest)) = path.split_first() else {
        return Reach::Open(plain_branch(element, MAX_BRANCH));
    };
    let children = element.children();
    let has_siblings = children.len() > 1;
    let Some(index) = children.iter().position(|c| c.id() == *next) else {
        return Reach::Everything;
    };
    let framed_below = has_fixed_frame(element) || (framed && hugs_content(element));
    let child = element.children_mut()[index].as_mut();
    let budget = match settle_below(child, rest, steady, framed_below) {
        Reach::Open(budget) => budget,
        Reach::Settled(_) if watches_layout_below(element) => {
            return settle_watching(element, steady);
        }
        reached => return reached,
    };
    let Some(constraints) = element.last_layout_constraints() else {
        return Reach::Everything;
    };
    // An element that was itself measured repeatedly only knows the last time.
    if steady && budget.is_some() && element.relayout_child(index) == Some(true) {
        let child = element.children()[index].as_ref();
        return Reach::Settled(Settled {
            root: child.id(),
            contained: plain_branch(child, usize::MAX).is_some(),
        });
    }
    // Virtual content can exceed tight viewport constraints; its extent then
    // concerns the scroll owner. A stack that measures repeatedly can end with
    // a tight offer of the size that its child chose before.
    let given = Size::new(constraints.max_width, constraints.max_height);
    let asked_to_fill = !framed || !hugs_content(element);
    if steady && constraints.is_tight() && element.bounds().size == given && asked_to_fill {
        return if element.layout(constraints) == given {
            Reach::Settled(Settled {
                root: element.id(),
                contained: (budget.is_some() && !has_siblings && is_plain(element))
                    || plain_branch(element, usize::MAX).is_some(),
            })
        } else {
            // Content that previously fit has grown.
            Reach::Everything
        };
    }
    // Its branch is the one below with this element and its other children.
    let budget = budget
        .filter(|_| is_plain(element))
        .and_then(|budget| budget.checked_sub(1))
        .and_then(|budget| {
            if !has_siblings {
                return Some(budget);
            }
            element
                .children()
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .try_fold(budget, |budget, (_, child)| {
                    plain_branch(child.as_ref(), budget)
                })
        });
    Reach::Open(budget)
}

fn watches_layout_below(element: &dyn Element) -> bool {
    (element.render_object()).is_some_and(|object| object.watches_layout_below())
}

/// Lay out an element that looked at more than the size of its children, after
/// something below it has settled. That is kept, like its other children.
fn settle_watching(element: &mut dyn Element, steady: bool) -> Reach {
    let before = element.bounds().size;
    let Some(constraints) = element.last_layout_constraints().filter(|_| steady) else {
        return Reach::Everything;
    };
    if element.layout(constraints) != before {
        return Reach::Everything;
    }
    Reach::Settled(Settled {
        root: element.id(),
        contained: plain_branch(element, usize::MAX).is_some(),
    })
}

/// Whether a frame would let this choose its width or height.
fn hugs_content(element: &dyn Element) -> bool {
    element.hugs_content() != (false, false)
}

fn has_fixed_frame(element: &dyn Element) -> bool {
    use crate::views::modifiers::{ChainRenderObject, FrameRenderObject};

    element.render_object().is_some_and(|object| {
        let object = object.as_any();
        (object.downcast_ref()).is_some_and(FrameRenderObject::is_fixed)
            || (object.downcast_ref()).is_some_and(ChainRenderObject::has_fixed_frame)
    })
}

/// Whether this element does not depend on where it is in the window, or on
/// what is visible of it.
fn is_plain(element: &dyn Element) -> bool {
    element.render_object().is_none_or(|object| {
        !object.depends_on_viewport()
            && !object.owns_child_viewport()
            && !object.as_any().is::<crate::views::SelectRenderObject>()
    })
}

/// Whether nothing around this element depends on what is in it, apart from its
/// size.
pub(super) fn is_contained(element: &dyn Element) -> bool {
    plain_branch(element, usize::MAX).is_some()
}

/// What is left of the budget after counting this branch, if it is plain.
fn plain_branch(element: &dyn Element, budget: usize) -> Option<usize> {
    let budget = budget.checked_sub(1).filter(|_| is_plain(element))?;
    element
        .children()
        .iter()
        .try_fold(budget, |budget, child| plain_branch(child.as_ref(), budget))
}

/// The settled branches, each once.
pub(super) fn roots(settled: &[Settled]) -> Vec<ElementId> {
    let mut roots: Vec<_> = settled.iter().map(|settled| settled.root).collect();
    roots.sort_unstable();
    roots.dedup();
    roots
}
