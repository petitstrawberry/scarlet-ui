//! Views module - Built-in View implementations
//!
//! This module provides common View implementations like Window, Text, Button, etc.

mod adaptive;
mod any_view;
pub(crate) mod badge;
mod button;
mod button_style;
mod canvas;
pub mod containers;
mod content_shell;
#[cfg(test)]
mod control_tests;
pub(crate) mod controls;
mod divider;
pub(crate) mod drag_drop;
mod drawing;
mod editing;
mod either;
mod geometry_reader;
mod grid;
mod header;
mod icon;
mod image;
mod keyed;
mod lazy_vstack;
mod list;
mod list_end;
#[cfg(test)]
mod list_host;
mod markdown;
pub mod menu;
pub(crate) mod modal;
pub mod modifiers;
pub(crate) mod motion;
pub mod navigation;
mod number_field;
mod optional;
pub(crate) mod preference;
mod press;
mod progress;
pub(crate) mod reaction;
#[cfg(test)]
pub(crate) mod rebuilt;
mod rectangle;
mod refresh;
mod reorder;
mod rich_text;
mod scroll;
mod search_field;
pub(crate) mod section_headers;
mod select;
mod selection;
mod selection_keys;
mod selection_mark;
mod several;
mod slider;
mod spacer;
mod split;
pub(crate) mod style;
pub(crate) mod surface;
mod swipe;
mod tab;
mod tab_pane;
mod table;
mod text;
pub(crate) mod text_field;
mod text_fit;
mod text_grid;
pub(crate) mod text_grid_boxdraw;
mod text_places;
mod text_selection;
pub mod text_view;
mod toast;
mod toggle;
mod toggle_style;
mod tree;
mod window;

pub use adaptive::{HorizontalSizeClass, VerticalSizeClass, WindowSizeClass};
pub use any_view::AnyView;
pub use badge::{Badge, BadgeView};
pub use button::{Button, ButtonCallback};
pub(crate) use button_style::provide as provide_button_style;
pub use button_style::{
    AutomaticButtonStyle, ButtonLabel, ButtonStyle, ButtonStyleConfig, StandardButton,
};
pub use canvas::{CanvasEventHandler, CanvasRenderCallback, CanvasView};
pub use content_shell::ContentShell;
pub use controls::{
    Calendar, CalendarFormat, Checkbox, ColorPicker, Date, DatePicker, DateTime, DateTimePicker,
    DisclosureGroup, DragMapping, EditPhase, Gauge, GaugeStyle, Picker, PickerStyle, RangeSlider,
    Spinner, StepValue, Stepper, Time, TimeFormat, TimePicker, ValueControl, ValueControlState,
    ValueKey,
};
pub use divider::{Divider, DividerOrientation};
pub use drag_drop::{DraggableView, DropDestinationView};
pub use drawing::Drawing;
pub(crate) use drawing::DrawingRenderObject;
pub use either::{Either, Either3, Either4, Either5, Either6};
pub use grid::GridView;
pub use header::HeaderBar;
pub use icon::IconView;
pub use image::{BitmapImage, Image, ImageError, ImageFit, ImagePhase, ImagePhases, ImageSource, VectorImageData, VectorTriangle};
pub use keyed::Keyed;
pub use lazy_vstack::LazyVStack;
pub use list::ListView;
pub use markdown::{Markdown, MarkdownView};
pub use menu::{Menu, MenuAction, MenuBar, MenuItem, MenuItemContent};
pub use modal::{Alert, AlertButton, HelpView, PresentationView};
pub use navigation::{
    NavigationHeader, NavigationLink, NavigationPresentation, NavigationSidebarStyle,
    NavigationView,
};
pub use number_field::NumberField;
pub use preference::{Anchor, AnchorPreference, Preference, PreferenceKey, PreferenceReader};
pub use progress::ProgressView;
pub use rectangle::Rectangle;
pub use refresh::Refreshable;
pub(crate) use rich_text::{LinkRenderObject, RichTextRenderObject};
pub use rich_text::{RichText, TextAlignment, TextSpan};
pub use scroll::{ScrollAxis, ScrollView, ScrollWheelDirection, ScrollbarVisibility};
pub use search_field::SearchField;
pub use select::{Select, SelectChangeCallback, SelectStyle};
pub(crate) use selection_mark::{ItemRenderObject, MarkRenderObject};
pub use selection_mark::{SelectionItem, SelectionMark};
pub use slider::Slider;
pub use spacer::Spacer;
pub use split::{SplitAxis, SplitAxisPolicy, SplitView};
pub use surface::{ChromeStyle, ElevationRole, GlassMaterial, Surface, SurfaceRole, SurfaceStyle};
pub use swipe::{SwipeAction, SwipeActions, SwipeActionsView};
pub use tab::{TabBarPlacement, TabBarPosition, TabItem, TabStyle, TabView};
pub use tab_pane::TabPane;
pub use table::{Table, TableColumn, TableSort};
pub use text::{Text, TextStyle, TextTone};
pub use text_field::TextField;
pub use text_fit::Truncation;
pub use text_grid::{TextGrid, TextGridBuffer, TextGridCell, TextGridCursor, text_grid_cell_width};
pub(crate) use text_selection::SelectableText;
pub use text_selection::TextSelectionEnabled;
pub use text_view::{
    EditDelta, TabMode, TextDiagnosticSpan, TextDocument, TextInlayHint, TextPosition,
    TextSelection, TextStyleSpan, TextView, TextViewHit, TextViewRenderObject, TextViewScroll,
    WrapMode,
};
pub use toast::{Toast, ToastTone};
pub use toggle::Toggle;
pub(crate) use toggle_style::provide as provide_toggle_style;
pub use toggle_style::{AutomaticToggleStyle, StandardToggle, ToggleStyle, ToggleStyleConfig};
pub use tree::TreeView;
pub(crate) use window::WindowBackdrop;
pub use window::window_type;
pub use window::{Window, WindowContentLayout, WindowInfo, WindowShadow};

