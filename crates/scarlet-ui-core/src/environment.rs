//! Values that a view hands to everything inside it.

use once_cell::race::OnceBox;

use crate::color::{AdaptiveColor, ColorPalette, ColorScheme, SystemColor};
use crate::element::{ComponentElement, Element};
use crate::system_preferences::ReduceMotion;
use crate::view::View;
use crate::views::surface::{PanelStyle, SurfaceStyle};
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::any::{Any, TypeId};

/// Names a value that views can take from the views around them.
///
/// [`ViewExt::environment`](crate::ViewExt::environment) sets the value for a
/// view and everything inside it, sheets and popovers included. A component
/// reads it with [`current`](Self::current) while it describes its content.
/// What lies between the two does not have to pass it on.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
/// use scarlet_ui_core::ComponentElement;
///
/// struct Accent;
///
/// impl EnvironmentKey for Accent {
///     type Value = Color;
///
///     fn default_value() -> Color {
///         Color::BLUE
///     }
/// }
///
/// #[derive(Clone)]
/// struct Badge(&'static str);
///
/// impl View for Badge {
///     fn create_element(&self) -> Box<dyn Element> {
///         Box::new(ComponentElement::new_with_builder(self.clone(), |badge| {
///             Box::new(Text::new(badge.0).color(Accent::current()))
///         }))
///     }
///
///     fn as_any(&self) -> &dyn std::any::Any {
///         self
///     }
/// }
///
/// let view = VStack::new((
///     Badge("Blue"),
///     HStack::new((Badge("Red"), Badge("Red, too"))).environment::<Accent>(Color::RED),
/// ));
/// ```
///
/// A value can be a [`State`](crate::State) or a [`Binding`](crate::Binding),
/// to share a model without passing it through every view. A component that
/// shows it has to subscribe to it as usual, for example by handing it to a
/// control or to `Text::from_state`.
pub trait EnvironmentKey: 'static {
    /// The type of the value.
    type Value: Clone + 'static;

    /// The value where no surrounding view sets one.
    fn default_value() -> Self::Value;

    /// The value for the view that is being described.
    ///
    /// Only call this while a view describes its content: in the `body` of a
    /// component or in the row builder of a list. Event callbacks run outside
    /// of any view and get the default value, so read the value before, and
    /// move it into the callback.
    fn current() -> Self::Value
    where
        Self: Sized,
    {
        current()
            .find(TypeId::of::<Self>())
            .and_then(|value| value.downcast_ref::<Self::Value>())
            .cloned()
            .unwrap_or_else(Self::default_value)
    }
}

/// Whether the controls here can be used: `false` inside
/// [`ViewExt::disabled`](crate::ViewExt::disabled).
///
/// The controls of this library follow it by themselves. A component that
/// handles input some other way can read it with [`EnvironmentKey::current`].
pub struct IsEnabled;

impl EnvironmentKey for IsEnabled {
    type Value = bool;

    fn default_value() -> bool {
        true
    }
}

/// What surrounds a view. Without any value it costs a null pointer, and an
/// element that remembers it shares the rest with its neighbors.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct Values(Option<Rc<Entry>>);

struct Entry {
    key: TypeId,
    value: Box<dyn Any>,
    /// Whether another value of this key is the same, if that can be told.
    same: fn(&dyn Any, &dyn Any) -> bool,
    outer: Values,
}

