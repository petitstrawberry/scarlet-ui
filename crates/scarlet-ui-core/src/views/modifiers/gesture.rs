//! Following drags and other gestures on any view.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;

use crate::after_update::after_update;
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{
    DragEvent, DragGesture, Event, GestureInput, GesturePhase, GestureSpec, LongPressEvent,
    LongPressGesture, MouseButton, MouseEvent, Phase, TapEvent, TouchDragAxis,
};
use crate::geometry::{Point, Size};
use crate::state::Listenable;
use crate::view::View;

type Action = Rc<dyn Fn(GestureInput)>;

/// A view with a gesture. See
/// [`ViewExt::on_drag_gesture`](crate::ViewExt::on_drag_gesture).
#[derive(Clone)]
pub struct GestureView<V: View> {
    inner: V,
    spec: GestureSpec,
    action: Action,
}

impl<V: View> GestureView<V> {
    pub(crate) fn drag(
        inner: V,
        gesture: DragGesture,
        action: impl Fn(DragEvent) + 'static,
    ) -> Self {
        Self {
            inner,
            spec: GestureSpec::Drag(gesture),
            action: Rc::new(move |input| {
                if let GestureInput::Drag(event) = input {
                    action(event);
                }
            }),
        }
    }

    pub(crate) fn tap(inner: V, count: u8, action: impl Fn(TapEvent) + 'static) -> Self {
        Self {
            inner,
            spec: GestureSpec::Tap {
                count: count.max(1),
            },
            action: Rc::new(move |input| {
                if let GestureInput::Tap(event) = input {
                    action(event);
                }
            }),
        }
    }

    pub(crate) fn long_press(
        inner: V,
        gesture: LongPressGesture,
        action: impl Fn(LongPressEvent) + 'static,
    ) -> Self {
        Self {
            inner,
            spec: GestureSpec::LongPress(gesture),
            action: Rc::new(move |input| {
                if let GestureInput::LongPress(event) = input {
                    action(event);
                }
            }),
        }
    }
}

impl<V: View + Clone> View for GestureView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| GestureRenderObject {
                spec: view.spec,
                action: view.action.clone(),
                enabled: IsEnabled::current(),
                running: None,
                size: Size::ZERO,
            },
            |object, view| {
                if !matches!(view.spec, GestureSpec::Drag(_)) {
                    // The new action is for another gesture.
                    object.cancel_after_update();
                }
                object.spec = view.spec;
                object.action = view.action.clone();
                object.enabled = IsEnabled::current();
                if !object.enabled {
                    object.cancel_after_update();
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

/// Lays out like the view inside, and hands on the gestures that the dispatcher
/// recognizes.
pub(crate) struct GestureRenderObject {
    spec: GestureSpec,
    action: Action,
    enabled: bool,
    /// The last event of a drag that has begun.
    running: Option<DragEvent>,
    size: Size,
}

impl GestureRenderObject {
    /// Tell of the end of a drag that is found out in the middle of an update.
    fn cancel_after_update(&mut self) {
        if let Some(mut event) = self.running.take() {
            event.phase = GesturePhase::Cancelled;
            let action = self.action.clone();
            after_update(Box::new(move || action(GestureInput::Drag(event))));
        }
    }
}

impl RenderObject for GestureRenderObject {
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
        match children.first_mut() {
            Some(child) => {
                self.size = child.layout(constraints);
                child.set_position(Point::ZERO);
                self.size
            }
            None => self.layout(constraints),
        }
    }

    fn size(&self) -> Size {
        self.size
    }

    fn gestures(&self) -> &[GestureSpec] {
        if self.enabled {
            core::slice::from_ref(&self.spec)
        } else {
            &[]
        }
    }

    fn handle_gesture(&mut self, gesture: &GestureInput) -> bool {
        if !self.enabled {
            return false;
        }
        if let GestureInput::Drag(event) = gesture {
            if !matches!(self.spec, GestureSpec::Drag(_)) {
                return false;
            }
            // One that was cancelled while it went on has ended here.
            if event.phase != GesturePhase::Started && self.running.is_none() {
                return false;
            }
            self.running = match event.phase {
                GesturePhase::Started | GesturePhase::Moved => Some(*event),
                GesturePhase::Ended | GesturePhase::Cancelled => None,
            };
        }
        (self.action)(*gesture);
        true
    }

    fn touch_drag_axis(&self, _local_point: Point) -> Option<TouchDragAxis> {
        match self.spec {
            GestureSpec::Drag(drag) if self.enabled => Some(drag.touch_axis()),
            _ => None,
        }
    }

    /// The press that can become a drag is used, so that what is around this
    /// view does not start one as well.
    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        self.enabled
            && phase != Phase::Capture
            && matches!(self.spec, GestureSpec::Drag(_))
            && matches!(
                event,
                Event::Mouse(MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    ..
                })
            )
    }

    fn event_needs_update(&self) -> bool {
        false
    }

    fn unmounted(&mut self) {
        self.cancel_after_update();
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
