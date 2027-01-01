//! Telling an application that a view comes, goes, or gets another value.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};

use crate::after_update::after_update;
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Size};
use crate::state::Listenable;
use crate::view::View;

type Action = Rc<dyn Fn()>;

/// A view that tells when it appears. See
/// [`ViewExt::on_appear`](crate::ViewExt::on_appear).
#[derive(Clone)]
pub struct OnAppear<V: View> {
    inner: V,
    action: Action,
}

impl<V: View> OnAppear<V> {
    pub(crate) fn new(inner: V, action: impl Fn() + 'static) -> Self {
        Self {
            inner,
            action: Rc::new(action),
        }
    }
}

impl<V: View + Clone> View for OnAppear<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| {
                Observer::new(Appearance {
                    laid_out: false,
                    pending: Rc::new(Pending {
                        waits: Cell::new(false),
                        action: RefCell::new(view.action.clone()),
                    }),
                })
            },
            |object, view| {
                *object.observes.pending.action.borrow_mut() = view.action.clone();
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A view that tells when it has gone. See
/// [`ViewExt::on_disappear`](crate::ViewExt::on_disappear).
#[derive(Clone)]
pub struct OnDisappear<V: View> {
    inner: V,
    action: Action,
}

impl<V: View> OnDisappear<V> {
    pub(crate) fn new(inner: V, action: impl Fn() + 'static) -> Self {
        Self {
            inner,
            action: Rc::new(action),
        }
    }
}

impl<V: View + Clone> View for OnDisappear<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| {
                Observer::new(Disappearance {
                    laid_out: false,
                    presence: Rc::new(Cell::new(Presence::Away)),
                    action: view.action.clone(),
                })
            },
            |object, view| {
                object.observes.action = view.action.clone();
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A view that compares a value with the one of its last description. See
/// [`ViewExt::on_change_of`](crate::ViewExt::on_change_of).
#[derive(Clone)]
pub struct OnChangeOf<V: View, T: Clone + 'static> {
    inner: V,
    value: T,
    action: Rc<dyn Fn(&T, &T)>,
}

impl<V: View, T: Clone + 'static> OnChangeOf<V, T> {
    pub(crate) fn new(inner: V, value: T, action: impl Fn(&T, &T) + 'static) -> Self {
        Self {
            inner,
            value,
            action: Rc::new(action),
        }
    }
}

impl<V: View + Clone, T: PartialEq + Clone + 'static> View for OnChangeOf<V, T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| Observer::new(Last(view.value.clone())),
            |object, view| {
                let Last(last) = &mut object.observes;
                if *last != view.value {
                    let old = core::mem::replace(last, view.value.clone());
                    let new = view.value.clone();
                    let action = view.action.clone();
                    after_update(Box::new(move || action(&old, &new)));
                }
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What an [`Observer`] does as its view comes and goes.
pub(crate) trait Observes: 'static {
    /// After each layout.
    fn laid_out(&mut self) {}
    /// After the view was removed for good.
    fn removed(&mut self) {}
    /// Whether the view can have content outside of its bounds.
    fn reaches_outside(&self) -> bool {
        false
    }
}

struct Appearance {
    laid_out: bool,
    pending: Rc<Pending>,
}

struct Pending {
    /// Whether the end of the update is still to come. A view that is gone by
    /// then never appeared.
    waits: Cell<bool>,
    action: RefCell<Action>,
}

impl Observes for Appearance {
    fn laid_out(&mut self) {
        if core::mem::replace(&mut self.laid_out, true) {
            return;
        }
        self.pending.waits.set(true);
        let pending = Rc::downgrade(&self.pending);
        after_update(Box::new(move || {
            if let Some(pending) = pending.upgrade()
                && pending.waits.take()
            {
                // The action can lead to a new one, so nothing stays borrowed.
                let action = pending.action.borrow().clone();
                action();
            }
        }));
    }

    fn removed(&mut self) {
        self.pending.waits.set(false);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Presence {
    Away,
    /// Laid out in an update that is not over.
    Arriving,
    Here,
}

struct Disappearance {
    laid_out: bool,
    presence: Rc<Cell<Presence>>,
    action: Action,
}

impl Observes for Disappearance {
    fn laid_out(&mut self) {
        if core::mem::replace(&mut self.laid_out, true) {
            return;
        }
        self.presence.set(Presence::Arriving);
        let presence = Rc::downgrade(&self.presence);
        after_update(Box::new(move || {
            if let Some(presence) = presence.upgrade()
                && presence.get() == Presence::Arriving
            {
                presence.set(Presence::Here);
            }
        }));
    }

    fn removed(&mut self) {
        if self.presence.replace(Presence::Away) == Presence::Here {
            let action = self.action.clone();
            after_update(Box::new(move || action()));
        }
    }
}

/// The value of the last description.
struct Last<T>(T);

impl<T: 'static> Observes for Last<T> {}

/// Lays out like the view inside and leaves input and drawing to it.
pub(crate) struct Observer<O> {
    pub observes: O,
    size: Size,
}

impl<O> Observer<O> {
    pub fn new(observes: O) -> Self {
        Self {
            observes,
            size: Size::ZERO,
        }
    }
}

impl<O: Observes> RenderObject for Observer<O> {
    fn presentation_affects_subtree_bounds(&self) -> bool {
        self.observes.reaches_outside()
    }

    fn depends_only_on_children(&self) -> bool {
        true
    }

    // Each element is laid out at least once, which is all that counts here.
    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = match children.first_mut() {
            Some(child) => {
                let size = child.layout(constraints);
                child.set_position(Point::ZERO);
                size
            }
            None => self.layout(constraints),
        };
        self.observes.laid_out();
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, _point: Point) -> bool {
        // The content has the hit region.
        false
    }

    fn unmounted(&mut self) {
        self.observes.removed();
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;
