//! Element module - runtime components for ScarletUI

pub(crate) mod accessibility;
mod component;
mod dirty;
mod element;
mod focus;
mod hstack;
mod id;
pub(crate) mod layout_state;
mod offers;
mod reconcile;
mod render;
mod space;
pub(crate) mod tree;
mod vstack;

pub(crate) use element::Sealed;
pub use component::ComponentElement;
/// For `backend`.
pub(crate) mod parts {
    pub use super::{dirty::DirtyFlags, element::ScrollAnchor};
}
pub(crate) use parts::*;
pub use element::{
    Element, LayoutConstraints, TextInputElementState, UpdateResult, WindowSizeLimits,
};
pub(crate) use focus::{focused_descendant_path, restore_focus_at_path};
/// What stacks are in the tree, for `backend::objects`.
pub(crate) mod objects {
    pub use super::{hstack::HStackElement, vstack::VStackElement};
}
pub use id::ElementId;
pub(crate) use layout_state::LayoutState;
use offers::Offers;
pub(crate) use reconcile::{
    ChildSlot, Describing, release_removed, remove_child, update_child, update_children,
};
pub(crate) use render::ChildViews;
pub use render::{RenderElement, RenderObject, ScrollOffsetUpdate};
pub(crate) use space::{Space, children_at, is_hit, point_for_children, subtree_transform};
pub(crate) use tree::invalidate_layouts_below;
pub(crate) use tree::ElementTree;

// What an element remembers about the structure below it. While its last layout
// is valid, only this revision and that layout count.
static SCROLL_STRUCTURE_REVISION: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(1);
// Other elements cannot tell what changed below them, so any layout counts.
static LAYOUT_REVISION: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);
/// A layout was done, or something else was reported to the elements around it.
pub(crate) fn note_layout() {
    LAYOUT_REVISION.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}
pub(crate) fn layout_revision() -> usize {
    LAYOUT_REVISION.load(core::sync::atomic::Ordering::Relaxed)
}
/// The structure changed without a layout.
pub(crate) fn invalidate_scroll_structure() {
    note_layout();
    SCROLL_STRUCTURE_REVISION.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}
pub(crate) fn scroll_structure_revision() -> usize {
    SCROLL_STRUCTURE_REVISION.load(core::sync::atomic::Ordering::Relaxed)
}
