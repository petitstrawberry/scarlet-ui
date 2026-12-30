//! What a window means, for screen readers and other assistive technology.
//!
//! The pipeline describes its mounted elements as an [`AccessibilityTree`] on
//! demand. Built-in controls describe themselves, custom ones implement
//! [`crate::ElementRenderObject::accessibility`], and applications refine the
//! result with the `accessibility_*` view modifiers. Nothing is collected
//! until a platform backend asks for it.

mod properties;
mod tree;

pub(crate) use properties::{DescribeItem, IsSelected, ListItems};
pub(crate) use tree::{Collected, Collector};

pub use properties::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityActions, AccessibilityInfo,
    AccessibilityLive, AccessibilityPart, AccessibilityProperties, AccessibilityRange,
    AccessibilityRole, AccessibilityScroll, AccessibilityText,
};
pub use tree::{AccessibilityId, AccessibilityNode, AccessibilityTree};

#[cfg(test)]
mod tests;
