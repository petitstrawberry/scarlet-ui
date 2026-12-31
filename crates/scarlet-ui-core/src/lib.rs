//! ScarletUI core implementation.
//!
//! This crate contains the platform-independent UI implementation used by the
//! `scarlet-ui` facade crate. It provides:
//!
//! - **Declarative Views**: Describe your UI with composable Views
//! - **State Management**: Reactive `State<T>` with automatic updates
//! - **Element System**: Efficient runtime representation with reconciliation
//! - **Layout Engine**: Constraint-based layout system
//! - **Event Handling**: Pointer and keyboard event routing
//! - **Scene Runtime**: Declare top-level windows through `Application::scenes()`
//! - **Platform Abstraction**: Backend traits implemented by platform crates
//!
//! Normal applications should depend on `scarlet-ui`, not this crate directly.
//! The facade re-exports the app-facing API and provides `ApplicationRunExt`.
//!
//! # Backend Integration
//!
//! ```no_run
//! # use scarlet_ui_core::{Application, ApplicationRunner, View};
//! # use scarlet_ui_core::platform::PlatformBackend;
//! # fn run_with_backend<A: Application + View>(
//! #     my_backend: Box<dyn PlatformBackend>, app: &mut A,
//! # ) -> scarlet_ui_core::Result<()> {
//! ApplicationRunner::new(my_backend).run(app)
//! # }
//! ```
//!
//! # Platform Features
//!
//! Platform implementations live in separate crates and implement the platform
//! traits exposed by this core crate.

extern crate alloc;

// Import procedural macros crate (derives work automatically)
extern crate scarlet_ui_macros;

pub mod accessibility;
mod activity;
mod after_update;
pub mod animation;
pub mod application;
pub mod backend;
pub mod buffer;
pub mod clipboard;
mod clock;
pub mod color;
pub mod command;
pub mod compositor;
pub mod debug;
pub mod drawing;
pub mod element;
pub mod environment;
pub mod error;
pub mod event;
pub mod file_dialog;
pub mod file_drop;
pub mod geometry;
pub mod glass;
pub mod graphics;
pub use glass::{
    GlassLens, GlassQuality, glass_lens, glass_quality, set_glass_lens, set_glass_quality,
};
pub mod icon;
mod id;
pub mod input_environment;
pub mod macros;
pub mod menu_model;
pub mod notification;
mod os;
pub mod pipeline;
pub mod platform;
#[cfg(feature = "preview")]
pub mod preview;
pub mod render;
pub mod renderer;
pub mod scene;
mod schedule;
mod shape;
pub mod state;
pub mod system_preferences;
#[cfg(test)]
pub(crate) mod testing;
pub mod view;
pub mod views;
pub mod window_chrome;

#[doc(hidden)]
pub mod __private {
    pub use crate::id::IdAllocator;
    pub use alloc::boxed::Box;
    pub use alloc::vec::Vec;
    #[cfg(feature = "preview")]
    pub use inventory;
}

macro_rules! logln {
    ($($arg:tt)*) => {
        std::println!($($arg)*)
    };
}

pub(crate) use logln;

