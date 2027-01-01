//! Views that may be absent.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use crate::element::{ComponentElement, Element};
use crate::view::View;

/// `None` shows nothing and takes no space in a stack. Use `then` to write a
/// condition: `show.then(|| card.transition(Transition::opacity()))`.
impl<V: View + Clone> View for Option<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_optional_builder(
            self.clone(),
            |view| view.as_ref().map(|view| view.clone_view()),
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        // The present view owns its subscriptions, as in `Either`.
        Vec::new()
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.as_ref()
            .is_some_and(View::content_consumes_safe_area)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
