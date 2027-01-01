//! Geometry primitives for ScarletUI
//!
//! Provides basic types for 2D geometry operations.

use core::ops::{Add, AddAssign, Sub};
use libm;

/// 2D size with width and height
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    /// Check if size is infinite in any dimension
    pub fn is_infinite(&self) -> bool {
        self.width.is_infinite() || self.height.is_infinite()
    }

    /// Check if size is zero
    pub fn is_zero(&self) -> bool {
        self.width == 0.0 && self.height == 0.0
    }

    /// Constrain this size within bounds
    ///
    /// A minimum above the maximum wins.
    pub fn constrain(&self, min: Size, max: Size) -> Size {
        // `clamp` panics if the bounds contradict each other.
        Size {
            width: self.width.min(max.width).max(min.width),
            height: self.height.min(max.height).max(min.height),
        }
    }
}

/// Geometry available after a view has been laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryProxy {
    size: Size,
    safe_area_insets: EdgeInsets,
}

impl GeometryProxy {
    pub(crate) const fn with_safe_area(size: Size, safe_area_insets: EdgeInsets) -> Self {
        Self {
            size,
            safe_area_insets,
        }
    }

    /// Unconsumed safe-area reservations inherited by this layout scope.
    /// Ancestors such as Window, SafeArea and ScrollView remove handled edges.
    /// These are logical layout insets, not a measurement of the view's distance
    /// from a physical screen edge.
    pub const fn safe_area_insets(self) -> EdgeInsets {
        self.safe_area_insets
    }

    /// Return the view's laid-out size in logical units.
    pub const fn size(self) -> Size {
        self.size
    }
}

/// 2D point with x and y coordinates
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Calculate distance to another point
    pub fn distance_to(&self, other: Point) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        libm::sqrtf(dx * dx + dy * dy)
    }

    /// Translate point by offset
    pub fn translate(&self, offset: Offset) -> Point {
        Point {
            x: self.x + offset.dx,
            y: self.y + offset.dy,
        }
    }
}

impl Add<Offset> for Point {
    type Output = Point;

    fn add(self, offset: Offset) -> Point {
        self.translate(offset)
    }
}

impl AddAssign<Offset> for Point {
    fn add_assign(&mut self, offset: Offset) {
        self.x += offset.dx;
        self.y += offset.dy;
    }
}

/// 2D offset with dx and dy components
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Offset {
    pub dx: f32,
    pub dy: f32,
}

impl Offset {
    pub const ZERO: Self = Self { dx: 0.0, dy: 0.0 };

    pub const fn new(dx: f32, dy: f32) -> Self {
        Self { dx, dy }
    }

    pub fn from_size(size: Size) -> Self {
        Offset {
            dx: size.width,
            dy: size.height,
        }
    }
}

impl Add for Offset {
    type Output = Offset;

    fn add(self, other: Offset) -> Offset {
        Offset {
            dx: self.dx + other.dx,
            dy: self.dy + other.dy,
        }
    }
}

impl Sub for Offset {
    type Output = Offset;

    fn sub(self, other: Offset) -> Offset {
        Offset {
            dx: self.dx - other.dx,
            dy: self.dy - other.dy,
        }
    }
}

/// 2D rectangle with origin and size
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    /// Create a zero-sized rect at origin
    pub const fn zero() -> Self {
        Self {
            origin: Point::ZERO,
            size: Size::ZERO,
        }
    }

    pub const fn new(origin: Point, size: Size) -> Self {
        Self { origin, size }
    }

    /// Create rect from x, y, width, height
    pub const fn from_xywh(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            origin: Point { x, y },
            size: Size { width, height },
        }
    }

    /// Create rect from origin point and size
    pub fn from_point_size(point: Point, size: Size) -> Self {
        Self {
            origin: point,
            size,
        }
    }

    /// Get the left edge
    pub fn left(&self) -> f32 {
        self.origin.x
    }

    /// Get the right edge
    pub fn right(&self) -> f32 {
        self.origin.x + self.size.width
    }

    /// Get the top edge
    pub fn top(&self) -> f32 {
        self.origin.y
    }

    /// Get the bottom edge
    pub fn bottom(&self) -> f32 {
        self.origin.y + self.size.height
    }

    /// Get the width
    pub fn width(&self) -> f32 {
        self.size.width
    }

    /// Get the height
    pub fn height(&self) -> f32 {
        self.size.height
    }

    /// Check if rect contains a point
    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.left()
            && point.x < self.right()
            && point.y >= self.top()
            && point.y < self.bottom()
    }

    /// Whether nothing of another rect is outside of this one.
    pub(crate) fn encloses(&self, other: &Rect) -> bool {
        other.left() >= self.left()
            && other.right() <= self.right()
            && other.top() >= self.top()
            && other.bottom() <= self.bottom()
    }

    /// Check if rect overlaps with another
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.left() < other.right()
            && self.right() > other.left()
            && self.top() < other.bottom()
            && self.bottom() > other.top()
    }

    /// Inset rect by insets on all sides
    pub fn inset(&self, insets: EdgeInsets) -> Rect {
        Rect {
            origin: Point {
                x: self.origin.x + insets.left,
                y: self.origin.y + insets.top,
            },
            size: Size {
                width: self.size.width - insets.left - insets.right,
                height: self.size.height - insets.top - insets.bottom,
            },
        }
    }

    /// Get the center point of the rect
    pub fn center(&self) -> Point {
        Point {
            x: self.origin.x + self.size.width / 2.0,
            y: self.origin.y + self.size.height / 2.0,
        }
    }
}

