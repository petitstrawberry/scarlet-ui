//! View Modifiers - SwiftUI-style view modifiers
//!
//! This module provides view modifiers that wrap and transform child views.

mod accessibility;
mod alignment;
mod animation_scope;
mod aspect_ratio;
mod background;
mod border;
mod chain;
mod clip;
mod events;
mod focused;
mod frame;
mod geometry;
mod gesture;
mod keyboard_shortcut;
mod layout_value;
mod lifecycle;
mod observers;
mod padding;
mod presentation;
mod repaint_boundary;
mod safe_area;
mod size;
mod transition;

pub(crate) use accessibility::{AccessibilityAttributes, AccessibilityRenderObject};
pub use accessibility::{AccessibilityChildren, AccessibilityView};
pub use alignment::AlignmentFrame;
pub use animation_scope::AnimationScope;
pub use aspect_ratio::{AspectRatio, ContentMode};
pub use background::Background;
pub use border::Border;
pub(crate) use chain::ChainRenderObject;
#[doc(hidden)]
pub use chain::{LayoutModifier, LayoutStep};
pub use clip::{Clip, ClipShape};
pub use events::{Focusable, OnClick, OnEvent, OnExit, OnHover, OnKey, OnMouseButton, OnMouseDelta, OnMouseMove};
pub use focused::Focused;
pub(crate) use focused::{FocusMark, FocusedRenderObject};
pub use frame::Frame;
pub use geometry::OnGeometryChange;
pub use gesture::GestureView;
pub use keyboard_shortcut::KeyboardShortcut;
pub(crate) use keyboard_shortcut::for_each_shortcut;
pub use layout_value::LayoutValue;
pub(crate) use layout_value::LayoutValueRenderObject;
pub(crate) use lifecycle::{Observer, Observes};
pub use lifecycle::{OnAppear, OnChangeOf, OnDisappear};
pub use observers::{OnModifiersChanged, OnPointerHover};
pub use padding::Padding;
pub use presentation::{OffsetView, Opacity, TransformView};
pub use repaint_boundary::RepaintBoundary;
pub use safe_area::SafeArea;
pub use size::SetSize;
pub use transition::TransitionView;

mod context_menu;
pub use context_menu::ContextMenu;
pub(crate) use context_menu::ContextMenuRenderObject;

/// What the views here are in the tree, for `backend::objects`.
pub(crate) mod objects {
    pub use super::alignment::{AlignmentRenderObject};
    pub use super::aspect_ratio::{AspectRatioRenderObject};
    pub use super::background::{BackgroundRenderObject};
    pub use super::border::{BorderRenderObject};
    pub use super::clip::{ClipRenderObject, ClipShapeRenderObject};
    pub use super::events::{FocusableRenderObject, OnClickRenderObject, OnEventRenderObject, OnExitRenderObject, OnHoverRenderObject, OnKeyRenderObject, OnMouseButtonRenderObject, OnMouseDeltaRenderObject, OnMouseMoveRenderObject};
    pub use super::frame::{FrameRenderObject};
    pub use super::geometry::{OnGeometryChangeRenderObject};
    pub use super::padding::{PaddingRenderObject};
    pub use super::presentation::{OffsetRenderObject, OpacityRenderObject, TransformRenderObject};
    pub use super::repaint_boundary::{RepaintBoundaryRenderObject};
    pub use super::safe_area::{SafeAreaRenderObject};
    pub use super::size::{SizeRenderObject};
    pub use super::transition::{TransitionRenderObject};
}
pub(crate) use objects::*;
