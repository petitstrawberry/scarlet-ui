//! A view whose type is not known to the one that holds it.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::{Any, TypeId};

use crate::element::Element;
use crate::state::Listenable;
use crate::view::{View, ViewKey};
use crate::views::modifiers::LayoutModifier;

#[cfg(test)]
#[path = "any_view_tests.rs"]
mod tests;

/// A view of any type, where one type is needed.
///
/// An `if` with two kinds of content, a list of different rows, or a panel that
/// one of several functions made. Changing the type of the content replaces it.
///
/// ```
/// use scarlet_ui_core::prelude::*;
///
/// fn detail(name: Option<&str>) -> AnyView {
///     match name {
///         Some(name) => AnyView::new(Text::new(name).padding(8.0)),
///         None => AnyView::new(Spacer::new()),
///     }
/// }
///
/// let row = HStack::new((detail(Some("Notes")), detail(None)));
/// ```
///
/// It takes the place of the content without an element of its own, so it costs
/// nothing in the tree. The content keeps its [`key`](crate::ViewExt::key).
/// Where there are few types that are all known, [`Either`](crate::views::Either)
/// needs no box.
#[derive(Clone)]
pub struct AnyView(Box<dyn View>);

impl AnyView {
    /// Wrap a view.
    pub fn new(view: impl View) -> Self {
        Self(Box::new(view))
    }
}

impl From<Box<dyn View>> for AnyView {
    fn from(view: Box<dyn View>) -> Self {
        Self(view)
    }
}

// Everything is what the content says, so that elements only ever see that.
impl View for AnyView {
    fn create_element(&self) -> Box<dyn Element> {
        self.0.create_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.0.listenables()
    }

    fn key(&self) -> Option<&ViewKey> {
        self.0.key()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        self.0.is_unchanged_from(previous)
    }

    fn own_listenables(&self) -> Option<Vec<&dyn Listenable>> {
        self.0.own_listenables()
    }

    fn layout_modifier(&self) -> Option<&dyn LayoutModifier> {
        self.0.layout_modifier()
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.0.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self.0.as_any()
    }

    fn type_id(&self) -> TypeId {
        View::type_id(&*self.0)
    }

    fn type_name(&self) -> &str {
        self.0.type_name()
    }
}