// Re-exports for convenience
pub use accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityActions, AccessibilityInfo,
    AccessibilityLive, AccessibilityPart, AccessibilityProperties, AccessibilityRole,
    AccessibilityTree,
};
pub use activity::wake_application;
pub use animation::{
    Animatable, AnimatedValue, Animation, Edge, Transaction, Transition, with_animation,
    with_transaction, without_animation,
};
pub use application::{Application, ApplicationRunner, ApplicationWaker};
pub use buffer::Buffer;
pub use color::system::{
    BlueColors, GrayColors, GreenColors, OrangeColors, PinkColors, PurpleColors, RedColors,
    YellowColors,
};
pub use color::{
    AdaptiveColor, Color, ColorPalette, ColorScheme, SemanticColor, SystemColor, SystemColors,
};
pub use command::{dismiss_window, open_new_window, open_url, open_window, request_attention};
pub use compositor::Compositor;
pub use element::{
    ComponentElement, DirtyFlags, Element, ElementId, ElementRenderObject, ElementTree,
    LayoutConstraints, RenderElement,
};
pub use environment::{EnvironmentKey, EnvironmentView, IsEnabled};
pub use error::{Error, RenderFailure, RenderFailureKind, Result};
pub use event::{
    DragEvent, DragGesture, GesturePhase, HoverPhase, LongPressEvent, LongPressGesture,
    PointerHover, PointerKind, TapEvent, TouchDragAxis,
};
pub use event::{
    Event, EventDispatcher, FocusEvent, GamepadButton, GamepadEvent, InputEvent, KeyCode, KeyEvent,
    LifecycleEvent, MouseButton, MouseEvent, ScrollSource, Shortcut, WheelPhase,
};
pub use file_drop::{DroppedFile, DroppedFiles, FileReadError};
pub use geometry::{
    Affine, Alignment, EdgeInsets, GeometryProxy, Offset, Point, Rect, SafeAreaEdges, Size,
};
pub use graphics::{
    Canvas, FontStack, FontVariant, FontWeight, GlyphRasterKey, RasterizedGlyph,
    add_default_font_fallback, clear_default_font_fallbacks, default_font_stack,
    measure_text_sized, measure_text_sized_with_font_stack, rasterize_text,
    rasterize_text_with_font_stack, set_default_font, set_default_font_stack,
    set_default_font_variant,
};
pub use icon::{
    ALL_ICONS, Icon, IconFill, IconMaskKey, IconSize, IconStyle, IconWeight, RasterizedIcon,
    rasterize_icon,
};
pub use input_environment::{
    InputEnvironment, InteractionMode, WindowingMode, current_input_environment,
};
pub use menu_model::{MenuBarModel, MenuEntry, MenuItemModel};
pub use notification::{Notification, NotificationError, NotificationHandle, NotificationResult};
pub use pipeline::{
    DirtyPhase, MountContext, PipelineId, PipelineOwner, RenderingPipeline, StateRegistry,
};
pub use platform::{
    PlatformBackend, PlatformWindow, PlatformWindowDefaults, WindowCreateRequest, WindowDecoration,
    WindowFrame, WindowPlacement, WindowTitleBar,
};
pub use render::{RenderNode, RenderTree};
pub use renderer::{
    BackendFrame, CompositorBackendKind, CpuPaintBackend, PaintBackend, PresentedFrame,
    RendererBackendKind,
};
pub use scene::{Scene, SceneBuilder, SceneWindowKey, WindowContext, WindowGroup, WindowId};
pub use schedule::{TimerHandle, after, every, run_on_ui_thread};
pub use shape::{Capsule, Circle, RoundedRectangle, Shape};
pub use state::{
    Binding, FocusState, InvalidationKind, Listenable, State, StateId, SubscriptionId,
    generate_state_id,
};
pub use system_preferences::{ReduceMotion, SystemPreferences, update_system_preferences};
pub use view::{View, ViewExt, ViewKey};
pub use views::AnyView;
pub use views::Refreshable;
pub use views::modifiers::{
    AccessibilityChildren, AccessibilityView, AlignmentFrame, AnimationScope, AspectRatio,
    Background, Border, Clip, ContentMode, Focusable, Focused, Frame, OffsetView, OnKey,
    OnMouseButton, OnMouseDelta, Opacity, Padding, SafeArea, SetSize, TransformView,
    TransitionView,
};
pub use views::{
    Alert, AlertButton, Badge, BadgeView, BitmapImage, CanvasView, ContentShell, Divider,
    DividerOrientation, Drawing, GridView, HeaderBar, HorizontalSizeClass, IconView, Image,
    ImageFit, ImageSource, ListView, ProgressView, ScrollAxis, ScrollView, ScrollWheelDirection,
    ScrollbarVisibility, Select, SelectStyle, Slider, TabBarPlacement, TabBarPosition, TabItem,
    TabPane, TabStyle, TabView, Table, TableColumn, TableSort, Toast, ToastTone, Toggle, TreeView,
    VectorImageData, VectorTriangle, VerticalSizeClass, WindowSizeClass,
};
pub use views::{Anchor, PreferenceKey};
pub use views::{
    AutomaticButtonStyle, AutomaticToggleStyle, ButtonLabel, ButtonStyle, ButtonStyleConfig,
    StandardButton, StandardToggle, ToggleStyle, ToggleStyleConfig,
};
pub use views::{
    Button, ChromeStyle, ElevationRole, FlowStack, GeometryReader, GlassMaterial, HStack,
    LazyVStack, Rectangle, Spacer, SplitAxis, SplitAxisPolicy, SplitView, Surface, SurfaceRole,
    SurfaceStyle, Text, TextField, TextStyle, TextTone, VStack, Window, WindowContentLayout,
    WindowShadow, ZStack,
};
pub use views::{
    Calendar, CalendarFormat, Checkbox, ColorPicker, Date, DatePicker, DateTime, DateTimePicker,
    DisclosureGroup, Gauge, GaugeStyle, NumberField, Picker, PickerStyle, RangeSlider, SearchField,
    Spinner, StepValue, Stepper, Time, TimeFormat, TimePicker,
};
pub use views::{DragMapping, EditPhase, ValueControl, ValueControlState, ValueKey};
pub use views::{DraggableView, DropDestinationView};
pub use views::{
    EditDelta, TabMode, TextDiagnosticSpan, TextDocument, TextInlayHint, TextPosition,
    TextSelection, TextStyleSpan, TextView, TextViewHit, TextViewRenderObject, TextViewScroll,
    WrapMode,
};
pub use views::{
    HelpView, NavigationHeader, NavigationLink, NavigationPresentation, NavigationSidebarStyle,
    NavigationView, PresentationView,
};
pub use views::{ImageError, ImagePhase, ImagePhases};
pub use views::{Layout, LayoutChild, LayoutChildren, LayoutValueKey};
pub use views::{Markdown, MarkdownView, RichText, TextAlignment, TextSelectionEnabled, TextSpan};
pub use views::{SwipeAction, SwipeActions, SwipeActionsView};
pub use views::{TextGrid, TextGridBuffer, TextGridCell, TextGridCursor, text_grid_cell_width};

