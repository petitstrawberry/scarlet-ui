//! Coordinates of elements below transformed ancestors.

use super::Element;
use crate::geometry::{Affine, Point, Rect, Size};
use crate::renderer::snap_edge;

pub(crate) fn subtree_transform(element: &dyn Element) -> Option<Affine> {
    element
        .render_object()
        .and_then(|object| object.subtree_transform())
}

/// A point from the element's parent, in the space that positions its children.
/// Without an inverse there is nothing to hit, and the result is not a number,
/// which no region contains.
pub(crate) fn point_for_children(element: &dyn Element, point: Point) -> Point {
    let position = element.position();
    let local = Point::new(point.x - position.x, point.y - position.y);
    match subtree_transform(element) {
        None => local,
        Some(transform) => transform
            .inverse()
            .map_or(Point::new(f32::NAN, f32::NAN), |inverse| {
                inverse.apply(local)
            }),
    }
}

/// Whether a point from the element's parent is on the element itself. One that
/// takes no part in the layout, such as an optional view without content, still
/// has the size it was last given.
/// The range outside of which `point` hits no child nor anything below one.
/// `point` is what [`point_for_children`] gives.
pub(crate) fn children_at(element: &dyn Element, point: Point) -> core::ops::Range<usize> {
    if element.keeps_hits_inside() {
        element.children_near(Rect::new(point, Size::ZERO))
    } else {
        0..element.children().len()
    }
}

pub(crate) fn is_hit(element: &dyn Element, point: Point) -> bool {
    element.occupies_layout() && element.hit_test(point)
}

/// Where an element is. `origin` sums the positions of its ancestors as if none
/// were transformed, and `outer` maps that flat space to the window.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Space {
    pub origin: Point,
    pub outer: Option<Affine>,
    /// Pixels per point if parts of the window are drawn from kept pictures.
    pictures: Option<f32>,
    /// How far such a picture is drawn before its place, to be on whole pixels.
    shift: Point,
}

impl Space {
    pub const WINDOW: Self = Self {
        origin: Point::ZERO,
        outer: None,
        pictures: None,
        shift: Point::ZERO,
    };

    /// The window, if repaint boundaries are drawn from kept pictures.
    pub fn of_pictures(scale_milli: u32) -> Self {
        Self {
            pictures: Some(scale_milli.max(1) as f32 / 1000.0),
            ..Self::WINDOW
        }
    }

    /// The space of `element`, when `self` is the space around it.
    pub fn enter(self, element: &dyn Element) -> Self {
        let position = element.position();
        let origin = Point::new(self.origin.x + position.x, self.origin.y + position.y);
        let mut shift = self.shift;
        if let Some(scale) = self.pictures
            && (element.render_object())
                .is_some_and(|object| object.repaint_boundary_size().is_some())
        {
            let before = |value: f32| {
                let pixel = snap_edge(value * scale);
                (pixel - libm::floorf(pixel)) / scale
            };
            shift = Point::new(before(origin.x), before(origin.y));
        }
        Self {
            origin,
            shift,
            ..self
        }
    }

    /// The space around the children of `element`, when `self` is its own.
    pub fn children_of(self, element: &dyn Element) -> Self {
        let Some(transform) = subtree_transform(element) else {
            return self;
        };
        let transform = transform.around(self.origin);
        Self {
            outer: Some(match self.outer {
                Some(outer) => outer.then_inner(transform),
                None => transform,
            }),
            ..self
        }
    }

    /// Window bounds of a rectangle given in the flat space.
    pub fn to_window(self, rect: Rect) -> Rect {
        self.outer.map_or(rect, |outer| outer.map_rect(rect))
    }

    /// Window bounds of a rectangle in the coordinates of the element itself.
    pub fn rect_to_window(self, rect: Rect) -> Rect {
        let origin = Point::new(self.origin.x + rect.left(), self.origin.y + rect.top());
        self.to_window(Rect::new(origin, rect.size))
    }

    /// Window bounds of paint given in the flat space.
    pub fn paint_to_window(self, rect: Rect) -> Rect {
        let rect = Rect::from_xywh(
            rect.left() - self.shift.x,
            rect.top() - self.shift.y,
            rect.size.width + self.shift.x,
            rect.size.height + self.shift.y,
        );
        self.outer.map_or(rect, |outer| outer.map_paint(rect))
    }

    /// A window point in the flat space.
    pub fn flat_point(self, point: Point) -> Point {
        self.outer
            .and_then(|outer| outer.inverse())
            .map_or(point, |inverse| inverse.apply(point))
    }

    /// Bounds of a window rectangle in the element's own coordinates.
    pub fn local_rect(self, rect: Rect) -> Rect {
        let rect = self
            .outer
            .and_then(|outer| outer.inverse())
            .map_or(rect, |inverse| inverse.map_rect(rect));
        Rect::new(
            Point::new(rect.left() - self.origin.x, rect.top() - self.origin.y),
            rect.size,
        )
    }
}