/// Insets for padding/border on each side
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct EdgeInsets {
    pub top: f32,
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
}

/// Edges of a platform safe area handled by a layout container.
/// Combine edges with `|`. Already-constrained platform surfaces report zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SafeAreaEdges(u8);

impl SafeAreaEdges {
    pub const NONE: Self = Self(0);
    pub const LEFT: Self = Self(1);
    pub const TOP: Self = Self(2);
    pub const RIGHT: Self = Self(4);
    pub const BOTTOM: Self = Self(8);
    pub const HORIZONTAL: Self = Self(5);
    pub const VERTICAL: Self = Self(10);
    pub const ALL: Self = Self(15);

    /// Select the reservations on these edges.
    pub fn select(self, insets: EdgeInsets) -> EdgeInsets {
        EdgeInsets::new(
            if self.0 & 1 != 0 { insets.left } else { 0.0 },
            if self.0 & 2 != 0 { insets.top } else { 0.0 },
            if self.0 & 4 != 0 { insets.right } else { 0.0 },
            if self.0 & 8 != 0 { insets.bottom } else { 0.0 },
        )
    }

    /// Reservations left for descendants after this container handles its edges.
    pub fn remaining(self, insets: EdgeInsets) -> EdgeInsets {
        Self(self.0 ^ Self::ALL.0).select(insets)
    }
}

impl core::ops::BitOr for SafeAreaEdges {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

pub(crate) fn normalized_safe_area_insets(insets: EdgeInsets) -> EdgeInsets {
    let edge = |value: f32| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    EdgeInsets::new(
        edge(insets.left),
        edge(insets.top),
        edge(insets.right),
        edge(insets.bottom),
    )
}

pub(crate) fn safe_area_rect(size: Size, insets: EdgeInsets) -> Rect {
    let insets = normalized_safe_area_insets(insets);
    let width = size.width.max(0.0);
    let height = size.height.max(0.0);
    let left = insets.left.min(width);
    let top = insets.top.min(height);
    Rect::from_xywh(
        left,
        top,
        (width - left - insets.right).max(0.0),
        (height - top - insets.bottom).max(0.0),
    )
}

impl EdgeInsets {
    pub const ZERO: Self = Self {
        top: 0.0,
        left: 0.0,
        bottom: 0.0,
        right: 0.0,
    };

    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            top,
            left,
            bottom,
            right,
        }
    }

    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            left: value,
            bottom: value,
            right: value,
        }
    }

    pub const fn symmetric(vertical: f32, horizontal: f32) -> Self {
        Self {
            top: vertical,
            left: horizontal,
            bottom: vertical,
            right: horizontal,
        }
    }

    pub const fn only_top(value: f32) -> Self {
        Self {
            top: value,
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
        }
    }

    pub const fn only_left(value: f32) -> Self {
        Self {
            top: 0.0,
            left: value,
            bottom: 0.0,
            right: 0.0,
        }
    }

    pub const fn only_right(value: f32) -> Self {
        Self {
            top: 0.0,
            left: 0.0,
            bottom: 0.0,
            right: value,
        }
    }

    pub const fn only_bottom(value: f32) -> Self {
        Self {
            top: 0.0,
            left: 0.0,
            bottom: value,
            right: 0.0,
        }
    }

    pub const fn horizontal(value: f32) -> Self {
        Self {
            top: 0.0,
            left: value,
            bottom: 0.0,
            right: value,
        }
    }

    pub const fn vertical(value: f32) -> Self {
        Self {
            top: value,
            left: 0.0,
            bottom: value,
            right: 0.0,
        }
    }
}

