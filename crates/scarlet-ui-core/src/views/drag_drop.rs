//! Views that can be dragged, and views that take what is dropped on them.
//!
//! Both are layout-transparent modifiers that only describe their part. The
//! event dispatcher runs the drag (see `event/drag.rs`), and the window shows
//! its preview above everything else.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use core::any::Any;

use crate::element::{
    Element, ElementId, LayoutConstraints, RenderElement, RenderObject, UpdateResult,
};
use crate::environment::{self, EnvironmentKey, IsEnabled, Values};
use crate::geometry::{Point, Size};
use crate::view::{View, ViewExt};

use super::modal::{Follow, Presentation};

/// The preview lets what is below shine through.
const PREVIEW_OPACITY: f32 = 0.85;

/// A view that can be dragged. Created with
/// [`ViewExt::draggable`](crate::ViewExt::draggable).
#[derive(Clone)]
pub struct DraggableView<V: View, T: Clone + 'static> {
    inner: V,
    payload: T,
    preview: Option<Rc<dyn Fn() -> Box<dyn View>>>,
    on_drag: Option<Rc<dyn Fn(bool)>>,
}

impl<V: View + Clone, T: Clone + 'static> DraggableView<V, T> {
    pub(crate) fn new(inner: V, payload: T) -> Self {
        Self {
            inner,
            payload,
            preview: None,
            on_drag: None,
        }
    }

    /// Show this centered on the pointer during the drag, instead of a
    /// translucent copy of the view.
    pub fn drag_preview<W: View + Clone>(mut self, preview: impl Fn() -> W + 'static) -> Self {
        self.preview = Some(Rc::new(move || Box::new(preview())));
        self
    }

    /// Called with `true` when a drag of this view begins and with `false` when
    /// it is over, whether it was dropped or not. In between, the view may be
    /// changed, moved or removed.
    pub fn on_drag(mut self, action: impl Fn(bool) + 'static) -> Self {
        self.on_drag = Some(Rc::new(action));
        self
    }
}

impl<V: View + Clone, T: Clone + 'static> View for DraggableView<V, T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |_| DraggableRenderObject {
                enabled: IsEnabled::current(),
                environment: environment::current(),
                item: |element| {
                    let element = element
                        .as_any()
                        .downcast_ref::<RenderElement<Self, DraggableRenderObject>>()?;
                    Some(Rc::new(element.view().clone()))
                },
                size: Size::ZERO,
            },
            |object, _| {
                object.enabled = IsEnabled::current();
                object.environment = environment::current();
                UpdateResult::NoChange
            },
            |view| vec![Box::new(view.inner.clone())],
        ))
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What is being dragged, whatever its type.
pub(crate) trait DragItem {
    fn payload(&self) -> &dyn Any;
    /// The preview, and whether it stands for the view that was grabbed.
    fn preview(&self, size: Size) -> Box<dyn View>;
    fn looks_like_source(&self) -> bool;
    fn set_active(&self, active: bool);
}

impl<V: View + Clone, T: Clone + 'static> DragItem for DraggableView<V, T> {
    fn payload(&self) -> &dyn Any {
        &self.payload
    }

    fn preview(&self, size: Size) -> Box<dyn View> {
        match &self.preview {
            Some(preview) => preview(),
            None => Box::new(
                self.inner
                    .clone()
                    .frame(size.width, size.height)
                    .opacity(PREVIEW_OPACITY),
            ),
        }
    }

    fn looks_like_source(&self) -> bool {
        self.preview.is_none()
    }

    fn set_active(&self, active: bool) {
        if let Some(action) = &self.on_drag {
            action(active);
        }
    }
}

/// Files that another application drags over the window, and also shows.
pub(crate) struct ForeignFiles(pub crate::file_drop::DroppedFiles);

impl DragItem for ForeignFiles {
    fn payload(&self) -> &dyn Any {
        &self.0
    }

    fn preview(&self, _: Size) -> Box<dyn View> {
        Box::new(crate::views::Spacer::new())
    }

    fn looks_like_source(&self) -> bool {
        false
    }

    fn set_active(&self, _: bool) {}
}

/// The element of a [`DraggableView`]. It holds no copy of the view, which
/// matters only once a drag begins.
pub(crate) struct DraggableRenderObject {
    enabled: bool,
    environment: Values,
    item: fn(&dyn Element) -> Option<Rc<dyn DragItem>>,
    size: Size,
}

impl DraggableRenderObject {
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The item of `element`, which this belongs to.
    pub(crate) fn item(&self, element: &dyn Element) -> Option<Rc<dyn DragItem>> {
        (self.item)(element)
    }

    pub(crate) fn environment(&self) -> Values {
        self.environment.clone().for_presentation()
    }
}

/// The preview of a drag, for the window to show.
#[derive(Clone)]
pub(crate) struct DragPreview {
    /// Tells one drag of a view from the next.
    pub serial: u32,
    pub source: ElementId,
    pub item: Rc<dyn DragItem>,
    pub environment: Values,
    pub size: Size,
    pub follow: Follow,
}

impl DragPreview {
    pub(crate) fn presentation(&self) -> Presentation {
        let _scope = self.environment.enter();
        Presentation::dragged(
            self.item.preview(self.size),
            self.environment.clone(),
            self.follow,
        )
    }
}

