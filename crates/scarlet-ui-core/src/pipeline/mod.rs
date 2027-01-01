//! Pipeline module - Rendering pipeline orchestration
//!
//! This module provides the PipelineOwner and RenderingPipeline for orchestrating
//! the build, layout, and paint phases.

pub(crate) mod backing;
mod damage;
pub(crate) mod layers;
mod local_layout;
mod owner;
mod registry;
mod rendering;
mod retained_paint;
mod tree_metadata;

#[doc(inline)]
pub use crate::renderer::PresentedFrame;
/// What a pipeline is made of, for `backend`.
pub(crate) mod parts {
    pub use super::owner::{DirtyPhase, MountContext, PipelineId, PipelineOwner};
    pub use super::registry::StateRegistry;
}
pub(crate) use owner::{
    mark_element_children_changed, mark_element_dirty, mark_element_needs_composite,
    mark_element_needs_layout, mark_element_needs_paint, mark_element_needs_self_paint,
    add_preference_reader, clear_global_dirty, has_preference_readers, mark_presentations_changed,
    remove_preference_reader, take_layout_requests,
};
pub(crate) use parts::*;
pub use rendering::RenderingPipeline;
pub(crate) use tree_metadata::{FocusMarks, InputObservers};