/// A 2D affine map: `x' = xx*x + xy*y + dx` and `y' = yx*x + yy*y + dy`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub xx: f32,
    pub xy: f32,
    pub yx: f32,
    pub yy: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Affine {
    pub const IDENTITY: Self = Self {
        xx: 1.0,
        xy: 0.0,
        yx: 0.0,
        yy: 1.0,
        dx: 0.0,
        dy: 0.0,
    };

    /// Scale, then rotate clockwise by `degrees`, both around `anchor`.
    pub fn scale_rotate(scale_x: f32, scale_y: f32, degrees: f32, anchor: Point) -> Self {
        // Reduce first, so quarter turns and long spins stay exact.
        let degrees = libm::fmodf(degrees, 360.0);
        let (sin, cos) = match degrees {
            0.0 => (0.0, 1.0),
            90.0 | -270.0 => (1.0, 0.0),
            180.0 | -180.0 => (0.0, -1.0),
            270.0 | -90.0 => (-1.0, 0.0),
            _ => {
                let radians = degrees.to_radians();
                (libm::sinf(radians), libm::cosf(radians))
            }
        };
        Self {
            xx: cos * scale_x,
            xy: -sin * scale_y,
            yx: sin * scale_x,
            yy: cos * scale_y,
            dx: 0.0,
            dy: 0.0,
        }
        .around(anchor)
    }

    /// The same map with `origin` as the origin of both coordinate spaces.
    pub fn around(self, origin: Point) -> Self {
        let moved = self.apply(Point::new(-origin.x, -origin.y));
        Self {
            dx: moved.x + origin.x,
            dy: moved.y + origin.y,
            ..self
        }
    }

    /// This map followed by a move of its result to `origin`.
    pub fn placed_at(self, origin: Point) -> Self {
        Self {
            dx: self.dx + origin.x,
            dy: self.dy + origin.y,
            ..self
        }
    }

    /// Apply `inner` first, then `self`.
    pub fn then_inner(self, inner: Self) -> Self {
        let origin = self.apply(Point::new(inner.dx, inner.dy));
        Self {
            xx: self.xx * inner.xx + self.xy * inner.yx,
            xy: self.xx * inner.xy + self.xy * inner.yy,
            yx: self.yx * inner.xx + self.yy * inner.yx,
            yy: self.yx * inner.xy + self.yy * inner.yy,
            dx: origin.x,
            dy: origin.y,
        }
    }

    pub fn apply(self, point: Point) -> Point {
        Point::new(
            self.xx * point.x + self.xy * point.y + self.dx,
            self.yx * point.x + self.yy * point.y + self.dy,
        )
    }

    /// The bounding box of a mapped rectangle.
    pub fn map_rect(self, rect: Rect) -> Rect {
        let corners = [
            Point::new(rect.left(), rect.top()),
            Point::new(rect.right(), rect.top()),
            Point::new(rect.right(), rect.bottom()),
            Point::new(rect.left(), rect.bottom()),
        ]
        .map(|corner| self.apply(corner));
        let fold = |pick: fn(Point) -> f32, join: fn(f32, f32) -> f32| {
            corners[1..]
                .iter()
                .fold(pick(corners[0]), |value, corner| join(value, pick(*corner)))
        };
        let (left, top) = (fold(|p| p.x, f32::min), fold(|p| p.y, f32::min));
        Rect::from_xywh(
            left,
            top,
            fold(|p| p.x, f32::max) - left,
            fold(|p| p.y, f32::max) - top,
        )
    }

    /// Bounds of mapped paint, including the pixels that filtering blends into.
    pub(crate) fn map_paint(self, rect: Rect) -> Rect {
        let mapped = self.map_rect(rect);
        Rect::from_xywh(
            mapped.left() - 2.0,
            mapped.top() - 2.0,
            mapped.size.width + 4.0,
            mapped.size.height + 4.0,
        )
    }

    pub(crate) fn unless_identity(self) -> Option<Self> {
        let linear = |map: Self| [map.xx, map.xy, map.yx, map.yy];
        (linear(self) != linear(Self::IDENTITY)).then_some(self)
    }

    fn determinant(self) -> f32 {
        self.xx * self.yy - self.xy * self.yx
    }

    /// The reverse map, or `None` when the image has no area or is not finite.
    pub fn inverse(self) -> Option<Self> {
        let determinant = self.determinant();
        let reciprocal = 1.0 / determinant;
        if !reciprocal.is_finite() || !self.dx.is_finite() || !self.dy.is_finite() {
            return None;
        }
        let mut inverse = Self {
            xx: self.yy * reciprocal,
            xy: -self.xy * reciprocal,
            yx: -self.yx * reciprocal,
            yy: self.xx * reciprocal,
            dx: 0.0,
            dy: 0.0,
        };
        let origin = inverse.apply(Point::new(self.dx, self.dy));
        (inverse.dx, inverse.dy) = (-origin.x, -origin.y);
        Some(inverse)
    }

    /// Whether upright rectangles stay upright, without mirroring.
    pub fn is_upright(self) -> bool {
        self.xy == 0.0 && self.yx == 0.0 && self.xx > 0.0 && self.yy > 0.0
    }

    /// Average linear enlargement.
    pub fn mean_scale(self) -> f32 {
        libm::sqrtf(self.determinant().abs())
    }

    /// Extra resolution at which to rasterize text and icons before mapping
    /// them. It moves in powers of two, so an animated scale reuses glyphs
    /// instead of rasterizing every intermediate size.
    #[doc(hidden)]
    pub fn raster_factor(self) -> u32 {
        let scale = libm::hypotf(self.xx, self.yx).max(libm::hypotf(self.xy, self.yy));
        match scale {
            s if s <= 1.25 => 1,
            s if s <= 2.0 => 2,
            s if s <= 4.0 => 4,
            _ => 8,
        }
    }
}

