//! NavigationView - Adaptive navigation with dynamic content switching
//!
//! This module provides a SwiftUI-style NavigationView component that provides
//! sidebar or bottom-bar navigation with dynamic content switching based on
//! user selection.

mod header;
mod link;
mod render;
mod tuple;
mod view;
mod view_impl;

pub use header::NavigationHeader;
pub use link::NavigationLink;

pub(crate) use render::{Holder, NavigationSidebarRenderObject};
pub use view::{NavigationPresentation, NavigationSidebarStyle, NavigationView};

/// What the views here are in the tree, for `backend::objects`.
pub(crate) mod objects {
    pub use super::render::{NavigationViewRenderObject};
}
