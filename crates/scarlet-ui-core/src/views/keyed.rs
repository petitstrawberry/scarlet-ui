//! Explicit sibling identity for declarative views.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use crate::element::{ComponentElement, Element};
use crate::state::Listenable;
use crate::view::{View, ViewKey};
use crate::views::AnyView;

/// A View wrapper carrying stable identity among sibling Views.
#[derive(Clone)]
pub struct Keyed<V: View + Clone> {
    content: V,
    key: ViewKey,
}

impl<V: View + Clone> Keyed<V> {
    /// Wrap a View with a stable sibling key.
    ///
    /// # Arguments
    ///
    /// * `content` - View whose runtime identity should be retained.
    /// * `key` - Identity unique among the View's siblings.
    pub fn new(content: V, key: ViewKey) -> Self {
        Self { content, key }
    }

    /// Return the wrapped View.
    pub fn content(&self) -> &V {
        &self.content
    }
}

/// The page at an index of a view that shows one page at a time. Two pages are
/// never the same view, whatever their types are: neither the focus nor the
/// scroll position of one goes to the other.
pub(crate) fn page(index: usize, content: Box<dyn View>) -> Box<dyn View> {
    Box::new(Keyed::new(AnyView::from(content), index.into()))
}

fn build_keyed_child<V>(view: &Keyed<V>) -> Box<dyn View>
where
    V: View + Clone + 'static,
{
    view.content.clone_view()
}

impl<V> View for Keyed<V>
where
    V: View + Clone + 'static,
{
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            build_keyed_child::<V>,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        // The wrapped View or its descendants own these subscriptions. Keeping
        // this identity-only wrapper passive avoids duplicate rebuilds.
        Vec::new()
    }

    fn key(&self) -> Option<&ViewKey> {
        Some(&self.key)
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.content.content_consumes_safe_area()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.key == previous.key && self.content.is_unchanged_from(&previous.content)
            })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