fn same<T: PartialEq + 'static>(a: &dyn Any, b: &dyn Any) -> bool {
    match (a.downcast_ref::<T>(), b.downcast_ref::<T>()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

impl Values {
    const NONE: Self = Self(None);

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    fn with<K: EnvironmentKey>(self, value: K::Value) -> Self {
        Self(Some(Rc::new(Entry {
            key: TypeId::of::<K>(),
            value: Box::new(value),
            same: |_, _| false,
            outer: self,
        })))
    }

    fn with_comparable<K: EnvironmentKey<Value: PartialEq>>(self, value: K::Value) -> Self {
        Self(Some(Rc::new(Entry {
            key: TypeId::of::<K>(),
            value: Box::new(value),
            same: same::<K::Value>,
            outer: self,
        })))
    }

    /// Whether nobody can tell these apart. `false` where that is not known.
    pub(crate) fn is_same_as(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                Rc::ptr_eq(a, b)
                    || (a.key == b.key
                        && (a.same)(a.value.as_ref(), b.value.as_ref())
                        && a.outer.is_same_as(&b.outer))
            }
            _ => false,
        }
    }

    fn colors(&self) -> Option<&Rc<Colors>> {
        self.find(TypeId::of::<Colors>())?.downcast_ref()
    }

    /// Whether views look the same in both.
    pub(crate) fn has_look_of(&self, other: &Self) -> bool {
        self.panel_style() == other.panel_style() && self.has_colors_of(other)
    }

    fn has_colors_of(&self, other: &Self) -> bool {
        match (self.colors(), other.colors()) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a.shown == b.shown,
            (Some(colors), None) | (None, Some(colors)) => colors.shown == ColorPalette::light(),
        }
    }

    fn with_colors(self, change: impl FnOnce(&mut Colors)) -> Self {
        let mut colors = self
            .colors()
            .map_or_else(Colors::default, |colors| (**colors).clone());
        change(&mut colors);
        colors.shown = colors.resolve();
        self.with_comparable::<Colors>(Rc::new(colors))
    }

    /// Choose the colors for light or dark surroundings.
    pub(crate) fn with_color_scheme(self, scheme: ColorScheme) -> Self {
        self.with_colors(|colors| colors.scheme = scheme)
    }

    /// Use other colors for the scheme of the palette, and that scheme.
    pub(crate) fn with_palette(self, palette: ColorPalette) -> Self {
        self.with_colors(|colors| {
            colors.scheme = palette.scheme();
            *colors.of_scheme() = palette;
        })
    }

    /// Use other colors for both schemes.
    pub(crate) fn with_palettes(self, light: ColorPalette, dark: ColorPalette) -> Self {
        self.with_colors(|colors| (colors.light, colors.dark) = (light, dark))
    }

    pub(crate) fn with_tint(self, tint: AdaptiveColor) -> Self {
        self.with_colors(|colors| colors.tint = Some(tint))
    }

    pub(crate) fn with_reduced_motion(self, reduces: bool) -> Self {
        self.with_comparable::<ReduceMotion>(reduces)
    }

    /// Let what an element sets in motion outside of any description, when it
    /// gets an event for example, follow what surrounds it. Nothing else of
    /// that shows.
    pub(crate) fn enter_for_motion(&self) -> Scope {
        if self.is_empty() {
            return Scope(None);
        }
        let reduces = self
            .find(TypeId::of::<ReduceMotion>())
            .and_then(|value| value.downcast_ref::<bool>());
        match reduces {
            Some(reduces) if *reduces != ReduceMotion::current() => {
                Scope(Some(replace(current().with_reduced_motion(*reduces))))
            }
            _ => Scope(None),
        }
    }

    /// Choose the look of what appears above the window from here.
    pub(crate) fn with_panel_style(self, style: SurfaceStyle) -> Self {
        self.with_comparable::<PanelStyle>(Some(style))
    }

    fn panel_style(&self) -> Option<&SurfaceStyle> {
        self.find(TypeId::of::<PanelStyle>())?
            .downcast_ref::<Option<SurfaceStyle>>()?
            .as_ref()
    }

    fn find(&self, key: TypeId) -> Option<&dyn Any> {
        let mut values = self;
        while let Some(entry) = values.0.as_deref() {
            if entry.key == key {
                return Some(entry.value.as_ref());
            }
            values = &entry.outer;
        }
        None
    }

    /// For what appears above the window: it is not a part of what a view
    /// around the presenting one disabled, and has to stay usable.
    pub(crate) fn for_presentation(self) -> Self {
        let _scope = self.enter();
        if IsEnabled::current() {
            self
        } else {
            self.with_comparable::<IsEnabled>(true)
        }
    }

    /// Make this the environment of the views described until the scope ends.
    pub(crate) fn enter(&self) -> Scope {
        if self.is_current() {
            return Scope(None);
        }
        Scope(Some(replace(self.clone())))
    }

    pub(crate) fn is_current(&self) -> bool {
        let current = current();
        match (&self.0, &current.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// The colors around a view. This is the key as well as the value.
#[derive(Clone, PartialEq)]
struct Colors {
    scheme: ColorScheme,
    light: ColorPalette,
    dark: ColorPalette,
    tint: Option<AdaptiveColor>,
    /// What the rest comes to.
    shown: ColorPalette,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            scheme: ColorScheme::Light,
            light: ColorPalette::light(),
            dark: ColorPalette::dark(),
            tint: None,
            shown: ColorPalette::light(),
        }
    }
}

impl EnvironmentKey for Colors {
    type Value = Rc<Colors>;

    fn default_value() -> Rc<Colors> {
        Rc::default()
    }
}