/// What a destination does with drags of its type.
struct Handlers<T> {
    accepts: Option<Rc<dyn Fn(&T) -> bool>>,
    on_enter: Option<Rc<dyn Fn(&T)>>,
    on_targeted: Option<Rc<dyn Fn(bool)>>,
    on_drop: Rc<dyn Fn(T, Point)>,
}

impl<T> Clone for Handlers<T> {
    fn clone(&self) -> Self {
        Self {
            accepts: self.accepts.clone(),
            on_enter: self.on_enter.clone(),
            on_targeted: self.on_targeted.clone(),
            on_drop: self.on_drop.clone(),
        }
    }
}

/// A view that takes what is dropped on it. Created with
/// [`ViewExt::drop_destination`](crate::ViewExt::drop_destination).
#[derive(Clone)]
pub struct DropDestinationView<V: View, T: Clone + 'static> {
    inner: V,
    handlers: Handlers<T>,
}

impl<V: View + Clone, T: Clone + 'static> DropDestinationView<V, T> {
    pub(crate) fn new(inner: V, on_drop: impl Fn(T, Point) + 'static) -> Self {
        Self {
            inner,
            handlers: Handlers {
                accepts: None,
                on_enter: None,
                on_targeted: None,
                on_drop: Rc::new(on_drop),
            },
        }
    }

    /// Take only some of the values. Another destination around this one can
    /// take the others.
    pub fn accepts(mut self, accepts: impl Fn(&T) -> bool + 'static) -> Self {
        self.handlers.accepts = Some(Rc::new(accepts));
        self
    }

    /// Called with `true` when a drag that would be dropped here comes over
    /// this view, and with `false` when it leaves, ends or is dropped. Use it
    /// to highlight the view.
    pub fn on_targeted(mut self, action: impl Fn(bool) + 'static) -> Self {
        self.handlers.on_targeted = Some(Rc::new(action));
        self
    }

    /// Called once each time such a drag comes over this view, for example to
    /// make room by moving the dragged item here already.
    pub fn on_enter(mut self, action: impl Fn(&T) + 'static) -> Self {
        self.handlers.on_enter = Some(Rc::new(action));
        self
    }
}

impl<V: View + Clone, T: Clone + 'static> View for DropDestinationView<V, T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |_| DropDestinationRenderObject {
                enabled: IsEnabled::current(),
                destination: |element| {
                    let element = element
                        .as_any()
                        .downcast_ref::<RenderElement<Self, DropDestinationRenderObject>>()?;
                    Some(Rc::new(element.view().handlers.clone()))
                },
                size: Size::ZERO,
            },
            |object, _| {
                object.enabled = IsEnabled::current();
                UpdateResult::NoChange
            },
            |view| vec![Box::new(view.inner.clone())],
        ))
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A destination, whatever type it takes.
pub(crate) trait Destination {
    fn accepts(&self, payload: &dyn Any) -> bool;
    fn enter(&self, payload: &dyn Any);
    fn set_targeted(&self, targeted: bool);
    fn take(&self, payload: &dyn Any, at: Point);
}

impl<T: Clone + 'static> Destination for Handlers<T> {
    fn accepts(&self, payload: &dyn Any) -> bool {
        payload
            .downcast_ref::<T>()
            .is_some_and(|payload| self.accepts.as_ref().is_none_or(|accepts| accepts(payload)))
    }

    fn enter(&self, payload: &dyn Any) {
        if let Some(action) = &self.on_enter
            && let Some(payload) = payload.downcast_ref()
        {
            action(payload);
        }
    }

    fn set_targeted(&self, targeted: bool) {
        if let Some(action) = &self.on_targeted {
            action(targeted);
        }
    }

    fn take(&self, payload: &dyn Any, at: Point) {
        if let Some(payload) = payload.downcast_ref::<T>() {
            (self.on_drop)(payload.clone(), at);
        }
    }
}

pub(crate) struct DropDestinationRenderObject {
    enabled: bool,
    destination: fn(&dyn Element) -> Option<Rc<dyn Destination>>,
    size: Size,
}

impl DropDestinationRenderObject {
    /// What `element`, which this belongs to, does with drags.
    pub(crate) fn destination(&self, element: &dyn Element) -> Option<Rc<dyn Destination>> {
        self.enabled.then(|| (self.destination)(element)).flatten()
    }
}

macro_rules! transparent_render_object {
    ($object:ty) => {
        impl RenderObject for $object {
            fn forwards_transitions(&self) -> bool {
                true
            }

            fn owns_view_state(&self) -> bool {
                true
            }

            fn layout(&mut self, _: LayoutConstraints) -> Size {
                self.size
            }

            fn layout_with_children(
                &mut self,
                constraints: LayoutConstraints,
                children: &mut [Box<dyn Element>],
            ) -> Size {
                self.size = children
                    .first_mut()
                    .map_or(Size::ZERO, |child| child.layout(constraints));
                self.size
            }

            fn size(&self) -> Size {
                self.size
            }

            // Also between what is inside.
            fn hit_test(&self, point: Point) -> bool {
                crate::geometry::Rect::new(Point::ZERO, self.size).contains(point)
            }

            fn render(&mut self) {}

            fn as_any(&self) -> &dyn Any {
                self
            }

            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }
    };
}

transparent_render_object!(DraggableRenderObject);
transparent_render_object!(DropDestinationRenderObject);

#[cfg(test)]
#[path = "drag_drop_tests.rs"]
mod tests;
