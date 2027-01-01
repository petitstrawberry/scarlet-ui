//! Drawing shapes, lines, text and images.
//!
//! What gives an application something to draw on hands it a [`PaintContext`].
//! This module and the methods of the context that draw belong to the
//! application API and stay compatible. What was recorded, and how a renderer
//! reads it, is in [`backend`](crate::backend).
//!
//! ```
//! use scarlet_ui_core::drawing::{PaintContext, Path};
//! use scarlet_ui_core::{Color, Point, Rect};
//!
//! /// A bar with a mark above its middle.
//! fn draw(ctx: &mut PaintContext<'_>) {
//!     let bar = Rect::from_xywh(0.0, 8.0, 60.0, 4.0);
//!     ctx.fill_rounded_rect(bar, 2.0, Color::BLUE);
//!     let mark = Path::triangle(
//!         Point::new(26.0, 0.0),
//!         Point::new(34.0, 0.0),
//!         Point::new(30.0, 6.0),
//!     );
//!     ctx.fill_path(mark, Color::RED);
//! }
//! # let mut ctx = PaintContext::new();
//! # draw(&mut ctx);
//! # assert!(!ctx.is_empty());
//! ```

use crate::geometry::{Point, Rect};
use alloc::vec::Vec;

#[doc(inline)]
pub use crate::renderer::PaintContext;
#[doc(inline)]
pub use crate::shape::Outline;

/// An outline to [fill](PaintContext::fill_path) or to
/// [stroke](PaintContext::stroke_path).
///
/// It is one of the shapes below, or the points of a polygon or a line. The
/// methods that draw take points as they are:
///
/// ```
/// use scarlet_ui_core::drawing::{PaintContext, Path};
/// use scarlet_ui_core::{Color, Point};
///
/// # let mut ctx = PaintContext::new();
/// let arrow = [
///     Point::new(0.0, 0.0),
///     Point::new(8.0, 4.0),
///     Point::new(0.0, 8.0),
/// ];
/// ctx.stroke_line(arrow, 1.5, Color::BLACK);
/// ctx.fill_path(arrow, Color::RED);
///
/// let dot = Path::circle(Point::new(20.0, 4.0), 4.0);
/// ctx.fill_path(dot, Color::RED);
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    points: Vec<Point>,
}

impl Path {
    /// The edge of a rectangle.
    pub fn rect(rect: Rect) -> Self {
        Self::from([
            Point::new(rect.left(), rect.top()),
            Point::new(rect.right(), rect.top()),
            Point::new(rect.right(), rect.bottom()),
            Point::new(rect.left(), rect.bottom()),
        ])
    }

    /// The edge of a rectangle with round corners. A radius that is too large
    /// for the rectangle is reduced to what fits.
    pub fn rounded_rect(rect: Rect, corner_radius: f32) -> Self {
        let r = corner_radius
            .max(0.0)
            .min(rect.size.width / 2.0)
            .min(rect.size.height / 2.0);
        let corner_segments = (libm::ceilf(r * 0.75) as usize).clamp(8, 32);
        let (x0, y0, x1, y1) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        let mut points = Vec::with_capacity(4 * (corner_segments + 1));
        let corners = [
            (x1 - r, y1 - r, 0.0),
            (x0 + r, y1 - r, core::f32::consts::FRAC_PI_2),
            (x0 + r, y0 + r, core::f32::consts::PI),
            (x1 - r, y0 + r, 3.0 * core::f32::consts::FRAC_PI_2),
        ];
        for (cx, cy, start_angle) in corners {
            for i in 0..=corner_segments {
                let t = start_angle
                    + core::f32::consts::FRAC_PI_2 * (i as f32) / (corner_segments as f32);
                points.push(Point::new(cx + r * libm::cosf(t), cy + r * libm::sinf(t)));
            }
        }
        Self { points }
    }

    /// A circle.
    pub fn circle(center: Point, radius: f32) -> Self {
        const SEGMENTS: usize = 48;
        (0..SEGMENTS)
            .map(|i| {
                let angle = 2.0 * core::f32::consts::PI * (i as f32) / (SEGMENTS as f32);
                Point::new(
                    center.x + radius * libm::cosf(angle),
                    center.y + radius * libm::sinf(angle),
                )
            })
            .collect()
    }

    /// The edge of a triangle.
    pub fn triangle(a: Point, b: Point, c: Point) -> Self {
        Self::from([a, b, c])
    }

    /// The points that renderers get.
    pub(crate) fn into_points(self) -> Vec<Point> {
        self.points
    }
}

impl From<Vec<Point>> for Path {
    fn from(points: Vec<Point>) -> Self {
        Self { points }
    }
}

impl From<&[Point]> for Path {
    fn from(points: &[Point]) -> Self {
        Self::from(points.to_vec())
    }
}

impl<const N: usize> From<[Point; N]> for Path {
    fn from(points: [Point; N]) -> Self {
        Self::from(Vec::from(points))
    }
}

impl FromIterator<Point> for Path {
    fn from_iter<I: IntoIterator<Item = Point>>(points: I) -> Self {
        Self {
            points: points.into_iter().collect(),
        }
    }
}
