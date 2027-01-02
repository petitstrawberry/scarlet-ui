//! View trait - the core abstraction for ScarletUI
//!
//! Views are blueprints for UI elements. They implement the Factory Method pattern
//! where create_element() manufactures the corresponding Element.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

use crate::element::Element;

/// Stable identity attached to a View among its siblings.
///
/// Unkeyed children are reconciled by position. Keyed children can move among
/// siblings without losing their existing Element and RenderObject state.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ViewKey {
    /// Numeric identity, commonly used for model identifiers.
    Value(u64),
    /// Human-readable identity.
    Named(String),
}

impl From<u64> for ViewKey {
    fn from(value: u64) -> Self {
        Self::Value(value)
    }
}

impl From<u32> for ViewKey {
    fn from(value: u32) -> Self {
        Self::Value(value as u64)
    }
}

impl From<usize> for ViewKey {
    fn from(value: usize) -> Self {
        Self::Value(value as u64)
    }
}

impl From<String> for ViewKey {
    fn from(value: String) -> Self {
        Self::Named(value)
    }
}

impl From<&str> for ViewKey {
    fn from(value: &str) -> Self {
        Self::Named(String::from(value))
    }
}

/// Object-safe cloning support for type-erased Views.
pub trait ViewClone {
    /// Clone this View into a type-erased View value.
    fn clone_view(&self) -> Box<dyn View>;
}

/// Factory trait for creating UI elements
///
/// Views are immutable descriptions of UI that create Elements when mounted.
/// This follows the Factory Method pattern combined with the Component pattern.
pub trait View: Any + ViewClone {
    /// Create an Element from this View
    ///
    /// This is called when the View is first mounted into the element tree.
    fn create_element(&self) -> Box<dyn Element>;

    /// Get all Listenable dependencies (State references) from this View
    ///
    /// The framework uses this to track when the View needs to rebuild.
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        Vec::new()
    }

    /// Return this View's identity among siblings, when explicitly keyed.
    fn key(&self) -> Option<&ViewKey> {
        None
    }

    /// Whether this view describes the same as `previous` did, so that the
    /// element showing `previous` can be left as it is.
    ///
    /// The default says no, which is always right. A component that is described
    /// again more often than it changes, such as the row of a long list, can
    /// compare itself to save building and comparing its whole content:
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    /// use scarlet_ui_core::ComponentElement;
    /// use scarlet_ui_core::state::Listenable;
    ///
    /// #[derive(Clone, PartialEq)]
    /// struct Row {
    ///     name: String,
    ///     selected: State<bool>,
    /// }
    ///
    /// impl View for Row {
    ///     fn create_element(&self) -> Box<dyn Element> {
    ///         Box::new(ComponentElement::new_with_builder(self.clone(), |row| {
    ///             let mark = if row.selected.get() { "x" } else { " " };
    ///             Box::new(Text::new(format!("{mark} {}", row.name)))
    ///         }))
    ///     }
    ///
    ///     fn listenables(&self) -> Vec<&dyn Listenable> {
    ///         vec![&self.selected]
    ///     }
    ///
    ///     fn is_unchanged_from(&self, previous: &dyn View) -> bool {
    ///         previous.as_any().downcast_ref() == Some(self)
    ///     }
    ///
    ///     fn as_any(&self) -> &dyn std::any::Any {
    ///         self
    ///     }
    /// }
    /// ```
    ///
    /// Only do so if the content follows from the fields that are compared, the
    /// environment, and the states in [`listenables`](Self::listenables). Those
    /// states still update the component by themselves.
    ///
    /// Everything inside an [`environment`](ViewExt::environment) that is
    /// described again is described again too, whatever this says.
    fn is_unchanged_from(&self, _previous: &dyn View) -> bool {
        false
    }

    /// The [`listenables`](Self::listenables) that do not come from content
    /// inside this view, if it can tell them apart.
    #[doc(hidden)]
    fn own_listenables(&self) -> Option<Vec<&dyn crate::state::Listenable>> {
        None
    }

    /// This view as a modifier that only arranges its content.
    #[doc(hidden)]
    fn layout_modifier(&self) -> Option<&dyn crate::views::modifiers::LayoutModifier> {
        None
    }

    /// Whether this view consumes inherited safe-area reservations itself,
    /// such as a scroll view or a shell that owns its safe layout.
    #[doc(hidden)]
    fn content_consumes_safe_area(&self) -> bool {
        false
    }

    /// Get this View as Any for downcasting
    fn as_any(&self) -> &dyn Any;

    /// Get the TypeId of this View (for Reconciliation)
    ///
    /// This is used during reconciliation to check if two Views are of the same type.
    fn type_id(&self) -> core::any::TypeId {
        core::any::TypeId::of::<Self>()
    }

    /// Get the type name of this View (for debugging)
    fn type_name(&self) -> &str {
        core::any::type_name::<Self>()
    }
}

/// Blanket implementation for Clone + View types
impl<V: View + Clone + 'static> ViewClone for V {
    fn clone_view(&self) -> Box<dyn View> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn View> {
    fn clone(&self) -> Self {
        self.clone_view()
    }
}

