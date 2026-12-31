//! Reading and moving the keyboard focus of the control inside a view.
//!
//! The view only tells what it is asked for and what it knows. The event
//! dispatcher finds the control, moves the focus and reports where it is.

use alloc::boxed::Box;
use core::any::Any;
use core::cell::Cell;

use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Size};
use crate::state::{Binding, InvalidationKind, Listenable};
use crate::view::View;
use crate::views::selection::Notify;

/// A view that reports and moves the focus of the control in it. See
/// [`ViewExt::focused`](crate::ViewExt::focused).
#[derive(Clone)]
pub struct Focused<V: View> {
    inner: V,
    focused: Notify<bool>,
}

impl<V: View> Focused<V> {
    pub(crate) fn new(inner: V, focused: Binding<bool>) -> Self {
        Self {
            inner,
            // It tells the dispatcher something and changes nothing that is
            // shown, so the content need not be described again.
            focused: Notify(focused.into_state(), InvalidationKind::SelfPaint),
        }
    }
}

impl<V: View + Clone> View for Focused<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| FocusedRenderObject {
                focused: Binding::from(view.focused.0.clone()),
                known: Cell::new(false),
                turn: Cell::new(0),
                read: Cell::new((None, 0)),
                size: Size::ZERO,
            },
            |object, view| {
                // What it knows stays, so the focus follows a field that another
                // view shows now.
                object.focused = Binding::from(view.focused.0.clone());
                if object.read.get() == object.mark() {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn Listenable> {
        // The control has its own subscriptions.
        alloc::vec![&self.focused]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a view with [`Focused`] asks for, and how often that was settled.
pub(crate) type FocusMark = (Option<bool>, u32);

/// One type for all views, so that the dispatcher finds it.
pub(crate) struct FocusedRenderObject {
    focused: Binding<bool>,
    /// The value that the application and the dispatcher last agreed on.
    known: Cell<bool>,
    /// How often they agreed on another one. Without it, a request that was
    /// granted, lost and made again would look like the first one.
    turn: Cell<u32>,
    /// The mark that the pipeline knows.
    read: Cell<FocusMark>,
    size: Size,
}

impl FocusedRenderObject {
    /// The one that `element` shows, if it does.
    pub(crate) fn of(element: &dyn Element) -> Option<&Self> {
        element.render_object()?.as_any().downcast_ref()
    }

    /// What was asked for and not done yet.
    pub(crate) fn request(&self) -> Option<bool> {
        let wanted = self.focused.get();
        (wanted != self.known.get()).then_some(wanted)
    }

    fn mark(&self) -> FocusMark {
        (self.request(), self.turn.get())
    }

    /// For the pipeline, which looks again when this has changed.
    pub(crate) fn read_mark(&self) -> FocusMark {
        let mark = self.mark();
        self.read.set(mark);
        mark
    }

    /// Take the current value as agreed. Returns whether it was another one.
    pub(crate) fn settle(&self) -> bool {
        let now = self.focused.get();
        let changed = self.known.replace(now) != now;
        if changed {
            self.turn.set(self.turn.get().wrapping_add(1));
        }
        changed
    }

    /// Take back a request that has waited. The same one can be made again.
    pub(crate) fn withdraw(&self) {
        self.focused.set(false);
        self.settle();
        self.turn.set(self.turn.get().wrapping_add(1));
    }

    pub(crate) fn binding(&self) -> &Binding<bool> {
        &self.focused
    }
}

impl ElementRenderObject for FocusedRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn hit_test(&self, _point: Point) -> bool {
        false
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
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