/// Alignment for positioning children in containers
///
/// Leading is the side where a line of text starts, and trailing the other one:
/// left and right for languages that are written from left to right.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub enum Alignment {
    #[default]
    Center,
    Leading,
    Trailing,
    Top,
    Bottom,
    TopLeading,
    TopTrailing,
    BottomLeading,
    BottomTrailing,
}

impl Alignment {
    /// Apply alignment to position a child in a parent
    pub fn apply(&self, parent_size: Size, child_size: Size) -> Point {
        match self {
            Alignment::Center => Point {
                x: (parent_size.width - child_size.width) / 2.0,
                y: (parent_size.height - child_size.height) / 2.0,
            },
            Alignment::Leading => Point {
                x: 0.0,
                y: (parent_size.height - child_size.height) / 2.0,
            },
            Alignment::Trailing => Point {
                x: parent_size.width - child_size.width,
                y: (parent_size.height - child_size.height) / 2.0,
            },
            Alignment::Top => Point {
                x: (parent_size.width - child_size.width) / 2.0,
                y: 0.0,
            },
            Alignment::Bottom => Point {
                x: (parent_size.width - child_size.width) / 2.0,
                y: parent_size.height - child_size.height,
            },
            Alignment::TopLeading => Point::ZERO,
            Alignment::TopTrailing => Point {
                x: parent_size.width - child_size.width,
                y: 0.0,
            },
            Alignment::BottomLeading => Point {
                x: 0.0,
                y: parent_size.height - child_size.height,
            },
            Alignment::BottomTrailing => Point {
                x: parent_size.width - child_size.width,
                y: parent_size.height - child_size.height,
            },
        }
    }

    /// The aligned point of a unit square, from 0 at the leading and top edges
    /// to 1 at the trailing and bottom edges.
    pub(crate) fn unit_point(&self) -> Point {
        self.apply(Size::new(1.0, 1.0), Size::ZERO)
    }

    /// Apply alignment for horizontal axis (for VStack cross-axis)
    pub fn align_x(&self, parent_width: f32, child_width: f32) -> f32 {
        match self {
            Alignment::Leading | Alignment::TopLeading | Alignment::BottomLeading => 0.0,
            Alignment::Trailing | Alignment::TopTrailing | Alignment::BottomTrailing => {
                parent_width - child_width
            }
            Alignment::Center | Alignment::Top | Alignment::Bottom => {
                (parent_width - child_width) / 2.0
            }
        }
    }

    /// Apply alignment for vertical axis (for HStack cross-axis)
    pub fn align_y(&self, parent_height: f32, child_height: f32) -> f32 {
        match self {
            Alignment::Top | Alignment::TopLeading | Alignment::TopTrailing => 0.0,
            Alignment::Bottom | Alignment::BottomLeading | Alignment::BottomTrailing => {
                parent_height - child_height
            }
            Alignment::Center | Alignment::Leading | Alignment::Trailing => {
                (parent_height - child_height) / 2.0
            }
        }
    }
}