// Re-export modifiers for convenience
pub use modifiers::{AlignmentFrame, AspectRatio, Background, Border, ContentMode, ContextMenu, Focusable, Frame, OnGeometryChange, OnKey, Padding, RepaintBoundary, SafeArea, SetSize};

// Re-export containers for convenience
pub use containers::{FlowStack, HStack, Layout, LayoutChild, LayoutChildren, LayoutValueKey, LayoutView, VStack, ZStack};
pub use geometry_reader::GeometryReader;

/// What the views here are in the tree, for `backend::objects`.
pub(crate) mod objects {
    pub use super::button::{ButtonRenderObject};
    pub use super::canvas::{CanvasRenderObject};
    pub use super::divider::{DividerRenderObject};
    pub use super::header::{HeaderBarRenderObject};
    pub use super::image::{ImageRenderObject};
    pub use super::progress::{ProgressViewRenderObject};
    pub use super::rectangle::{RectangleRenderObject};
    pub use super::scroll::{ScrollViewRenderObject};
    pub use super::select::{SelectRenderObject};
    pub use super::slider::{SliderRenderObject};
    pub use super::spacer::{SpacerRenderObject};
    pub use super::split::{SplitViewRenderObject};
    pub use super::tab::{TabViewRenderObject};
    pub use super::text::{TextRenderObject};
    pub use super::text_field::{TextFieldRenderObject};
    pub use super::text_grid::{TextGridRenderObject};
    pub use super::toggle::{ToggleRenderObject};
    pub use super::window::{WindowRenderElement, WindowRenderObject};
    pub use super::modifiers::objects::*;
    pub use super::menu::objects::*;
    pub use super::navigation::objects::*;
    pub use super::containers::objects::*;
}
pub(crate) use objects::*;

/// Whether this takes the input for a button or a toggle with a style.
pub(crate) fn is_styled_control(object: &dyn core::any::Any) -> bool {
    object.is::<controls::host::HostRenderObject<button_style::ButtonBehaviour>>()
        || object.is::<controls::host::HostRenderObject<toggle_style::ToggleBehaviour>>()
}