/// ViewExt trait - SwiftUI-style view modifiers
///
/// This trait provides convenient methods for applying modifiers to views.
/// It's automatically implemented for all types that implement View.
///
/// # Example
///
/// ```no_run
/// use scarlet_ui_core::prelude::*;
///
/// let view = Text::new("Hello")
///     .padding(10.0)
///     .background(Color::BLUE)
///     .frame(200.0, 50.0);
/// ```
pub trait ViewExt: View {
    /// Animate supported descendant properties when `value` changes.
    /// Initial insertion is immediate. An unchanged value inherits the current
    /// transaction; `None` disables the inherited animation for a changed value.
    fn animation<K: Clone + PartialEq + 'static>(
        self,
        animation: impl Into<Option<crate::animation::Animation>>,
        value: K,
    ) -> crate::views::modifiers::AnimationScope<Self, K>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::AnimationScope::new(self, animation.into(), value)
    }

    /// Move content and its hit-testing coordinates without changing its layout footprint.
    fn offset(self, x: f32, y: f32) -> crate::views::modifiers::OffsetView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::OffsetView::new(self, x, y)
    }

    /// Multiply descendant drawing opacity, clamped to 0..=1.
    /// This modulates drawing primitives; it does not allocate an isolated
    /// offscreen group for overlapping translucent content.
    fn opacity(self, opacity: f32) -> crate::views::modifiers::Opacity<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::Opacity::new(self, opacity)
    }

    /// Resize content as drawn, around its center, without changing its layout
    /// footprint. Input follows the drawn content. Use
    /// [`anchor`](crate::views::modifiers::TransformView::anchor) on the result
    /// to keep another point in place.
    fn scale_effect(self, scale: f32) -> crate::views::modifiers::TransformView<Self>
    where
        Self: Sized + Clone,
    {
        self.scale_effect_xy(scale, scale)
    }

    /// [`scale_effect`](Self::scale_effect) with separate factors. A negative
    /// factor mirrors the content.
    fn scale_effect_xy(self, x: f32, y: f32) -> crate::views::modifiers::TransformView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::TransformView::new(self, x, y, 0.0)
    }

    /// Turn content clockwise by `degrees` around its center, without changing
    /// its layout footprint. Input follows the drawn content. Animation runs
    /// through the numeric range, so 360 is one full turn from 0. Use
    /// [`anchor`](crate::views::modifiers::TransformView::anchor) on the result
    /// to turn around another point.
    fn rotation_effect(self, degrees: f32) -> crate::views::modifiers::TransformView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::TransformView::new(self, 1.0, 1.0, degrees)
    }

    /// Animate this view's insertion into and removal from its parent.
    ///
    /// Runs when a [`VStack`](crate::VStack), [`HStack`](crate::HStack) or
    /// [`ZStack`](crate::ZStack) gains or loses the view, or when an `Option`,
    /// `Either` or component body switches to or from it, under an animation
    /// such as [`with_animation`](crate::with_animation). A removed view keeps
    /// painting until its exit ends but no longer takes layout space, input or
    /// focus. Apply this last, except for `.animation(...)` and `.key(...)`.
    fn transition(
        self,
        transition: crate::animation::Transition,
    ) -> crate::views::modifiers::TransitionView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::TransitionView::new(self, transition)
    }

    /// Have commands beside a row that appear when a finger or two on a trackpad
    /// push it aside. A right-click menu offers the same commands, and so does
    /// assistive technology.
    fn swipe_actions(
        self,
        actions: crate::views::SwipeActions,
    ) -> crate::views::SwipeActionsView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::SwipeActionsView::new(self, actions)
    }

    /// Attach a right-click menu, preserving the wrapped view's layout and focus.
    /// Commands use the same callbacks, enabled states and separators as [`crate::views::Menu`].
    fn context_menu(self, menu: crate::views::Menu) -> crate::views::modifiers::ContextMenu<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::modifiers::ContextMenu::new(self, menu)
    }

    /// Present `content` above the window while `shown` is true.
    ///
    /// The sheet is centered at its own size, at most that of the window, and
    /// takes all input until it is dismissed: by setting `shown` to false, with
    /// Escape, or with a click outside it. The surface adds no padding. This
    /// view keeps its layout and can be anywhere inside a [`Window`](crate::Window).
    ///
    /// ```no_run
    /// use scarlet_ui_core::prelude::*;
    ///
    /// # let editing = State::new(false);
    /// let open = editing.clone();
    /// let view = Button::new("Edit").on_click(move || open.set(true)).sheet(
    ///     editing,
    ///     || Text::new("Details").padding(24.0),
    /// );
    /// ```
    fn sheet<W: View + Clone>(
        self,
        shown: impl Into<crate::state::Binding<bool>>,
        content: impl Fn() -> W + 'static,
    ) -> crate::views::PresentationView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::PresentationView::sheet(self, shown.into().into_state(), false, content)
    }

    /// Present a sheet about `item` while there is one. Dismissing it sets the
    /// state to `None`. See [`Self::sheet`].
    fn sheet_item<T: Clone + 'static, W: View + Clone>(
        self,
        item: impl Into<crate::state::Binding<Option<T>>>,
        content: impl Fn(T) -> W + 'static,
    ) -> crate::views::PresentationView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::PresentationView::sheet_item(self, item.into().into_state(), content)
    }

    /// Present `content` next to this view while `shown` is true.
    ///
    /// The popover appears below the view, or where
    /// [`popover_edge`](crate::PresentationView::popover_edge) says, and stays
    /// inside the window. It takes input and is dismissed like a
    /// [`sheet`](Self::sheet), but the window behind it is not dimmed.
    ///
    /// ```no_run
    /// use scarlet_ui_core::prelude::*;
    ///
    /// # let shown = State::new(false);
    /// let open = shown.clone();
    /// let view = Button::new("Options").on_click(move || open.set(true)).popover(
    ///     shown,
    ///     || Text::new("Details").padding(12.0),
    /// );
    /// ```
    fn popover<W: View + Clone>(
        self,
        shown: impl Into<crate::state::Binding<bool>>,
        content: impl Fn() -> W + 'static,
    ) -> crate::views::PresentationView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::PresentationView::sheet(self, shown.into().into_state(), true, content)
    }

    /// Explain this view in a tooltip when the pointer rests on it, and as its
    /// hint to assistive technology. Where helped views nest, the innermost one
    /// answers. The tooltip goes away with the next key, click or scroll.
    ///
    /// ```no_run
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let view = Button::new("Sync").help("Fetch changes from the server");
    /// ```
    fn help(self, text: impl Into<String>) -> crate::views::HelpView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::HelpView::new(self, text.into())
    }

    /// Ask `alert` above the window while `shown` is true. Each of its buttons
    /// sets `shown` to false before running its action.
    ///
    /// ```no_run
    /// use scarlet_ui_core::prelude::*;
    ///
    /// # let asking = State::new(false);
    /// let ask = asking.clone();
    /// let view = Button::new("Delete").on_click(move || ask.set(true)).alert(
    ///     asking,
    ///     Alert::new("Delete this file?")
    ///         .message("This cannot be undone.")
    ///         .button(AlertButton::cancel("Cancel"))
    ///         .button(AlertButton::destructive("Delete", || {})),
    /// );
    /// ```
    fn alert(
        self,
        shown: impl Into<crate::state::Binding<bool>>,
        alert: crate::views::Alert,
    ) -> crate::views::PresentationView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::PresentationView::alert(self, shown.into().into_state(), alert)
    }

    /// Ask an alert about `item` while there is one. Its buttons set the state
    /// to `None`. See [`Self::alert`].
    fn alert_item<T: Clone + 'static>(
        self,
        item: impl Into<crate::state::Binding<Option<T>>>,
        alert: impl Fn(T) -> crate::views::Alert + 'static,
    ) -> crate::views::PresentationView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::PresentationView::alert_item(self, item.into().into_state(), alert)
    }

    /// Show the messages in `toasts` above the bottom of the window, whatever
    /// else is there. Each removes itself from the list when its time is over
    /// or it was closed. The pointer on a toast makes it wait.
    ///
    /// Attach this once, for example to the content of the window, and add to
    /// the list from anywhere:
    ///
    /// ```rust
    /// # use scarlet_ui_core::prelude::*;
    /// let toasts = State::new(Vec::new());
    /// let messages = toasts.clone();
    /// let view = Button::new("Save")
    ///     .on_click(move || messages.update(|list| list.push(Toast::success("Saved"))))
    ///     .toasts(toasts);
    /// ```
    fn toasts(
        self,
        toasts: impl Into<crate::state::Binding<alloc::vec::Vec<crate::views::Toast>>>,
    ) -> crate::views::PresentationView<Self>
    where
        Self: Sized + Clone,
    {
        crate::views::PresentationView::toasts(self, toasts.into().into_state())
    }

    /// Apply a shared appearance to rectangular bounds without adding padding.
    /// Set the returned surface's corner radius or clipping separately.
    fn surface_style(self, style: crate::views::SurfaceStyle) -> crate::views::Surface<Self>
    where
        Self: Sized,
    {
        crate::views::Surface::new(self, crate::views::SurfaceRole::Structural).surface_style(style)
    }

    /// Apply only a glass material. Does not add a cast shadow or round corners.
    fn glass(self, material: crate::views::GlassMaterial) -> crate::views::Surface<Self>
    where
        Self: Sized,
    {
        crate::views::Surface::new(self, crate::views::SurfaceRole::Structural).material(material)
    }

    /// Apply only a cast shadow around rectangular bounds, with no fill.
    /// Customize the returned surface's radius to match the content's shape.
    fn surface_shadow(self, elevation: crate::views::ElevationRole) -> crate::views::Surface<Self>
    where
        Self: Sized,
    {
        crate::views::Surface::new(self, crate::views::SurfaceRole::Structural)
            .fill(crate::color::Color::CLEAR)
            .elevation(elevation)
    }

    /// Observe a value derived from this view's laid-out geometry.
    ///
    /// `action` runs after the initial layout and whenever the projected value
    /// changes. Geometry is expressed in logical units. State changes made by
    /// the action are processed in a later update pass.
    fn on_geometry_change<T, P, A>(
        self,
        project: P,
        action: A,
    ) -> crate::views::modifiers::OnGeometryChange<Self, T, P, A>
    where
        Self: Sized + Clone,
        T: PartialEq + Clone + 'static,
        P: Fn(crate::geometry::GeometryProxy) -> T + Clone + 'static,
        A: Fn(T) + Clone + 'static,
    {
        crate::views::modifiers::OnGeometryChange::new(self, project, action)
    }

    /// Run `action` when this view has come into the window and has been laid
    /// out for the first time.
    ///
    /// It runs once each time the view is inserted, not each time it is
    /// described. A view in a lazy list appears when its row is made, which is
    /// a little before it can be seen. States that the action sets are shown in
    /// a later update if they change more than the drawing.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let loaded = State::new(false);
    /// let view = Text::new("Results").on_appear({
    ///     let loaded = loaded.clone();
    ///     move || loaded.set(true)
    /// });
    /// ```
    fn on_appear(self, action: impl Fn() + 'static) -> crate::views::modifiers::OnAppear<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnAppear::new(self, action)
    }

    /// Run `action` when this view has left the window, after its removal
    /// animation if there is one.
    ///
    /// A view that comes back while it is still being removed has neither left
    /// nor appeared again. Closing the window counts as leaving.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let playing = State::new(true);
    /// let player = Text::new("Player").on_disappear(move || playing.set(false));
    /// ```
    fn on_disappear(self, action: impl Fn() + 'static) -> crate::views::modifiers::OnDisappear<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnDisappear::new(self, action)
    }

    /// Run `action` with the old and the new value when `value` is not the one
    /// of the last description.
    ///
    /// It does not run for the first value; use [`on_appear`](Self::on_appear)
    /// as well for that. The value is compared when the view is described, so
    /// it has to come from a state that the surrounding view depends on. A
    /// number that is NaN differs from itself, and is reported each time.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let query = State::new(String::new());
    /// let field = TextField::new(query.clone())
    ///     .on_change_of(query.get(), |old, new| println!("{old} -> {new}"));
    /// ```
    fn on_change_of<T: PartialEq + Clone + 'static>(
        self,
        value: T,
        action: impl Fn(&T, &T) + 'static,
    ) -> crate::views::modifiers::OnChangeOf<Self, T>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnChangeOf::new(self, value, action)
    }

    /// Assign stable sibling identity to this view.
    ///
    /// Keys are only needed when children of the same parent can be inserted,
    /// removed, or reordered while their runtime state must follow the model.
    fn key<K>(self, key: K) -> crate::views::Keyed<Self>
    where
        Self: Sized + Clone,
        K: Into<ViewKey>,
    {
        crate::views::Keyed::new(self, key.into())
    }

    /// Add padding around this view
    ///
    /// # Arguments
    /// * `insets` - Uniform padding value for all edges
    fn padding(self, insets: f32) -> crate::views::Padding<Self>
    where
        Self: Sized,
    {
        crate::views::Padding::new(self, insets)
    }

    /// Add padding with custom insets
    ///
    /// # Arguments
    /// * `insets` - EdgeInsets specifying different padding for each edge
    fn padding_insets(self, insets: crate::geometry::EdgeInsets) -> crate::views::Padding<Self>
    where
        Self: Sized,
    {
        crate::views::Padding::with_insets(self, insets)
    }

    /// Apply unconsumed platform safe-area padding on selected edges.
    /// Descendants receive only reservations this modifier has not handled.
    fn safe_area_padding(
        self,
        edges: crate::geometry::SafeAreaEdges,
    ) -> crate::views::modifiers::SafeArea<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::SafeArea::new(self).edges(edges)
    }

    /// Add a background color behind this view
    ///
    /// # Arguments
    /// * `color` - The background color
    fn background(
        self,
        color: impl Into<crate::color::AdaptiveColor>,
    ) -> crate::views::Background<Self>
    where
        Self: Sized,
    {
        crate::views::Background::new(self, color)
    }

    /// Set a fixed frame size, centering content that is smaller than the frame
    ///
    /// # Arguments
    /// * `width` - The fixed width
    /// * `height` - The fixed height
    fn frame(self, width: f32, height: f32) -> crate::views::Frame<Self>
    where
        Self: Sized,
    {
        crate::views::Frame::new(self, width, height)
    }

    /// Set a fixed width, centering content that is narrower than the frame
    ///
    /// # Arguments
    /// * `width` - The fixed width
    fn frame_width(self, width: f32) -> crate::views::Frame<Self>
    where
        Self: Sized,
    {
        crate::views::Frame::width(self, width)
    }

    /// Set a fixed height, centering content that is shorter than the frame
    ///
    /// # Arguments
    /// * `height` - The fixed height
    fn frame_height(self, height: f32) -> crate::views::Frame<Self>
    where
        Self: Sized,
    {
        crate::views::Frame::height(self, height)
    }

    /// Give this view a ratio of width to height
    ///
    /// It gets the largest size of that ratio that fits in the offered space,
    /// or with [`ContentMode::Fill`] the smallest that covers it. In a space of
    /// other proportions that has to be taken whole, such as a `frame` with both
    /// sides, it is centered. If only one side of the space is limited, as in a
    /// `ScrollView`, the other follows from it.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// // 320 by 180.
    /// let screen = Rectangle::new()
    ///     .aspect_ratio(16.0 / 9.0, ContentMode::Fit)
    ///     .frame_width(320.0);
    /// // Covers 120 by 120, without what extends past it.
    /// let tile = Text::new("Tile")
    ///     .aspect_ratio(16.0 / 9.0, ContentMode::Fill)
    ///     .frame(120.0, 120.0)
    ///     .clip();
    /// // The proportions of the text, as large as the space allows.
    /// let own = Text::new("Text").aspect_ratio(None, ContentMode::Fit);
    /// ```
    ///
    /// # Arguments
    /// * `ratio` - Width divided by height, or `None` for the ratio of the size
    ///   that the view chooses by itself. Without a finite ratio above zero,
    ///   the view is laid out as without this modifier
    /// * `mode` - Whether to fit in the space or to cover it
    ///
    /// [`ContentMode::Fill`]: crate::views::ContentMode::Fill
    fn aspect_ratio(
        self,
        ratio: impl Into<Option<f32>>,
        mode: crate::views::ContentMode,
    ) -> crate::views::AspectRatio<Self>
    where
        Self: Sized,
    {
        crate::views::AspectRatio::new(self, ratio.into(), mode)
    }

    /// Give a value to the [`Layout`] that arranges this view.
    ///
    /// Modifiers around this one do not hide it; a stack does. The outermost
    /// value for a key counts.
    ///
    /// [`Layout`]: crate::views::Layout
    fn layout_value<K: crate::views::LayoutValueKey>(
        self,
        value: K::Value,
    ) -> crate::views::modifiers::LayoutValue<Self, K>
    where
        Self: Sized,
    {
        crate::views::modifiers::LayoutValue::new(self, value)
    }

    /// Give a value to the views around this one that read `K`. It takes the
    /// place of what views inside this one give.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// /// What the window is called while a page is shown.
    /// struct PageTitle;
    ///
    /// impl PreferenceKey for PageTitle {
    ///     type Value = String;
    ///
    ///     fn default_value() -> String {
    ///         String::from("Untitled")
    ///     }
    ///
    ///     fn reduce(title: &mut String, next: String) {
    ///         *title = next;
    ///     }
    /// }
    ///
    /// let title = State::new(String::new());
    /// let page = Text::new("Hello").preference::<PageTitle>(String::from("Letter"));
    /// let window = page.on_preference_change::<PageTitle>(move |new| {
    ///     title.set(new.clone());
    /// });
    /// ```
    fn preference<K: crate::views::PreferenceKey>(
        self,
        value: K::Value,
    ) -> crate::views::Preference<Self, K>
    where
        Self: Sized,
    {
        crate::views::Preference::new(self, value)
    }

    /// Tell the views around this one that read `K` where it is.
    ///
    /// `value` gets the rectangle in the coordinates of the view that reads, as
    /// it is drawn: scrolled, and within animations. For a turned view that is
    /// the rectangle around it. The value is added to what views inside this one
    /// give, and comes before it. See
    /// [`overlay_preference`](Self::overlay_preference) for an example.
    fn anchor_preference<K: crate::views::PreferenceKey>(
        self,
        anchor: crate::views::Anchor,
        value: impl Fn(crate::geometry::Rect) -> K::Value + 'static,
    ) -> crate::views::AnchorPreference<Self, K>
    where
        Self: Sized,
    {
        crate::views::AnchorPreference::new(self, anchor, value)
    }

    /// Make this view a choice of the closest
    /// [`selection_mark`](Self::selection_mark) around it for values of this
    /// type. Without one it is a plain view.
    ///
    /// The mark covers the bounds of this view, so give it some padding first. It
    /// takes the clicks: the view needs no action of its own, and must contain
    /// no control. With `disabled` on the item, or on what is around it, it cannot be
    /// chosen.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let choice = Text::new("Week").padding(8.0).selection_item(7);
    /// ```
    fn selection_item<T>(self, value: T) -> crate::views::SelectionItem<Self, T>
    where
        Self: Sized,
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        crate::views::SelectionItem::new(self, value)
    }

    /// Mark the chosen one of the [`selection_item`](Self::selection_item)s in
    /// this view with a background that glides to another one.
    ///
    /// A click or a tap on an item chooses it. The mark can also be picked up,
    /// moved over the items like a drop of glass, and let go on one. The arrow
    /// keys move it as well. The items can be in a row, in a column or in
    /// several rows, and can have different sizes.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// #[derive(Clone, Copy, PartialEq)]
    /// enum Page {
    ///     Inbox,
    ///     Sent,
    /// }
    ///
    /// let page = State::new(Page::Inbox);
    /// let row = |title, page| {
    ///     let title = Text::new(title).padding_insets(EdgeInsets::new(14.0, 9.0, 14.0, 9.0));
    ///     title.selection_item(page)
    /// };
    /// let bar = VStack::new((row("Inbox", Page::Inbox), row("Sent", Page::Sent)))
    ///     .spacing(4.0)
    ///     .selection_mark(page)
    ///     .accessibility_label("Pages");
    /// ```
    ///
    /// `selection` is a `State` or a [`Binding`](crate::state::Binding). It is
    /// written when the mark is let go. If no item has its value, there is no
    /// mark.
    ///
    /// The held mark is larger than its item and has a shadow. A clip around it
    /// has to leave 8 points for the mark, and 22 beside, 16 above and 28 below
    /// for all of its shadow.
    fn selection_mark<T>(
        self,
        selection: impl Into<crate::state::Binding<T>>,
    ) -> crate::views::SelectionMark<Self, T>
    where
        Self: Sized,
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        crate::views::SelectionMark::new(self, selection.into())
    }

    /// Show a view over this one that is made from what the views inside it
    /// give.
    ///
    /// It is offered the size of this view and starts at its top left. It does
    /// not change the size of this view, and takes input only where its own views
    /// do. The view follows in the same frame when what it is made from moves.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// /// Where the view that matters is.
    /// struct Spot;
    ///
    /// impl PreferenceKey for Spot {
    ///     type Value = Option<Rect>;
    ///
    ///     fn default_value() -> Option<Rect> {
    ///         None
    ///     }
    ///
    ///     fn reduce(spot: &mut Option<Rect>, next: Option<Rect>) {
    ///         *spot = next.or(*spot);
    ///     }
    /// }
    ///
    /// let form = VStack::new((
    ///     Text::new("Name"),
    ///     Text::new("Address").anchor_preference::<Spot>(Anchor::bounds(), Some),
    /// ))
    /// .overlay_preference::<Spot, _>(|spot, _| {
    ///     spot.map(|spot| {
    ///         Text::new("Missing").offset(spot.right() + 8.0, spot.top())
    ///     })
    /// });
    /// ```
    ///
    /// `content` runs again for another value, another size of this view, and
    /// whenever this view is described again. It does not run when a `State` that
    /// it reads changes.
    fn overlay_preference<K: crate::views::PreferenceKey, W: View>(
        self,
        content: impl Fn(&K::Value, crate::geometry::GeometryProxy) -> W + 'static,
    ) -> crate::views::PreferenceReader<Self>
    where
        Self: Sized,
    {
        crate::views::PreferenceReader::showing::<K, W>(self, content, false)
    }

    /// Like [`overlay_preference`](Self::overlay_preference), but below this
    /// view.
    fn background_preference<K: crate::views::PreferenceKey, W: View>(
        self,
        content: impl Fn(&K::Value, crate::geometry::GeometryProxy) -> W + 'static,
    ) -> crate::views::PreferenceReader<Self>
    where
        Self: Sized,
    {
        crate::views::PreferenceReader::showing::<K, W>(self, content, true)
    }

    /// Run `action` with what the views inside this one give, at first and
    /// whenever it is different.
    ///
    /// It runs after the layout, so a `State` that it sets is shown in the next
    /// frame. To draw something from the value, use
    /// [`overlay_preference`](Self::overlay_preference), which needs no `State`
    /// and is in time.
    fn on_preference_change<K: crate::views::PreferenceKey>(
        self,
        action: impl Fn(&K::Value) + 'static,
    ) -> crate::views::PreferenceReader<Self>
    where
        Self: Sized,
    {
        crate::views::PreferenceReader::telling::<K>(self, action)
    }

    /// Set size constraints for this view
    ///
    /// # Arguments
    /// * `min_width` - Minimum width constraint
    /// * `min_height` - Minimum height constraint
    /// * `max_width` - Maximum width constraint
    /// * `max_height` - Maximum height constraint
    fn size_constraints(
        self,
        min_width: f32,
        min_height: f32,
        max_width: f32,
        max_height: f32,
    ) -> crate::views::SetSize<Self>
    where
        Self: Sized,
    {
        crate::views::SetSize::new(self, min_width, min_height, max_width, max_height)
    }

    /// Align this view within its container
    ///
    /// # Arguments
    /// * `alignment` - The alignment to apply
    fn alignment(self, alignment: crate::geometry::Alignment) -> crate::views::AlignmentFrame<Self>
    where
        Self: Sized,
    {
        crate::views::AlignmentFrame::new(self, alignment)
    }

    /// Add a click handler to this view.
    ///
    /// Handles unconsumed primary mouse releases and touch taps in target or
    /// bubble phase. A wrapped `Button` without its own action lets these events
    /// bubble, including through layout modifiers such as `.frame(...)`.
    /// A Button action or an inner click handler takes precedence and stops
    /// propagation. This modifier does not synthesize keyboard activation;
    /// use `Button::on_click` for a focused Button's Enter/Space action.
    ///
    /// # Arguments
    /// * `callback` - Function to call when clicked
    fn on_click<F: Fn() + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnClick<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnClick::new(self, callback)
    }

    /// Add a hover enter handler to this view
    ///
    /// # Arguments
    /// * `callback` - Function to call when mouse enters
    fn on_hover<F: Fn() + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnHover<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnHover::new(self, callback)
    }

    /// Add a hover exit handler to this view
    ///
    /// # Arguments
    /// * `callback` - Function to call when mouse exits
    fn on_exit<F: Fn() + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnExit<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnExit::new(self, callback)
    }

    /// Observe pointer movement within this view without consuming the event.
    ///
    /// The callback gets the place in this view's own coordinates, in logical
    /// pixels from its top left corner. They have fractions wherever the
    /// platform knows more than whole pixels.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let place = State::new((0.0, 0.0));
    /// let moved = place.clone();
    /// let _canvas = Rectangle::new()
    ///     .frame(200.0, 100.0)
    ///     .on_mouse_move(move |x: f32, y: f32| moved.set((x, y)));
    /// ```
    fn on_mouse_move<F: Fn(f32, f32) + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnMouseMove<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnMouseMove::new(self, callback)
    }

    /// Follow the pointer over this view together with the modifier keys, also
    /// while it stands still.
    ///
    /// `action` gets [`HoverPhase::Active`] when the pointer comes in, when it
    /// moves, when a modifier key goes down or up, and when the view moves below
    /// it. It gets [`HoverPhase::Ended`] once when the pointer is not over the view
    /// any more: it has left the view or the window, the view is gone, or a sheet
    /// or a menu has covered it. Nothing is told twice.
    ///
    /// A line that shows where a click with Alt, or Option, would cut:
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// fn clip(cut: &State<Option<f32>>) -> impl View + Clone {
    ///     let (at, cut) = (cut.get(), cut.clone());
    ///     let line = at.map(|at| {
    ///         Rectangle::new()
    ///             .fill(SystemColor::Error)
    ///             .frame(1.0, 60.0)
    ///             .offset(at, 0.0)
    ///     });
    ///     ZStack::new((Rectangle::new().frame(300.0, 60.0), line))
    ///         .alignment(Alignment::TopLeading)
    ///         .on_pointer_hover(move |hover| {
    ///             cut.set(match hover {
    ///                 HoverPhase::Active(hover) if hover.modifiers.alt => Some(hover.position.x),
    ///                 _ => None,
    ///             });
    ///         })
    /// }
    /// ```
    ///
    /// - The position is in this view's own coordinates, in logical pixels with
    ///   fractions.
    /// - This only watches. It hears of the pointer whatever the views inside do
    ///   with an event, and takes none from them. The pointer is over the view if
    ///   it is over anything inside, or between the views inside.
    /// - A pressed button changes nothing: the hover goes to what is below the
    ///   pointer. While a [drag gesture](Self::on_drag_gesture) has the pointer,
    ///   the hover stays with the views where the drag began, as it does for
    ///   [`on_hover`](Self::on_hover). The position is then outside of the view if
    ///   the pointer is. While something is dragged and dropped, nothing is
    ///   hovered.
    /// - A finger does not hover.
    /// - A [`disabled`](Self::disabled) view is told as well, as with `on_hover`.
    /// - The keys are known while the window has the keyboard. When it loses that,
    ///   none is held.
    ///
    /// `action` runs after the event or the layout, so it can set states. It does
    /// not run when the window is closed.
    ///
    /// [`HoverPhase::Active`]: crate::event::HoverPhase::Active
    /// [`HoverPhase::Ended`]: crate::event::HoverPhase::Ended
    fn on_pointer_hover(
        self,
        action: impl Fn(crate::event::HoverPhase) + 'static,
    ) -> crate::views::modifiers::OnPointerHover<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnPointerHover::new(self, action)
    }

    /// Run `action` with the modifier keys that are held while the keyboard focus
    /// is on this view or inside it, whenever they change.
    ///
    /// When the focus comes in while a key is held, that is a change as well. When
    /// it leaves, or the window loses it, `action` gets the empty set. So a view
    /// never keeps showing a key that was released elsewhere.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let snaps = State::new(true);
    /// let focused = State::new(false);
    /// let editor = Text::new("Notes")
    ///     .focusable(focused)
    ///     .on_modifiers_changed(move |held| snaps.set(!held.shift));
    /// ```
    ///
    /// This only watches, so a text field inside still gets its keys, and a
    /// [`disabled`](Self::disabled) view is told as well. `action` runs after the
    /// event or the layout and can set states. For the keys at a place below the
    /// pointer, wherever the focus is, use
    /// [`on_pointer_hover`](Self::on_pointer_hover).
    fn on_modifiers_changed(
        self,
        action: impl Fn(crate::event::KeyModifiers) + 'static,
    ) -> crate::views::modifiers::OnModifiersChanged<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnModifiersChanged::new(self, action)
    }

    /// Observe relative pointer motion delivered while OS pointer lock is active.
    ///
    /// The most recently pressed view carrying this modifier becomes the
    /// relative-motion owner when the platform confirms pointer lock.
    ///
    /// # Arguments
    ///
    /// * `callback` - Function called with horizontal and vertical deltas, in
    ///   the units of the platform and with fractions
    ///
    /// # Returns
    ///
    /// A modifier that observes pointer-lock motion.
    fn on_mouse_delta<F: Fn(f32, f32) + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnMouseDelta<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnMouseDelta::new(self, callback)
    }

    /// Handle mouse button presses and releases within this view.
    ///
    /// # Arguments
    ///
    /// * `callback` - Function called with the button and `true` for press;
    ///   return `true` to consume the event
    ///
    /// # Returns
    ///
    /// A modifier that handles button presses and releases.
    fn on_mouse_button<F: Fn(crate::event::MouseButton, bool) -> bool + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnMouseButton<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnMouseButton::new(self, callback)
    }

    /// Add a keyboard handler to this view
    ///
    /// # Arguments
    /// * `callback` - Function to call for keyboard events. Return `true` to consume the event.
    fn on_key<F: Fn(crate::event::KeyEvent) -> bool + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnKey<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnKey::new(self, callback)
    }

    /// Handle any input event localized to this view.
    ///
    /// The callback runs during target or bubble dispatch and may consume the
    /// event by returning `true`.
    fn on_event<F: Fn(&crate::event::Event) -> bool + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnEvent<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnEvent::new(self, callback)
    }

    /// Handle input during capture, before a descendant receives the event.
    ///
    /// The callback runs only during capture dispatch, from the root toward
    /// the target's parent. Return `true` to stop target and bubble dispatch,
    /// or `false` to let the event continue. Wrap the view containing the
    /// focused control to handle shortcuts before that control edits text.
    /// Events dispatched only to the target, such as IME commits and focus
    /// changes, do not invoke this callback.
    fn on_event_capture<F: Fn(&crate::event::Event) -> bool + Clone + 'static>(
        self,
        callback: F,
    ) -> crate::views::modifiers::OnEvent<Self, F>
    where
        Self: Sized,
    {
        crate::views::modifiers::OnEvent::new_capture(self, callback)
    }

    /// Use this view with a key, wherever the keyboard focus is.
    ///
    /// A button is pressed, a toggle switched, and a text field gets the focus,
    /// as the first enabled control in this view would be by a click:
    ///
    /// ```no_run
    /// # use scarlet_ui_core::prelude::*;
    /// # fn example(save: impl Fn() + 'static) {
    /// Button::new("Save")
    ///     .on_click(save)
    ///     .keyboard_shortcut(Shortcut::primary('s'));
    /// # }
    /// ```
    ///
    /// The focused view and those around it get the key first, so that a text
    /// field keeps the keys it edits with. A shortcut is used once per press.
    /// It rests while the view is disabled, covered by a sheet or an alert, or
    /// not part of the window. If several views have the same one, the first
    /// that can be used takes it.
    fn keyboard_shortcut(
        self,
        shortcut: crate::event::Shortcut,
    ) -> crate::views::modifiers::KeyboardShortcut<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::KeyboardShortcut::new(self, shortcut, None)
    }

    /// Do something with a key while this view is there, for what has no
    /// control. The rules are those of [`Self::keyboard_shortcut`].
    fn on_shortcut(
        self,
        shortcut: crate::event::Shortcut,
        action: impl Fn() + 'static,
    ) -> crate::views::modifiers::KeyboardShortcut<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::KeyboardShortcut::new(
            self,
            shortcut,
            Some(alloc::rc::Rc::new(action)),
        )
    }

    /// Name this view for screen readers and other assistive technology.
    ///
    /// Controls that show their own text do not need it. Pictures, toggles and
    /// sliders do. A modifier applied later replaces an earlier one, and it
    /// describes the one node inside or a container of several.
    fn accessibility_label(
        self,
        label: impl Into<String>,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_label(label)
    }

    /// State the current value in words, such as "3 of 5 stars".
    fn accessibility_value(
        self,
        value: impl Into<String>,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_value(value)
    }

    /// Say what using this view does.
    fn accessibility_hint(
        self,
        hint: impl Into<String>,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_hint(hint)
    }

    /// Leave this view and its content out for assistive technology. Use it for
    /// decoration and for text that repeats a label.
    fn accessibility_hidden(self, hidden: bool) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_hidden(hidden)
    }

    /// Say what kind of control this view is.
    fn accessibility_role(
        self,
        role: crate::accessibility::AccessibilityRole,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_role(role)
    }

    /// Make this view a heading. Level 1 is the most important.
    fn accessibility_heading(self, level: u8) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_heading(level)
    }

    /// Say whether this view is the selected one among its siblings.
    fn accessibility_selected(
        self,
        selected: bool,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_selected(selected)
    }

    /// Announce changes to this view without focus moving to it.
    fn accessibility_live(
        self,
        live: crate::accessibility::AccessibilityLive,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_live(live)
    }

    /// Choose how the content of this view appears: merged into one node, kept
    /// in a container, or replaced by this view's own description.
    fn accessibility_element(
        self,
        children: crate::views::modifiers::AccessibilityChildren,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_element(children)
    }

    /// Offer a primary action. A plain view becomes a button.
    fn accessibility_action(
        self,
        action: impl Fn() + 'static,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_action(action)
    }

    /// Offer increment (`true`) and decrement (`false`). A plain view becomes a
    /// slider.
    fn accessibility_adjustable(
        self,
        action: impl Fn(bool) + 'static,
    ) -> crate::views::modifiers::AccessibilityView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::AccessibilityView::new(self).accessibility_adjustable(action)
    }

    /// Make this view accept keyboard focus.
    ///
    /// Inside a [`disabled`](Self::disabled) view it does not take the focus.
    /// If it had the focus, `focused` becomes `false`. Setting `focused` to
    /// `true` meanwhile focuses the view once it is enabled.
    ///
    /// # Arguments
    /// * `focused` - State that tracks whether the view is focused.
    fn focusable(
        self,
        focused: impl Into<crate::state::Binding<bool>>,
    ) -> crate::views::modifiers::Focusable<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Focusable::new(self, focused)
    }

    /// Read and move the keyboard focus of the control inside this view.
    ///
    /// `focused` becomes `true` when the focus enters this view, however it got
    /// there, and `false` when it leaves. Setting it to `true` moves the focus to
    /// the first control in it that Tab can reach, and scrolls that into view.
    /// Setting it to `false` gives the focus up. With a
    /// [`FocusState`](crate::FocusState) one value does this for several controls.
    ///
    /// A control that cannot take the focus yet, for example a disabled one, gets
    /// it once it can, unless a person moves the focus or the value is set back
    /// before.
    ///
    /// This view itself does not take the focus. Use
    /// [`focusable`](Self::focusable) for a view that handles keys on its own.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let (text, editing) = (State::<String>::default(), State::<bool>::default());
    /// let edit = editing.clone();
    /// let row = HStack::new((
    ///     TextField::new(text).focused(editing),
    ///     Button::new("Edit").on_click(move || edit.set(true)),
    /// ));
    /// ```
    fn focused(
        self,
        focused: impl Into<crate::state::Binding<bool>>,
    ) -> crate::views::modifiers::Focused<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Focused::new(self, focused.into())
    }

    /// Give the control inside this view the focus each time this view appears.
    ///
    /// Of several that appear together, the last one gets it. Do not use it in a
    /// row of a long list: rows appear again while the list scrolls.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let search = TextField::new(State::<String>::default()).initial_focus();
    /// ```
    fn initial_focus(self) -> crate::views::modifiers::Focused<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Focused::new(self, crate::state::Binding::constant(true))
    }

    /// Set a value for this view and everything inside it, which can read it
    /// with [`EnvironmentKey::current`](crate::EnvironmentKey::current).
    ///
    /// Name the key: `view.environment::<Accent>(Color::RED)`. Of several
    /// surrounding views that set it, the closest one counts.
    fn environment<K: crate::environment::EnvironmentKey>(
        self,
        value: K::Value,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::new::<K>(self, value)
    }

    /// Show this view and everything inside it in light or dark colors.
    ///
    /// Menus, sheets, alerts, popovers and tooltips that open from inside
    /// follow, and so do the default colors of every control. A plain
    /// [`Color`](crate::Color) stays as it is; use a [`SystemColor`](crate::SystemColor) or
    /// an [`AdaptiveColor`](crate::AdaptiveColor) for one that changes too.
    ///
    /// The view gets no background. For a whole window use
    /// [`Window::color_scheme`](crate::Window::color_scheme).
    fn color_scheme(
        self,
        scheme: crate::color::ColorScheme,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::changing(self, move |outer| {
            outer.with_color_scheme(scheme)
        })
    }

    /// Show this view and everything inside it with the colors of a
    /// [`ColorPalette`](crate::ColorPalette), and in the scheme it is for.
    ///
    /// Where something inside sets that scheme again, it gets this palette.
    fn palette(
        self,
        palette: crate::color::ColorPalette,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::changing(self, move |outer| {
            outer.with_palette(palette.clone())
        })
    }

    /// Set the palettes that light and dark views in here use, without
    /// choosing between the two.
    fn palettes(
        self,
        light: crate::color::ColorPalette,
        dark: crate::color::ColorPalette,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::changing(self, move |outer| {
            outer.with_palettes(light.clone(), dark.clone())
        })
    }

    /// Change the color that marks selections, values and the focus in this
    /// view, which is [`SystemColor::Primary`](crate::SystemColor::Primary).
    fn tint(
        self,
        color: impl Into<crate::color::AdaptiveColor>,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        let color = color.into();
        crate::environment::EnvironmentView::changing(self, move |outer| outer.with_tint(color))
    }

    /// Decide whether this view and everything inside it keeps movement to a
    /// minimum, whatever the system says.
    ///
    /// `false` is for movement that is what the view is about, such as in a
    /// game. See [`ReduceMotion`](crate::ReduceMotion) for what it changes.
    fn reduce_motion(self, reduces: bool) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::changing(self, move |outer| {
            outer.with_reduced_motion(reduces)
        })
    }

    /// Change the look of what appears above the window from inside this view:
    /// alerts, sheets, popovers, tooltips, menus and the options of a select.
    ///
    /// They are glass by default. Shape and shadow stay those of each kind, so
    /// the elevation of `style` does not count.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let help = Text::new("Total")
    ///     .help("With taxes")
    ///     .panel_style(SurfaceStyle::solid(SystemColor::Surface));
    /// ```
    fn panel_style(
        self,
        style: crate::views::SurfaceStyle,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::changing(self, move |outer| {
            outer.with_panel_style(style)
        })
    }

    /// Draw the buttons in this view with a [`ButtonStyle`](crate::ButtonStyle).
    /// They act as before.
    ///
    /// It also reaches buttons in what opens above the window from inside, but
    /// not those of alerts, nor buttons with
    /// [`header_style`](crate::Button::header_style). Of several surrounding
    /// styles the closest one counts, and
    /// [`AutomaticButtonStyle`](crate::AutomaticButtonStyle) brings the standard
    /// look back.
    fn button_style<S: crate::ButtonStyle + PartialEq>(
        self,
        style: S,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        let change = crate::views::provide_button_style(style);
        crate::environment::EnvironmentView::changing(self, change)
    }

    /// Draw the toggles in this view with a [`ToggleStyle`](crate::ToggleStyle),
    /// as [`button_style`](Self::button_style) does for buttons.
    fn toggle_style<S: crate::ToggleStyle + PartialEq>(
        self,
        style: S,
    ) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        let change = crate::views::provide_toggle_style(style);
        crate::environment::EnvironmentView::changing(self, change)
    }

    /// Follow a drag that begins in this view, with a mouse or a finger.
    ///
    /// `action` gets [`GesturePhase::Started`], any number of `Moved`, and then
    /// exactly one of `Ended` and `Cancelled`. Cancelled means that the drag did
    /// not happen: set back what it changed. That is so when Escape is pressed,
    /// the window loses the focus, a second finger comes down on this view, or it
    /// is disabled or removed. Fingers on other views do not matter.
    ///
    /// Buttons in this view can still be clicked. Sliders and other controls that
    /// are dragged themselves keep their own drag, and a text keeps that of the
    /// mouse. To carry a value to another view, use [`draggable`](Self::draggable).
    /// A drag cannot be made with the keyboard or a screen reader, so offer the
    /// same in another way as well.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let width = State::new(200.0_f32);
    /// let before = State::new(200.0_f32);
    /// let handle = Rectangle::new().frame(6.0, 40.0).on_drag_gesture(
    ///     DragGesture::new().axis(TouchDragAxis::Horizontal),
    ///     move |drag| match drag.phase {
    ///         GesturePhase::Started => before.set(width.get()),
    ///         GesturePhase::Moved => width.set(before.get() + drag.translation.dx),
    ///         GesturePhase::Cancelled => width.set(before.get()),
    ///         GesturePhase::Ended => {}
    ///     },
    /// );
    /// ```
    ///
    /// [`GesturePhase::Started`]: crate::event::GesturePhase::Started
    fn on_drag_gesture(
        self,
        gesture: crate::event::DragGesture,
        action: impl Fn(crate::event::DragEvent) + 'static,
    ) -> crate::views::modifiers::GestureView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::GestureView::drag(self, gesture, action)
    }

    /// Run `action` when this view is clicked or tapped `count` times in a row.
    ///
    /// With a count of 2 it runs for the second click. Nothing waits to see
    /// whether more clicks follow, so an action for one click runs before one
    /// for two. A click on a button inside does not count.
    ///
    /// For what a single click does, use a [`Button`](crate::views::Button) or
    /// [`on_click`](Self::on_click). Those can be used with a screen reader, and
    /// a button also with the keyboard. A gesture cannot, so offer what several
    /// clicks do in another way as well.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let zoom = State::new(2.0_f32);
    /// let map = Text::new("Map").on_tap_gesture(2, move |_| zoom.set(1.0));
    /// ```
    fn on_tap_gesture(
        self,
        count: u8,
        action: impl Fn(crate::event::TapEvent) + 'static,
    ) -> crate::views::modifiers::GestureView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::GestureView::tap(self, count, action)
    }

    /// Run `action` when this view is held down without moving, while it is
    /// still down. Nothing else follows from that press, a click included.
    ///
    /// On a [`draggable`](Self::draggable) view a finger lifts the item after
    /// 0.4 seconds, which is earlier than the default here. Choose a shorter
    /// time, or do not put both on one view. Few people find a long press by
    /// themselves, and a screen reader cannot make one, so offer the same in
    /// another way as well.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let editing = State::new(false);
    /// let title = Text::new("Title")
    ///     .on_long_press_gesture(LongPressGesture::new(), move |_| editing.set(true));
    /// ```
    fn on_long_press_gesture(
        self,
        gesture: crate::event::LongPressGesture,
        action: impl Fn(crate::event::LongPressEvent) + 'static,
    ) -> crate::views::modifiers::GestureView<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::GestureView::long_press(self, gesture, action)
    }

    /// Let the user drag this view onto a
    /// [`drop_destination`](Self::drop_destination) for values of type `T` in
    /// the same window, which gets a clone of `payload`.
    ///
    /// The mouse drags once it moves with its button down, a finger after
    /// resting on the view. Clicks still work, and sliders, text fields and
    /// other controls inside that are dragged themselves keep doing so. The
    /// view answers to the press like a button of its size, unless a button in
    /// it takes the press.
    ///
    /// ```no_run
    /// use scarlet_ui_core::prelude::*;
    ///
    /// # let files = State::new(Vec::<String>::new());
    /// let file = Text::new("notes.txt").draggable("notes.txt".to_string());
    /// let folder = Text::new("Documents").drop_destination(move |name: String, _| {
    ///     files.update(|files| files.push(name.clone()));
    /// });
    /// ```
    fn draggable<T: Clone + 'static>(self, payload: T) -> crate::views::DraggableView<Self, T>
    where
        Self: Sized + Clone,
    {
        crate::views::DraggableView::new(self, payload)
    }

    /// Take values of type `T` that are dropped on this view. `on_drop` also
    /// gets the place, in the coordinates of this view.
    ///
    /// Of nested destinations that take the value, the innermost one gets it.
    fn drop_destination<T: Clone + 'static>(
        self,
        on_drop: impl Fn(T, crate::geometry::Point) + 'static,
    ) -> crate::views::DropDestinationView<Self, T>
    where
        Self: Sized + Clone,
    {
        crate::views::DropDestinationView::new(self, on_drop)
    }

    /// Let the user select and copy the [`Text`](crate::views::Text) and
    /// [`RichText`](crate::views::RichText) in this view.
    ///
    /// Each text has a selection of its own for now. Do not rely on a selection
    /// ending where its text ends. The text does not react to clicks
    /// for a view around it while the pointer selects, so do not use this for
    /// the labels of clickable things.
    fn text_selection(self, enabled: bool) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        self.environment::<crate::views::TextSelectionEnabled>(enabled)
    }

    /// Disable the buttons, toggles, sliders, text fields, selects, the
    /// `on_click` and `on_key` actions in this view, and the focus of
    /// `focusable` views.
    ///
    /// A control is enabled only if nothing around it is disabled, and it is
    /// not disabled by itself. A sheet that is presented from inside stays
    /// usable.
    fn disabled(self, disabled: bool) -> crate::environment::EnvironmentView<Self>
    where
        Self: Sized + Clone,
    {
        crate::environment::EnvironmentView::disabled(self, disabled)
    }

    /// Cache this view's rendered subtree behind a repaint boundary.
    ///
    /// Ancestor repaints can reuse the cached subtree and composite it at the
    /// boundary's current position. Changes inside the boundary invalidate the
    /// cache and repaint the subtree.
    fn repaint_boundary(self) -> crate::views::modifiers::RepaintBoundary<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::RepaintBoundary::new(self)
    }

    /// Clip this view to its bounds
    fn clip(self) -> crate::views::modifiers::Clip<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Clip::new(self, 0.0)
    }

    /// Clip this view to rounded corners
    ///
    /// What is cut off cannot be hit either. For other shapes, see
    /// [`clip_shape`](Self::clip_shape).
    ///
    /// # Arguments
    /// * `radius` - Corner radius
    fn clip_radius(self, radius: f32) -> crate::views::modifiers::Clip<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Clip::new(self, radius)
    }

    /// Show and hit only what is inside a shape: a [`Circle`](crate::Circle), a
    /// [`Capsule`](crate::Capsule), a [`RoundedRectangle`](crate::RoundedRectangle)
    /// or a [`Shape`](crate::Shape) of your own.
    ///
    /// The view keeps its size. What is cut off is not seen, and clicks, touches
    /// and hover there reach what is behind.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let picture = Rectangle::new().fill(Color::BLUE).frame(48.0, 48.0);
    /// let round = picture.clip_shape(Circle);
    /// let tag = Text::new("New")
    ///     .padding(6.0)
    ///     .background(SystemColor::SurfaceVariant)
    ///     .clip_shape(Capsule);
    /// ```
    fn clip_shape<S>(self, shape: S) -> crate::views::modifiers::ClipShape<Self, S>
    where
        Self: Sized,
        S: crate::shape::Shape,
    {
        crate::views::modifiers::ClipShape::to_shape(self, shape)
    }

    /// Put a count or a dot on the top right corner of this view.
    ///
    /// Takes a number, a `bool` for a dot, or a [`Badge`](crate::Badge). Zero
    /// and `false` show nothing. The badge takes no room in the layout, and is
    /// read together with the view by assistive technology.
    fn badge(self, badge: impl Into<crate::views::Badge>) -> crate::views::BadgeView<Self>
    where
        Self: Sized,
    {
        crate::views::BadgeView::new(self, badge.into())
    }

    /// Draw a sharp border over this view.
    ///
    /// The border is painted on top of the view and kept inside its bounds. It
    /// is separate from clipping: use `.clip_radius()` together with
    /// `.border_rounded()` for a rounded view with a matching border.
    ///
    /// # Arguments
    /// * `color` - Border color
    /// * `width` - Border width
    fn border(
        self,
        color: impl Into<crate::color::AdaptiveColor>,
        width: f32,
    ) -> crate::views::modifiers::Border<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Border::new(self, color, width)
    }

    /// Draw a rounded border over this view.
    ///
    /// # Arguments
    /// * `color` - Border color
    /// * `width` - Border width
    /// * `radius` - Corner radius
    fn border_rounded(
        self,
        color: impl Into<crate::color::AdaptiveColor>,
        width: f32,
        radius: f32,
    ) -> crate::views::modifiers::Border<Self>
    where
        Self: Sized,
    {
        crate::views::modifiers::Border::with_corner_radius(self, color, width, radius)
    }
}

/// Blanket implementation of ViewExt for all View types
///
/// This makes all modifier methods available on any View implementation.
impl<V: View> ViewExt for V {}
