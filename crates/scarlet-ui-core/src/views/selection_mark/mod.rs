//! The background that marks the chosen one of several views, and that can be
//! picked up and let go on another one.

pub(crate) mod core;
mod object;

pub(crate) use object::{ItemRenderObject, MarkRenderObject};

use self::core::Place;
use crate::color::{AdaptiveColor, ColorPalette, SystemColor};
use crate::element::{ComponentElement, Element, RenderElement, UpdateResult};
use crate::environment::{EnvironmentKey, EnvironmentView, IsEnabled};
use crate::state::{Binding, Listenable};
use crate::view::View;
use crate::views::{Anchor, AnchorPreference, Preference, PreferenceKey, PreferenceReader};
use ::core::any::Any;
use ::core::marker::PhantomData;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use object::Choices;

/// The selection of the closest mark for values of this type.
struct MarkedBy<T>(PhantomData<T>);

impl<T: Clone + 'static> EnvironmentKey for MarkedBy<T> {
    type Value = Option<Binding<T>>;

    fn default_value() -> Self::Value {
        None
    }
}

/// The items for values of this type, with where they are in the mark and
/// whether they can be chosen.
struct PlacesOf<T>(PhantomData<T>);

impl<T: Clone + PartialEq + 'static> PreferenceKey for PlacesOf<T> {
    type Value = Vec<(T, Place)>;

    fn default_value() -> Self::Value {
        Vec::new()
    }

    fn reduce(all: &mut Self::Value, next: Self::Value) {
        all.extend(next);
    }
}

/// Write a choice, unless it is that already.
fn choose<T: Clone + PartialEq + 'static>(selection: &Binding<T>, value: &T) {
    if selection.get() != *value {
        selection.set(value.clone());
    }
}

/// A view that can be chosen. Made by
/// [`ViewExt::selection_item`](crate::ViewExt::selection_item).
pub struct SelectionItem<V: View, T: Clone + PartialEq + Send + Sync + 'static> {
    inner: AnchorPreference<V, PlacesOf<T>>,
    value: T,
}

impl<V: View, T: Clone + PartialEq + Send + Sync + 'static> SelectionItem<V, T> {
    pub(crate) fn new(inner: V, value: T) -> Self {
        let own = value.clone();
        let place = move |rect| {
            let enabled = IsEnabled::current();
            alloc::vec![(own.clone(), Place { rect, enabled })]
        };
        Self {
            inner: AnchorPreference::new(inner, Anchor::bounds(), place),
            value,
        }
    }

    /// What this is for assistive technology.
    fn choice(&self) -> Option<Rc<dyn object::Choice>> {
        let selection = MarkedBy::<T>::current()?;
        Some(Rc::new((selection, self.value.clone())))
    }
}

impl<T: Clone + PartialEq + 'static> object::Choice for (Binding<T>, T) {
    fn is_chosen(&self) -> bool {
        self.0.get() == self.1
    }

    fn choose(&self) {
        choose(&self.0, &self.1);
    }
}

impl<V, T> Clone for SelectionItem<V, T>
where
    V: View + Clone,
    T: Clone + PartialEq + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            value: self.value.clone(),
        }
    }
}

