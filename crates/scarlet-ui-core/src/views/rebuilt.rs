//! A view for tests that is described anew when a state changes.

use crate::element::{ComponentElement, Element};
use crate::state::{Listenable, State};
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;

#[derive(Clone)]
pub(crate) struct Rebuilt<T: Clone + 'static> {
    state: State<T>,
    build: Rc<dyn Fn(T) -> Box<dyn View>>,
}

impl<T: Clone + 'static> Rebuilt<T> {
    pub fn new<V: View>(state: State<T>, build: impl Fn(T) -> V + 'static) -> Self {
        Self {
            state,
            build: Rc::new(move |value| Box::new(build(value))),
        }
    }
}

impl<T: Clone + 'static> View for Rebuilt<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            (view.build)(view.state.get())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
