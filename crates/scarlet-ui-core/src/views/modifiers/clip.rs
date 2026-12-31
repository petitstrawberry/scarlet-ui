//! Clip View Modifier
//!
//! Clips child content to a shape.

use crate::element::LayoutConstraints;
use crate::element::{Element, ElementRenderObject, RenderElement};
use crate::geometry::{Point, Rect, Size};
use crate::shape::{Outline, RoundedRectangle, Shape};
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// A view of which only what is inside a shape is seen and can be hit.
#[derive(Clone)]
pub struct ClipShape<V: View, S: Shape> {
    inner: V,
    shape: S,
}

/// A view that is clipped to its bounds, with rounded corners if they have a
/// radius.
pub type Clip<V> = ClipShape<V, RoundedRectangle>;

impl<V: View> Clip<V> {
    /// Clip a view with this corner radius.
    pub fn new(inner: V, radius: f32) -> Self {
        Self::to_shape(inner, RoundedRectangle::new(radius))
    }

    /// The corner radius.
    pub fn radius(&self) -> f32 {
        self.shape.radius()
    }
}

impl<V: View, S: Shape> ClipShape<V, S> {
    pub(crate) fn to_shape(inner: V, shape: S) -> Self {
        Self { inner, shape }
    }
}

impl<V: View + Clone, S: Shape> View for ClipShape<V, S> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| ClipShapeRenderObject::of(view.shape.clone()),
            |render, view| {
                render.shape = view.shape.clone();
                if render.fit() {
                    crate::element::UpdateResult::Updated
                } else {
                    crate::element::UpdateResult::NoChange
                }
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.inner.listenables()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.shape == previous.shape && self.inner.is_unchanged_from(&previous.inner)
            })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Lays out one child in its place and clips it to a shape.
pub struct ClipShapeRenderObject<S: Shape> {
    shape: S,
    size: Size,
    // Of the shape at this size.
    outline: Outline,
}

/// What a [`Clip`] is on screen.
pub type ClipRenderObject = ClipShapeRenderObject<RoundedRectangle>;

impl ClipRenderObject {
    /// Clip to the bounds with this corner radius.
    pub fn new(radius: f32) -> Self {
        Self::of(RoundedRectangle::new(radius))
    }

    /// The corner radius.
    pub fn radius(&self) -> f32 {
        self.shape.radius()
    }
}

impl<S: Shape> ClipShapeRenderObject<S> {
    fn of(shape: S) -> Self {
        let outline = shape.outline(Rect::zero());
        Self {
            shape,
            size: Size::ZERO,
            outline,
        }
    }

    /// Returns whether the outline has changed.
    fn fit(&mut self) -> bool {
        let outline = self.shape.outline(Rect::new(Point::ZERO, self.size));
        let has_changed = self.outline != outline;
        self.outline = outline;
        has_changed
    }
}

impl<S: Shape> ElementRenderObject for ClipShapeRenderObject<S> {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn layout(&mut self, _constraints: LayoutConstraints) -> Size {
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
            None => Size::ZERO,
        };
        self.fit();
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point) && self.outline.contains(point)
    }

    /// The content cannot be hit where it is cut off either.
    fn accepts_point(&self, point: Point) -> bool {
        self.outline.contains(point)
    }

    fn clip_bounds(&self, origin: Point) -> Option<(Rect, f32)> {
        Some(self.outline.at(origin))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {
        // Modifier doesn't directly render - child handles its own rendering
    }
}