impl<V, T> View for SelectionItem<V, T>
where
    V: View + Clone,
    T: Clone + PartialEq + Send + Sync + 'static,
{
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| ItemRenderObject::new(view.choice(), IsEnabled::current()),
            |object, view| {
                object.choice = view.choice();
                object.enabled = IsEnabled::current();
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Marks the chosen one of the views in it. Made by
/// [`ViewExt::selection_mark`](crate::ViewExt::selection_mark).
pub struct SelectionMark<V: View, T: Clone + PartialEq + Send + Sync + 'static> {
    inner: V,
    selection: Binding<T>,
    style: MarkStyle,
}

#[derive(Clone, Copy, PartialEq)]
struct MarkStyle {
    fill: Option<AdaptiveColor>,
    radius: f32,
}

impl MarkStyle {
    fn color(&self) -> crate::color::Color {
        let fill = self
            .fill
            .unwrap_or_else(|| SystemColor::Primary.with_opacity(0.14));
        fill.resolve(&ColorPalette::current())
    }
}

impl<V: View, T: Clone + PartialEq + Send + Sync + 'static> SelectionMark<V, T> {
    pub(crate) fn new(inner: V, selection: Binding<T>) -> Self {
        let style = MarkStyle {
            fill: None,
            radius: 8.0,
        };
        Self {
            inner,
            selection,
            style,
        }
    }

    /// The color of the mark, a faint one of the accent color unless this is
    /// set. While the mark is held it is a drop of the same color without its
    /// opacity.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let days = State::new(StateId::new(1), 7);
    /// let choices = HStack::new((
    ///     Text::new("Week").padding(8.0).selection_item(7),
    ///     Text::new("Month").padding(8.0).selection_item(30),
    /// ));
    /// let picker = choices
    ///     .selection_mark(days)
    ///     .fill(SystemColor::Green.with_opacity(0.2))
    ///     .corner_radius(6.0);
    /// ```
    #[must_use]
    pub fn fill(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.style.fill = Some(color.into());
        self
    }

    /// The radius of the corners of the mark, 8 unless this is set. While it is
    /// held, its ends are round.
    #[must_use]
    pub fn corner_radius(mut self, radius: f32) -> Self {
        self.style.radius = radius.max(0.0);
        self
    }
}

impl<V, T> Clone for SelectionMark<V, T>
where
    V: View + Clone,
    T: Clone + PartialEq + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            selection: self.selection.clone(),
            style: self.style,
        }
    }
}

impl<V, T> View for SelectionMark<V, T>
where
    V: View + Clone,
    T: Clone + PartialEq + Send + Sync + 'static,
{
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let marked = PreferenceReader::placing::<PlacesOf<T>>(Marked(view.clone()));
            // One around this does not get the items in it.
            let hidden = Preference::<_, PlacesOf<T>>::new(marked, Vec::new());
            let selection = view.selection.clone();
            Box::new(EnvironmentView::changing(hidden, move |outer| {
                outer.with_comparable::<MarkedBy<T>>(Some(selection.clone()))
            }))
        }))
    }

    // The view that draws the mark subscribes for itself.
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The content with its mark, inside of what tells where the items are.
struct Marked<V: View, T: Clone + PartialEq + Send + Sync + 'static>(SelectionMark<V, T>);

impl<V, T> Clone for Marked<V, T>
where
    V: View + Clone,
    T: Clone + PartialEq + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<V, T> View for Marked<V, T>
where
    V: View + Clone,
    T: Clone + PartialEq + Send + Sync + 'static,
{
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |Self(mark)| {
                let choices = ChoicesOf {
                    selection: mark.selection.clone(),
                    values: Vec::new(),
                };
                MarkRenderObject::new(Box::new(choices), mark.style, IsEnabled::current())
            },
            |object, Self(mark)| object.follow(&mark.selection, mark.style, IsEnabled::current()),
            |view| &view.0.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        let mut all = self.0.inner.listenables();
        all.push(&self.0.selection);
        all
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The values of the items in a mark, in the order in which they are written.
struct ChoicesOf<T> {
    selection: Binding<T>,
    values: Vec<T>,
}

impl<T: Clone + PartialEq + 'static> Choices for ChoicesOf<T> {
    fn follow(&mut self, selection: &dyn Any) {
        if let Some(selection) = selection.downcast_ref::<Binding<T>>() {
            self.selection = selection.clone();
        }
    }

    fn take(&mut self, places: &dyn Any, taken: &mut Vec<Place>) -> Option<Vec<Option<usize>>> {
        let places = places.downcast_ref::<Vec<(T, Place)>>()?;
        taken.clear();
        taken.extend(places.iter().map(|(_, place)| *place));
        let values = places.iter().map(|(value, _)| value);
        if self.values.iter().eq(values.clone()) {
            return None;
        }
        let place_of = |old: &T| places.iter().position(|(value, _)| value == old);
        let moved = self.values.iter().map(place_of).collect();
        self.values = values.cloned().collect();
        Some(moved)
    }

    fn selected(&self) -> Option<usize> {
        let selected = self.selection.get();
        self.values.iter().position(|value| *value == selected)
    }

    fn choose(&self, index: usize) {
        if let Some(value) = self.values.get(index) {
            choose(&self.selection, value);
        }
    }
}

#[cfg(test)]
mod tests;