impl Colors {
    fn of_scheme(&mut self) -> &mut ColorPalette {
        match self.scheme {
            ColorScheme::Light => &mut self.light,
            ColorScheme::Dark => &mut self.dark,
        }
    }

    fn resolve(&mut self) -> ColorPalette {
        let palette = self.of_scheme().clone();
        let Some(tint) = self.tint else {
            return palette;
        };
        let tint = tint.resolve(&palette);
        palette
            .with(SystemColor::Primary, tint)
            .with(SystemColor::PrimaryLight, tint.lighten(0.3))
            .with(SystemColor::PrimaryDark, tint.darken(0.3))
    }
}

/// Read the palette around the view that is being described or drawn.
pub(crate) fn with_palette<T>(read: impl FnOnce(&ColorPalette) -> T) -> T {
    // Most windows set none, and every color of every view asks.
    static STANDARD: OnceBox<ColorPalette> = OnceBox::new();
    match current().colors() {
        Some(colors) => read(&colors.shown),
        None => read(STANDARD.get_or_init(|| Box::new(ColorPalette::light()))),
    }
}

/// Brings the previous environment back, also when unwinding.
#[doc(hidden)]
#[must_use]
pub struct Scope(Option<Values>);

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(outer) = self.0.take() {
            replace(outer);
        }
    }
}

#[cfg(feature = "std")]
std::thread_local! {
    static CURRENT: core::cell::RefCell<Values> = const { core::cell::RefCell::new(Values::NONE) };
}

// See `animation::CURRENT` for why the legacy runtime uses the process id.
#[cfg(not(feature = "std"))]
static CURRENT: crate::os::Mutex<alloc::collections::BTreeMap<u32, OfTask>> =
    crate::os::Mutex::new(alloc::collections::BTreeMap::new());

#[cfg(not(feature = "std"))]
struct OfTask(Values);

// SAFETY: An entry of the map is only added, cloned and removed by the task
// whose id is its key, so its reference counts are never shared.
#[cfg(not(feature = "std"))]
unsafe impl Send for OfTask {}

/// The environment of the view that is being described.
pub(crate) fn current() -> Values {
    #[cfg(feature = "std")]
    {
        CURRENT.with(|current| current.borrow().clone())
    }
    #[cfg(not(feature = "std"))]
    {
        CURRENT
            .lock()
            .get(&std::task::getpid())
            .map(|values| values.0.clone())
            .unwrap_or_default()
    }
}

fn replace(values: Values) -> Values {
    #[cfg(feature = "std")]
    {
        CURRENT.with(|current| current.replace(values))
    }
    #[cfg(not(feature = "std"))]
    {
        let mut current = CURRENT.lock();
        let task = std::task::getpid();
        let outer = if values.is_empty() {
            current.remove(&task)
        } else {
            current.insert(task, OfTask(values))
        };
        outer.map(|values| values.0).unwrap_or_default()
    }
}

/// A view with a changed environment. Created with
/// [`ViewExt::environment`](crate::ViewExt::environment) and
/// [`ViewExt::disabled`](crate::ViewExt::disabled).
#[derive(Clone)]
pub struct EnvironmentView<V: View> {
    inner: V,
    change: Rc<dyn Fn(Values) -> Values>,
}

impl<V: View> EnvironmentView<V> {
    pub(crate) fn new<K: EnvironmentKey>(inner: V, value: K::Value) -> Self {
        Self {
            inner,
            change: Rc::new(move |outer| outer.with::<K>(value.clone())),
        }
    }

    pub(crate) fn changing(inner: V, change: impl Fn(Values) -> Values + 'static) -> Self {
        Self {
            inner,
            change: Rc::new(change),
        }
    }

    pub(crate) fn disabled(inner: V, disabled: bool) -> Self {
        Self {
            inner,
            // Nothing inside a disabled view can be enabled again.
            change: Rc::new(move |outer| {
                if disabled {
                    outer.with_comparable::<IsEnabled>(false)
                } else {
                    outer
                }
            }),
        }
    }
}

impl<V: View + Clone> View for EnvironmentView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::providing_environment(
            self.clone(),
            |view| Box::new(view.inner.clone()),
            |view, outer| (view.change)(outer),
        ))
    }

    // The wrapped view subscribes for itself.
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A view mounted somewhere else than where it was described.
#[derive(Clone)]
pub(crate) struct Transplanted {
    pub(crate) content: Box<dyn View>,
    pub(crate) environment: Values,
}

impl View for Transplanted {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::providing_environment(
            self.clone(),
            |view| view.content.clone(),
            |view, _| view.environment.clone(),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests;
