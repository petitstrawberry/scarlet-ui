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
use crate::geometry::{Affine, EdgeInsets, Point, Size};
use crate::renderer::PaintContext;
use crate::view::{View, ViewExt};
use core::time::Duration;

use super::modal::{Follow, Presentation};
use super::reaction::{Face, Held, Swell};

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
    is_row: bool,
}

impl<V: View + Clone, T: Clone + 'static> DraggableView<V, T> {
    pub(crate) fn new(inner: V, payload: T) -> Self {
        Self {
            inner,
            payload,
            preview: None,
            on_drag: None,
            is_row: false,
        }
    }

    /// A row of a list. It shows nothing before it is lifted.
    pub(crate) fn row(mut self) -> Self {
        self.is_row = true;
        self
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
            |view| DraggableRenderObject {
                enabled: IsEnabled::current(),
                is_row: view.is_row,
                held: None,
                environment: environment::current(),
                item: |element| {
                    let element = element
                        .as_any()
                        .downcast_ref::<RenderElement<Self, DraggableRenderObject>>()?;
                    Some(Rc::new(element.view().clone()))
                },
                size: Size::ZERO,
            },
            |object, view| {
                object.enabled = IsEnabled::current();
                object.is_row = view.is_row;
                object.environment = environment::current();
                if !object.enabled && object.held.take().is_some() {
                    return UpdateResult::Updated;
                }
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
            None => Box::new(self.inner.clone().frame(size.width, size.height)),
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
    is_row: bool,
    /// How it answers to the press, which is nothing at rest.
    held: Option<Box<Held>>,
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

    pub(crate) fn is_row(&self) -> bool {
        self.is_row
    }

    /// The view is pressed. `face` is what it looks like, as [`face_of`] tells.
    pub(crate) fn press(&mut self, face: Option<Face>) {
        match &mut self.held {
            Some(held) => held.set(true),
            None => self.held = Some(Box::new(Held::new(face))),
        }
    }

    pub(crate) fn release(&mut self) {
        if let Some(held) = &mut self.held {
            held.set(false);
        }
        self.held.take_if(|held| held.is_over());
    }

    /// Hand the press over to the preview, or get it back from there.
    pub(crate) fn held_mut(&mut self) -> &mut Option<Box<Held>> {
        &mut self.held
    }

    fn swell(&self) -> Option<Swell> {
        self.held.as_ref().map(|held| held.swell())
    }
}

/// What fills the bounds of `element`, which can be described by any of the
/// views that are just as large.
pub(crate) fn face_of(element: &dyn Element) -> Option<Face> {
    let size = element.bounds().size;
    let mut clip = None;
    let mut current = element;
    while let [child] = current.children() {
        current = child.as_ref();
        let bounds = current.bounds();
        if bounds.origin != Point::ZERO || bounds.size != size {
            break;
        }
        let Some(object) = current.render_object() else {
            continue;
        };
        let _scope = current.environment().map(|environment| environment.enter());
        let mut ctx = PaintContext::new();
        object.paint(&mut ctx, Point::ZERO);
        let face = Face::of(ctx.commands(), size);
        clip = clip.or(object.clip_bounds(Point::ZERO).map(|(_, radius)| radius));
        if let Some(face) = face {
            return Some(Face {
                corner_radius: clip.unwrap_or(0.0).max(face.corner_radius),
                ..face
            });
        }
        if !ctx.is_empty() {
            break;
        }
    }
    clip.map(|corner_radius| Face {
        corner_radius,
        color: None,
    })
}

/// A preview, which looks held. It is told how by the drag.
#[derive(Clone)]
struct Swollen {
    inner: Box<dyn View>,
    swell: Swell,
}

impl View for Swollen {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| SwollenRenderObject {
                swell: view.swell.clone(),
                size: Size::ZERO,
            },
            |object, view| {
                if object.show(&view.swell) {
                    UpdateResult::Updated
                } else {
                    UpdateResult::NoChange
                }
            },
            |view| vec![view.inner.clone()],
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct SwollenRenderObject {
    swell: Swell,
    size: Size,
}

impl SwollenRenderObject {
    /// Returns whether that is news.
    pub(crate) fn show(&mut self, swell: &Swell) -> bool {
        let is_news = self.swell != *swell;
        if is_news {
            self.swell = swell.clone();
        }
        is_news
    }

    fn swell(&self) -> Option<Swell> {
        Some(self.swell.clone())
    }
}

/// The preview of a drag, for the window to show.
#[derive(Clone)]
pub(crate) struct DragPreview {
    /// Tells one drag of a view from the next.
    pub serial: u32,
    pub source: ElementId,
    /// A row of a list, lifted out of it.
    pub is_row: bool,
    pub item: Rc<dyn DragItem>,
    pub environment: Values,
    pub size: Size,
    pub follow: Follow,
    pub swell: Swell,
}

impl DragPreview {
    /// How it looks while the view is held. Only a copy of the view has the
    /// face that the light falls on.
    pub(crate) fn swell(item: &dyn DragItem, held: &Held) -> Swell {
        let swell = held.swell();
        if item.looks_like_source() {
            swell
        } else {
            swell.without_light()
        }
    }

    pub(crate) fn presentation(&self) -> Presentation {
        let _scope = self.environment.enter();
        let inner: Box<dyn View> = if self.is_row {
            // A lifted row stands on a surface of its own, so what is below
            // it does not show through, and its shadow lifts it.
            Box::new(
                super::Surface::new(
                    super::AnyView::from(self.item.preview(self.size)),
                    super::SurfaceRole::Structural,
                )
                .fill(crate::color::ColorPalette::current().surface())
                .elevation(super::ElevationRole::Raised),
            )
        } else {
            self.item.preview(self.size)
        };
        let preview = Swollen {
            inner,
            swell: self.swell.clone(),
        };
        let content: Box<dyn View> = if self.is_row {
            Box::new(preview)
        } else if self.item.looks_like_source() {
            Box::new(preview.opacity(PREVIEW_OPACITY))
        } else {
            Box::new(preview)
        };
        Presentation::dragged(content, self.environment.clone(), self.follow)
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
    ($object:ty $(, $more:item)*) => {
        impl RenderObject for $object {
            $($more)*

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

            fn as_any(&self) -> &dyn Any {
                self
            }

            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }
    };
}

/// The parts of a view that can swell. They only do something while it does.
macro_rules! swelling_render_object {
    ($object:ty $(, $more:item)*) => {
        transparent_render_object!(
            $object,
            fn update_needs_layout(&self) -> bool {
                false
            },
            fn update_needs_composite(&self) -> bool {
                true
            },
            fn presentation_affects_subtree_bounds(&self) -> bool {
                self.swell().is_some()
            },
            // Without a press this is an ordinary wrapper.
            fn has_opacity_scope(&self) -> bool {
                self.swell().is_some()
            },
            fn subtree_transform(&self) -> Option<Affine> {
                self.swell()?.transform(self.size)
            },
            fn paint_outsets(&self) -> EdgeInsets {
                (self.swell()).map_or(EdgeInsets::ZERO, |swell| swell.outsets(self.size))
            },
            fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) {
                if let Some(swell) = self.swell() {
                    swell.paint_light(ctx, origin, self.size);
                }
            }
            $(, $more)*
        );
    };
}

swelling_render_object!(
    DraggableRenderObject,
    fn has_visual_animation(&self) -> bool {
        self.held.as_ref().is_some_and(|held| held.is_moving())
    },
    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let changed = (self.held.as_mut()).is_some_and(|held| held.advance(elapsed));
        self.held.take_if(|held| held.is_over());
        changed
    },
    fn finish_visual_animation(&mut self) -> bool {
        let changed = self.held.as_mut().is_some_and(|held| held.finish());
        self.held.take_if(|held| held.is_over());
        changed
    }
);
swelling_render_object!(SwollenRenderObject);
transparent_render_object!(DropDestinationRenderObject);

#[cfg(test)]
#[path = "drag_drop_tests.rs"]
mod tests;
