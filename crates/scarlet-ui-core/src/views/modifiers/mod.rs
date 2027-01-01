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
pub use alignment::{AlignmentFrame, AlignmentRenderObject};
pub use animation_scope::AnimationScope;
pub use aspect_ratio::{AspectRatio, AspectRatioRenderObject, ContentMode};
pub use background::{Background, BackgroundRenderObject};
pub use border::{Border, BorderRenderObject};
pub(crate) use chain::ChainRenderObject;
#[doc(hidden)]
pub use chain::{LayoutModifier, LayoutStep};
pub use clip::{Clip, ClipRenderObject, ClipShape, ClipShapeRenderObject};
pub use events::{
    Focusable, FocusableRenderObject, OnClick, OnClickRenderObject, OnEvent, OnEventRenderObject,
    OnExit, OnExitRenderObject, OnHover, OnHoverRenderObject, OnKey, OnKeyRenderObject,
    OnMouseButton, OnMouseButtonRenderObject, OnMouseDelta, OnMouseDeltaRenderObject, OnMouseMove,
    OnMouseMoveRenderObject,
};
pub use focused::Focused;
pub(crate) use focused::{FocusMark, FocusedRenderObject};
pub use frame::{Frame, FrameRenderObject};
pub use geometry::{OnGeometryChange, OnGeometryChangeRenderObject};
pub use gesture::GestureView;
pub use keyboard_shortcut::KeyboardShortcut;
pub(crate) use keyboard_shortcut::for_each_shortcut;
pub use layout_value::LayoutValue;
pub(crate) use layout_value::LayoutValueRenderObject;
pub(crate) use lifecycle::{Observer, Observes};
pub use lifecycle::{OnAppear, OnChangeOf, OnDisappear};
pub use observers::{OnModifiersChanged, OnPointerHover};
pub use padding::{Padding, PaddingRenderObject};
pub use presentation::{
    OffsetRenderObject, OffsetView, Opacity, OpacityRenderObject, TransformRenderObject,
    TransformView,
};
pub use repaint_boundary::{RepaintBoundary, RepaintBoundaryRenderObject};
pub use safe_area::{SafeArea, SafeAreaRenderObject};
pub use size::{SetSize, SizeRenderObject};
pub use transition::{TransitionRenderObject, TransitionView};

mod context_menu;
pub use context_menu::ContextMenu;
pub(crate) use context_menu::ContextMenuRenderObject;
