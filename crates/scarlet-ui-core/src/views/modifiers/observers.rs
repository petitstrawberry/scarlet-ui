//! Watching the pointer and the modifier keys without taking part in events.
//!
//! The views only hold the actions. The event dispatcher finds out when one is
//! to run.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;

use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::event::{HoverPhase, InputObserver, KeyModifiers, ObserverAction};
use crate::geometry::{Point, Rect, Size};
use crate::state::Listenable;
use crate::view::View;

/// A view that watches the pointer over it. See
/// [`ViewExt::on_pointer_hover`](crate::ViewExt::on_pointer_hover).
#[derive(Clone)]
pub struct OnPointerHover<V: View> {
    inner: V,
    action: Rc<dyn Fn(HoverPhase)>,
}

impl<V: View> OnPointerHover<V> {
    pub(crate) fn new(inner: V, action: impl Fn(HoverPhase) + 'static) -> Self {
        Self {
            inner,
            action: Rc::new(action),
        }
    }
}

impl<V: View + Clone> View for OnPointerHover<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| {
                let action = ObserverAction::new(view.action.clone());
                ObserverRenderObject::new(InputObserver::Hover(action))
            },
            |object, view| {
                if let InputObserver::Hover(action) = &object.observer {
                    action.replace(&view.action);
                }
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

/// A view that watches the modifier keys while the focus is in it. See
/// [`ViewExt::on_modifiers_changed`](crate::ViewExt::on_modifiers_changed).
#[derive(Clone)]
pub struct OnModifiersChanged<V: View> {
    inner: V,
    action: Rc<dyn Fn(KeyModifiers)>,
}

impl<V: View> OnModifiersChanged<V> {
    pub(crate) fn new(inner: V, action: impl Fn(KeyModifiers) + 'static) -> Self {
        Self {
            inner,
            action: Rc::new(action),
        }
    }
}

impl<V: View + Clone> View for OnModifiersChanged<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| {
                let action = ObserverAction::new(view.action.clone());
                ObserverRenderObject::new(InputObserver::Modifiers(action))
            },
            |object, view| {
                if let InputObserver::Modifiers(action) = &object.observer {
                    action.replace(&view.action);
                }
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

/// Lays out like the view inside, and has something to be told.
pub(crate) struct ObserverRenderObject {
    observer: InputObserver,
    size: Size,
}

impl ObserverRenderObject {
    fn new(observer: InputObserver) -> Self {
        Self {
            observer,
            size: Size::ZERO,
        }
    }
}

impl ElementRenderObject for ObserverRenderObject {
    fn input_observer(&self) -> Option<&InputObserver> {
        Some(&self.observer)
    }

    /// The pointer is over a hovered view between its parts as well. To watch the
    /// keys changes nothing for the pointer.
    fn hit_test(&self, point: Point) -> bool {
        matches!(self.observer, InputObserver::Hover(_))
            && Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn depends_only_on_children(&self) -> bool {
        true
    }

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
        let Some(child) = children.first_mut() else {
            return self.layout(constraints);
        };
        self.size = child.layout(constraints);
        child.set_position(Point::ZERO);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