pub use scarlet_ui_macros::preview;

// Macros are exported at root via #[macro_export]
// Users can use them directly: vstack! {}, hstack! {}, scenes! {}, etc.

/// Prelude module for convenient imports
pub mod prelude {
    pub use crate::accessibility::{AccessibilityLive, AccessibilityRole};
    pub use crate::animation::{
        Animatable, AnimatedValue, Animation, Edge, Transaction, Transition, with_animation,
        with_transaction, without_animation,
    };
    pub use crate::application::{Application, ApplicationRunner};
    pub use crate::color::{
        AdaptiveColor, Color, ColorPalette, ColorScheme, SemanticColor, SystemColor,
    };
    pub use crate::command::{
        dismiss_window, open_new_window, open_url, open_window, request_attention,
    };
    pub use crate::element::{
        DirtyFlags, Element, ElementId, ElementRenderObject, LayoutConstraints,
    };
    pub use crate::environment::{EnvironmentKey, IsEnabled};
    pub use crate::error::{Error, Result};
    pub use crate::event::{
        DragEvent, DragGesture, GesturePhase, HoverPhase, KeyCode, KeyModifiers, LongPressEvent,
        LongPressGesture, PointerHover, PointerKind, TapEvent, TouchDragAxis,
    };
    pub use crate::event::{
        Event, FocusEvent, GamepadButton, GamepadEvent, KeyEvent, LifecycleEvent, MouseButton,
        MouseEvent, ScrollSource, Shortcut, WheelPhase,
    };
    pub use crate::file_drop::{DroppedFile, DroppedFiles, FileReadError};
    pub use crate::geometry::*;
    pub use crate::glass::{
        GlassLens, GlassQuality, glass_lens, glass_quality, set_glass_lens, set_glass_quality,
    };
    pub use crate::graphics::{
        FontStack, FontVariant, FontWeight, GlyphRasterKey, RasterizedGlyph,
        add_default_font_fallback, clear_default_font_fallbacks, default_font_stack,
        measure_text_sized_with_font_stack, rasterize_text, rasterize_text_with_font_stack,
        set_default_font_stack, set_default_font_variant,
    };
    pub use crate::icon::{Icon, IconFill, IconSize, IconStyle, IconWeight};
    pub use crate::input_environment::{
        InputEnvironment, InteractionMode, WindowingMode, current_input_environment,
    };
    pub use crate::menu_model::{MenuBarModel, MenuEntry, MenuItemModel};
    pub use crate::notification::{Notification, NotificationError};
    pub use crate::platform::{
        PlatformWindowDefaults, WindowDecoration, WindowFrame, WindowTitleBar,
    };
    pub use crate::renderer::{CompositorBackendKind, PaintContext, RendererBackendKind};
    pub use crate::scene::{
        Scene, SceneBuilder, SceneWindowKey, WindowContext, WindowGroup, WindowId,
    };
    pub use crate::schedule::{TimerHandle, after, every, run_on_ui_thread};
    pub use crate::shape::{Capsule, Circle, RoundedRectangle, Shape};
    pub use crate::state::{
        Binding, FocusState, InvalidationKind, Listenable, State, StateId, SubscriptionId,
    };
    pub use crate::system_preferences::{ReduceMotion, SystemPreferences};
    pub use crate::view::{View, ViewExt, ViewKey};
    pub use crate::views::AnyView;
    pub use crate::views::modifiers::AccessibilityChildren;
    pub use crate::views::modifiers::SafeArea;
    pub use crate::views::modifiers::{
        Background, Border, Clip, ContentMode, Focusable, Frame, OnKey, OnMouseButton,
        OnMouseDelta, OnMouseMove, Padding,
    };
    pub use crate::views::{
        Alert, AlertButton, ImagePhase, Markdown, MarkdownView, RichText, TextAlignment, TextSpan,
        Toast, ToastTone,
    };
    pub use crate::views::{Anchor, PreferenceKey};
    pub use crate::views::{
        AutomaticButtonStyle, AutomaticToggleStyle, ButtonStyle, ButtonStyleConfig, ToggleStyle,
        ToggleStyleConfig,
    };
    pub use crate::views::{
        Badge, BitmapImage, CanvasView, ContentShell, Divider, DividerOrientation, Drawing,
        GridView, HeaderBar, HorizontalSizeClass, IconView, Image, ImageFit, ImageSource, ListView,
        ProgressView, ScrollAxis, ScrollView, ScrollWheelDirection, ScrollbarVisibility, Select,
        SelectStyle, Slider, TabBarPlacement, TabBarPosition, TabItem, TabPane, TabStyle, TabView,
        Table, TableColumn, TableSort, Toggle, TreeView, VectorImageData, VectorTriangle,
        VerticalSizeClass, WindowSizeClass,
    };
    pub use crate::views::{
        Button, ChromeStyle, Either, Either3, Either4, Either5, Either6, ElevationRole, FlowStack,
        GeometryReader, GlassMaterial, HStack, LazyVStack, NavigationHeader,
        NavigationPresentation, NavigationSidebarStyle, Rectangle, Spacer, SplitAxis,
        SplitAxisPolicy, SplitView, Surface, SurfaceRole, SurfaceStyle, Text, TextField, TextStyle,
        TextTone, VStack, Window, WindowContentLayout, WindowShadow, ZStack,
    };
    pub use crate::views::{
        Calendar, CalendarFormat, Checkbox, ColorPicker, Date, DatePicker, DateTime,
        DateTimePicker, DisclosureGroup, Gauge, GaugeStyle, NumberField, Picker, PickerStyle,
        RangeSlider, SearchField, Spinner, Stepper, Time, TimeFormat, TimePicker,
    };
    pub use crate::views::{DragMapping, EditPhase, ValueControl, ValueControlState, ValueKey};
    pub use crate::views::{
        EditDelta, TabMode, TextDiagnosticSpan, TextDocument, TextInlayHint, TextPosition,
        TextSelection, TextStyleSpan, TextView, TextViewHit, TextViewRenderObject, TextViewScroll,
        WrapMode,
    };
    pub use crate::views::{Layout, LayoutChild, LayoutChildren, LayoutValueKey};
    pub use crate::views::{Menu, MenuAction, MenuBar, MenuItem, MenuItemContent};
    pub use crate::views::{SwipeAction, SwipeActions};
    pub use crate::views::{
        TextGrid, TextGridBuffer, TextGridCell, TextGridCursor, text_grid_cell_width,
    };

    // Note: The View derive macro must be imported from scarlet_ui_macros:
    // use scarlet_ui_macros::View;
    //
    // Declarative macros (vstack!, hstack!, zstack!, scenes!) can be imported as:
    // use scarlet_ui::{vstack, hstack, zstack, scenes};
}

/// The examples of this page are tested like those in the code.
#[cfg(doctest)]
#[doc = include_str!("../../../docs/CUSTOM_CONTROLS.md")]
struct CustomControls;

#[cfg(doctest)]
#[doc = include_str!("../../../docs/FOCUS.md")]
struct Focus;
