//! Shapes that a view can be clipped to.

use crate::geometry::{Point, Rect};

/// A shape that fits itself into the bounds of a view, for
/// [`ViewExt::clip_shape`](crate::ViewExt::clip_shape).
///
/// Implement it for a small value that holds what the shape depends on:
///
/// ```
/// use scarlet_ui_core::drawing::Outline;
/// use scarlet_ui_core::prelude::*;
///
/// /// A round hole of a fixed size at the leading edge.
/// #[derive(Clone, PartialEq)]
/// struct Porthole(f32);
///
/// impl Shape for Porthole {
///     fn outline(&self, bounds: Rect) -> Outline {
///         let top = bounds.top() + (bounds.size.height - self.0) / 2.0;
///         let hole = Rect::from_xywh(bounds.left(), top, self.0, self.0);
///         Outline::rounded_rect(hole, self.0 / 2.0)
///     }
/// }
///
/// let view = Rectangle::new().frame(80.0, 40.0).clip_shape(Porthole(24.0));
/// ```
///
/// It is compared to find out whether anything has changed, and `outline` can
/// be called at any time, so it must give the same outline for the same bounds.
pub trait Shape: Clone + PartialEq + 'static {
    /// The outline of this shape in a view with these bounds.
    fn outline(&self, bounds: Rect) -> Outline;
}

/// The outline of a [`Shape`] at its place.
///
/// Only what every renderer can cut out exactly can be made. For now, that is a
/// rectangle whose four corners are alike.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    rect: Rect,
    radius: f32,
}

impl Outline {
    /// A rectangle with rounded corners, or with sharp ones for a radius of 0.
    ///
    /// The radius goes up to half of the shorter side; a larger one, also an
    /// infinite one, means that. A rectangle that is empty or not finite has
    /// nothing inside.
    pub fn rounded_rect(rect: Rect, radius: f32) -> Self {
        let sides = [rect.size.width, rect.size.height];
        let is_finite = [rect.left(), rect.top(), rect.right(), rect.bottom()]
            .iter()
            .all(|edge| edge.is_finite());
        if !is_finite || !sides.iter().all(|side| *side > 0.0) {
            return Self {
                rect: Rect::zero(),
                radius: 0.0,
            };
        }
        // Renderers limit it to what is left after they align the edges with
        // pixels, so it must not be limited to less than that here.
        let radius = radius.max(0.0).min(sides[0].max(sides[1]));
        Self { rect, radius }
    }

    /// The rectangle and the radius, moved by `origin`.
    pub(crate) fn at(&self, origin: Point) -> (Rect, f32) {
        let place = Point::new(origin.x + self.rect.origin.x, origin.y + self.rect.origin.y);
        (Rect::new(place, self.rect.size), self.radius)
    }

    pub(crate) fn contains(&self, point: Point) -> bool {
        if !self.rect.contains(point) {
            return false;
        }
        let half = (self.rect.size.width / 2.0, self.rect.size.height / 2.0);
        let radius = self.radius.min(half.0).min(half.1);
        // How far the point is into the square of a corner.
        let center = self.rect.center();
        let x = (point.x - center.x).abs() - (half.0 - radius);
        let y = (point.y - center.y).abs() - (half.1 - radius);
        radius <= 0.0 || x <= 0.0 || y <= 0.0 || x * x + y * y <= radius * radius
    }
}

/// The largest circle in the middle of a view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Circle;

impl Shape for Circle {
    fn outline(&self, bounds: Rect) -> Outline {
        let side = bounds.size.width.min(bounds.size.height);
        let square = Rect::from_xywh(
            bounds.left() + (bounds.size.width - side) / 2.0,
            bounds.top() + (bounds.size.height - side) / 2.0,
            side,
            side,
        );
        Outline::rounded_rect(square, f32::INFINITY)
    }
}

/// The whole view with its shorter sides as half circles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capsule;

impl Shape for Capsule {
    fn outline(&self, bounds: Rect) -> Outline {
        Outline::rounded_rect(bounds, f32::INFINITY)
    }
}

/// The whole view with rounded corners.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoundedRectangle {
    radius: f32,
}

impl RoundedRectangle {
    /// Corners with this radius, up to half of the shorter side. With 0 they are
    /// sharp.
    pub const fn new(radius: f32) -> Self {
        Self { radius }
    }

    pub(crate) fn radius(&self) -> f32 {
        self.radius
    }
}

impl Shape for RoundedRectangle {
    fn outline(&self, bounds: Rect) -> Outline {
        Outline::rounded_rect(bounds, self.radius)
    }
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;
