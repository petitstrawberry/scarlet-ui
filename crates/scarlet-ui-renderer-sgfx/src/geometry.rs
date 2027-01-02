//! Paint geometry tessellation and rounded-clip processing.

use alloc::{rc::Rc, vec::Vec};

use scarlet_ui_core::{
    geometry::{Affine, Point, Rect},
    graphics::on_pixel,
};

use crate::error::{Error, Result};
use crate::lowering::text_runs::Quad;

mod outline;
use outline::Station;

pub(crate) const MAX_FRAME_VERTICES: usize = 196_608;

/// A point on an inset rounded contour; 25 points per quarter include both
/// tangent endpoints, so the straight sides never cut across a rounded corner.
/// Segments for a corner of this radius in pixels that stay within a small
/// part of a pixel of the circle.
fn contour_steps(radius: f32) -> usize {
    const DEVIATION: f32 = 0.03;
    if radius <= DEVIATION {
        return 1;
    }
    let half = libm::acosf(1. - DEVIATION / radius);
    (libm::ceilf(core::f32::consts::FRAC_PI_4 / half) as usize).clamp(8, 24)
}

fn glass_contour_with_steps(
    rect: Rect,
    radius: f32,
    inset: f32,
    index: usize,
    steps: usize,
) -> Point {
    let radius = radius
        .max(0.)
        .min(rect.size.width.min(rect.size.height) * 0.5);
    let r = (radius - inset).max(0.);
    let corner = (index / (steps + 1)) % 4;
    let step = index % (steps + 1);
    let angle =
        core::f32::consts::PI * (-1. + corner as f32 * 0.5 + step as f32 / (2 * steps) as f32);
    let cx = if corner == 0 || corner == 3 {
        rect.left() + inset + r
    } else {
        rect.right() - inset - r
    };
    let cy = if corner < 2 {
        rect.top() + inset + r
    } else {
        rect.bottom() - inset - r
    };
    Point::new(cx + libm::cosf(angle) * r, cy + libm::sinf(angle) * r)
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Vertex {
    pub(crate) position: [f32; 2],
    pub(crate) color: [f32; 4],
    pub(crate) tex_coord: [f32; 2],
}

// Exact area test: no pixel-sized epsilon that could erase a thin contour.
// Evaluate the determinant in f64 so cancellation in f32 cannot discard a
// genuine narrow triangle at large window coordinates.
fn triangle_has_area(vertices: &[Vertex; 3]) -> bool {
    let [a, b, c] = vertices.map(|vertex| vertex.position.map(f64::from));
    (b[0] - a[0]) * (c[1] - a[1]) != (b[1] - a[1]) * (c[0] - a[0])
}

impl Vertex {
    const fn solid(point: Point2) -> Self {
        Self {
            position: [point.x, point.y],
            color: [1.0; 4],
            tex_coord: [0.0, 0.0],
        }
    }

    const fn textured(point: Point2, tex_coord: [f32; 2]) -> Self {
        Self {
            position: [point.x, point.y],
            color: [1.0; 4],
            tex_coord,
        }
    }

    fn interpolate(self, other: Self, amount: f32) -> Self {
        Self {
            position: [
                self.position[0] + (other.position[0] - self.position[0]) * amount,
                self.position[1] + (other.position[1] - self.position[1]) * amount,
            ],
            color: [
                self.color[0] + (other.color[0] - self.color[0]) * amount,
                self.color[1] + (other.color[1] - self.color[1]) * amount,
                self.color[2] + (other.color[2] - self.color[2]) * amount,
                self.color[3] + (other.color[3] - self.color[3]) * amount,
            ],
            tex_coord: [
                self.tex_coord[0] + (other.tex_coord[0] - self.tex_coord[0]) * amount,
                self.tex_coord[1] + (other.tex_coord[1] - self.tex_coord[1]) * amount,
            ],
        }
    }

    const fn point(self) -> Point2 {
        Point2::new(self.position[0], self.position[1])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Point2 {
    pub(crate) x: f32,
    pub(crate) y: f32,
}

impl Point2 {
    pub(crate) const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FloatRect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl FloatRect {
    pub(crate) const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn from_logical(rect: Rect, scale: f32) -> Self {
        Self::new(
            rect.origin.x * scale,
            rect.origin.y * scale,
            rect.size.width * scale,
            rect.size.height * scale,
        )
    }

    pub(crate) fn right(self) -> f32 {
        self.x + self.width
    }

    pub(crate) fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub(crate) fn is_empty(self) -> bool {
        !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
    }

    pub(crate) fn intersect(self, other: Self) -> Option<Self> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            None
        } else {
            Some(Self::new(left, top, right - left, bottom - top))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PixelBounds {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Bounds of no clip at all, in physical pixels. They are far outside any
/// frame, so intersecting them with a frame changes nothing.
pub(crate) const NO_CLIP_BOUNDS: FloatRect =
    FloatRect::new(-16_777_216.0, -16_777_216.0, 33_554_432.0, 33_554_432.0);

#[derive(Clone, Copy, Debug)]
pub(crate) struct GeometryRange {
    pub(crate) first_vertex: u32,
    pub(crate) vertex_count: u32,
    pub(crate) scissor: PixelBounds,
    /// The rectangular clips over this geometry, in physical pixels of the
    /// space it was recorded in, before they are rounded to whole pixels.
    /// `NO_CLIP_BOUNDS` when there are none. Keeping the exact edges lets a
    /// retained mesh be clipped exactly at any output scale and origin.
    pub(crate) clip_bounds: FloatRect,
}

struct ClipShape {
    bounds: FloatRect,
    corner_radius: f32,
    // Half-width of the antialiased edge.
    fringe: f32,
    // Where the edge begins and ends to fade. Both have the same number of
    // points. `None` for a rectangle that the scissor applies.
    contours: Option<[Vec<Point2>; 2]>,
}

impl ClipShape {
    /// Append the parts of a convex polygon that are inside, with less alpha
    /// near the edge.
    fn cut(&self, polygon: Vec<Vertex>, parts: &mut Vec<Vec<Vertex>>) -> Result<()> {
        if self.excludes(&polygon) {
            return Ok(());
        }
        let Some([outer, inner]) = &self.contours else {
            parts.push(polygon);
            return Ok(());
        };
        if self.contains_in_rounded_core(&polygon) {
            parts.push(polygon);
            return Ok(());
        }
        let mut keep = |part: Vec<Vertex>| {
            if part.len() >= 3 {
                parts.push(part);
            }
        };
        keep(clip_to_convex_polygon(&polygon, inner)?);
        let bounds = polygon_bounds(polygon.iter().map(|vertex| vertex.point()));
        for index in 0..outer.len() {
            let next = (index + 1) % outer.len();
            let band = [outer[index], outer[next], inner[next], inner[index]];
            let band_bounds = polygon_bounds(band.into_iter());
            if bounds[0] > band_bounds[2]
                || bounds[1] > band_bounds[3]
                || bounds[2] < band_bounds[0]
                || bounds[3] < band_bounds[1]
            {
                continue;
            }
            // Both contours are parallel, so this is exact along the edge.
            let (start, end) = (outer[index], outer[next]);
            let (dx, dy) = (end.x - start.x, end.y - start.y);
            let length = libm::sqrtf(dx * dx + dy * dy);
            if length <= 0.0 {
                continue;
            }
            let mut part = clip_to_convex_polygon(&polygon, &band)?;
            for vertex in &mut part {
                let [x, y] = vertex.position;
                let distance = (dx * (y - start.y) - dy * (x - start.x)) / length;
                vertex.color[3] *= (distance / (2.0 * self.fringe)).clamp(0.0, 1.0);
            }
            keep(part);
        }
        Ok(())
    }

    /// These corners of a rectangle moved into the bounds.
    fn nearest(&self, corners: [Vertex; 4]) -> [Vertex; 4] {
        let bounds = self.bounds;
        corners.map(|corner| {
            let point = corner.point();
            Vertex::solid(Point2::new(
                point.x.clamp(bounds.x, bounds.right()),
                point.y.clamp(bounds.y, bounds.bottom()),
            ))
        })
    }

    fn contains_in_rounded_core(&self, vertices: &[Vertex]) -> bool {
        if vertices.is_empty() {
            return false;
        }

        let mut minimum_x = f32::INFINITY;
        let mut minimum_y = f32::INFINITY;
        let mut maximum_x = f32::NEG_INFINITY;
        let mut maximum_y = f32::NEG_INFINITY;
        for vertex in vertices {
            let point = vertex.point();
            minimum_x = minimum_x.min(point.x);
            minimum_y = minimum_y.min(point.y);
            maximum_x = maximum_x.max(point.x);
            maximum_y = maximum_y.max(point.y);
        }

        // Straight edges of an upright frame clip fall on pixel boundaries and
        // are also cut by the scissor. Only the corners need the fringe.
        let edge = if self.contours.is_some() {
            self.fringe
        } else {
            0.0
        };
        if minimum_x < self.bounds.x + edge
            || minimum_y < self.bounds.y + edge
            || maximum_x > self.bounds.right() - edge
            || maximum_y > self.bounds.bottom() - edge
        {
            return false;
        }

        let inside_vertical_band = minimum_x >= self.bounds.x + self.corner_radius
            && maximum_x <= self.bounds.right() - self.corner_radius;
        let inside_horizontal_band = minimum_y >= self.bounds.y + self.corner_radius
            && maximum_y <= self.bounds.bottom() - self.corner_radius;
        inside_vertical_band || inside_horizontal_band
    }

    fn excludes(&self, vertices: &[Vertex]) -> bool {
        let mut minimum_x = f32::INFINITY;
        let mut minimum_y = f32::INFINITY;
        let mut maximum_x = f32::NEG_INFINITY;
        let mut maximum_y = f32::NEG_INFINITY;
        for vertex in vertices {
            let point = vertex.point();
            minimum_x = minimum_x.min(point.x);
            minimum_y = minimum_y.min(point.y);
            maximum_x = maximum_x.max(point.x);
            maximum_y = maximum_y.max(point.y);
        }
        let edge = if self.contours.is_some() {
            self.fringe
        } else {
            0.0
        };
        maximum_x < self.bounds.x - edge
            || maximum_y < self.bounds.y - edge
            || minimum_x > self.bounds.right() + edge
            || minimum_y > self.bounds.bottom() + edge
    }
}

#[derive(Clone, Copy)]
struct FillEdge {
    start: Point2,
    end: Point2,
    // Alpha at the start and at the end.
    alpha: [f32; 2],
}

impl FillEdge {
    const fn new(start: Point2, end: Point2) -> Self {
        Self {
            start,
            end,
            alpha: [1.0; 2],
        }
    }

    /// The point of the edge at a height. Exactly an end at that end's height.
    fn at(self, y: f32) -> Vertex {
        let mut vertex = Vertex::solid(Point2::new(edge_x_at(self, y), y));
        let [from, to] = self.alpha;
        if from != to {
            let amount = (y - self.start.y) / (self.end.y - self.start.y);
            vertex.color[3] = from + (to - from) * amount;
        } else {
            vertex.color[3] = from;
        }
        vertex
    }

    fn minimum_y(self) -> f32 {
        self.start.y.min(self.end.y)
    }

    fn maximum_y(self) -> f32 {
        self.start.y.max(self.end.y)
    }
}

/// What lies between two edges, given by index, from one height to another.
#[derive(Clone, Copy)]
struct Piece {
    left: usize,
    right: usize,
    top: f32,
    bottom: f32,
}

impl Piece {
    /// Left and right at the top, then at the bottom.
    fn corners(self, edges: &[FillEdge]) -> [[Vertex; 2]; 2] {
        [self.top, self.bottom].map(|y| [self.left, self.right].map(|side| edges[side].at(y)))
    }
}

/// Where the pieces of a path meet others.
#[derive(Default)]
struct Seams {
    /// Corners of pieces on an edge, away from its ends.
    cuts: Vec<(usize, f32)>,
    /// Pieces that are not drawn yet.
    pieces: Vec<Piece>,
}

#[cfg(test)]
#[derive(Default)]
struct TessellationWork {
    paths: usize,
    intersection_candidates: usize,
    band_edge_visits: usize,
}

const SHADOW_LAYER_COUNT: usize = 8;
const SHADOW_LAYER_WEIGHTS: [f32; SHADOW_LAYER_COUNT] =
    [0.02, 0.03, 0.05, 0.08, 0.12, 0.17, 0.23, 0.30];

/// The shadow of a rounded rectangle, made of layers of different sizes.
#[derive(Clone, Copy)]
pub(crate) struct Shadow {
    pub rect: Rect,
    pub radius: f32,
    pub blur: f32,
    pub spread: f32,
    pub alpha: f32,
}

impl Shadow {
    /// The rounded rectangles it is made of, with their part of its opacity.
    /// The first one is the largest.
    pub(crate) fn layers(self) -> impl Iterator<Item = (Rect, f32, f32)> {
        let blur = self.blur.max(0.0);
        (SHADOW_LAYER_WEIGHTS.iter().enumerate()).map(move |(index, weight)| {
            let last = SHADOW_LAYER_COUNT - 1;
            let expansion = self.spread + blur * ((last - index) as f32 / last as f32);
            let rect = Rect::from_xywh(
                self.rect.origin.x - expansion,
                self.rect.origin.y - expansion,
                self.rect.size.width + expansion * 2.0,
                self.rect.size.height + expansion * 2.0,
            );
            (rect, (self.radius + expansion).max(0.0), *weight)
        })
    }
}

/// Stateful tessellator for one paint list.
// Local meshes survive frame lowering. Translation, color and clip are applied
// on replay, so scrolling/hover does not rebuild identical shadow layers.
// Keep a frame-sized working set warm. The three optical layers can occupy
// most of a visible frame; the former 64K cache evicted them in drawing order
// and regenerated every mesh on the next scroll frame. Memory remains bounded
// by the existing frame geometry limit (6 MiB of Vertex data) and 64 entries.
const MAX_SHAPE_CACHE_VERTICES: usize = MAX_FRAME_VERTICES;
/// The kind of a shape, its size, radius and scale, and what else it depends on.
type ShapeKey = [u32; 9];
#[derive(Default)]
pub(crate) struct ShapeCache {
    entries: Vec<(ShapeKey, Rc<Vec<Vertex>>)>,
    vertices: usize,
    #[cfg(test)]
    hits: usize,
}
impl ShapeCache {
    fn get(&mut self, key: ShapeKey) -> Option<Rc<Vec<Vertex>>> {
        let index = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(index);
        let result = Rc::clone(&entry.1);
        self.entries.push(entry);
        #[cfg(test)]
        {
            self.hits += 1;
        }
        Some(result)
    }
    fn insert(&mut self, key: ShapeKey, vertices: Rc<Vec<Vertex>>) {
        if vertices.len() > MAX_SHAPE_CACHE_VERTICES {
            return;
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= 64
                || self.vertices + vertices.len() > MAX_SHAPE_CACHE_VERTICES)
        {
            self.vertices -= self.entries.remove(0).1.len();
        }
        self.vertices += vertices.len();
        self.entries.push((key, vertices));
    }
}

/// A transformed recording being tessellated in its own upright space.
struct Scope {
    /// From the scope's physical pixels to those around it.
    map: Affine,
    inverse: Affine,
    /// Clips from here on belong to the scope.
    first_clip: usize,
    /// State to restore, and the visible part of the scope.
    outer_scale: f32,
    visible: FloatRect,
    /// Half-width of antialiased edges, in the scope's pixels.
    fringe: f32,
}

/// Edges stay about one device pixel wide. Steps of two keep the shape cache
/// warm while a scale animates. It depends only on the step around, so that a
/// recording that is kept has the same edges as one drawn for this frame.
fn fringe_inside(outer: f32, map: Affine) -> f32 {
    let scale = map.mean_scale();
    let mut fringe = 0.5;
    while fringe < 16.0 && scale * fringe < 0.7 * outer {
        fringe *= 2.0;
    }
    fringe
}

/// State of the innermost transform, for [`Tessellator::leave_transform`].
#[must_use]
pub(crate) struct ScopeGuard(());

pub(crate) struct Tessellator {
    scale: f32,
    scopes: Vec<Scope>,
    // Half-width of antialiased edges inside a transform, in scope pixels.
    fringe: f32,
    frame_width: u32,
    frame_height: u32,
    render_bounds: FloatRect,
    clip_stack: Vec<ClipShape>,
    // A clip that the current shape fills exactly, and must not fade twice.
    redundant_clip: Option<usize>,
    // The current shape reaches the frame as it is.
    uncut: bool,
    // The current shape is given with x and y exchanged.
    flipped: bool,
    vertices: Vec<Vertex>,
    pub(crate) shape_cache: ShapeCache,
    /// Vertices that did not fit, if that is what failed.
    pub(crate) vertices_needed: Option<usize>,
    // Whether draws far from each other are kept apart, see `is_near`.
    apart: bool,
    #[cfg(test)]
    tessellation_work: TessellationWork,
}

impl Tessellator {
    /// Put the vertices into memory that an earlier frame used.
    pub(crate) fn use_storage(&mut self, mut storage: Vec<Vertex>) {
        storage.clear();
        self.vertices = storage;
    }

    /// Make room for vertices at once instead of in steps.
    pub(crate) fn reserve(&mut self, vertices: usize) {
        self.vertices.reserve(vertices);
    }

    pub(crate) fn into_storage(self) -> Vec<Vertex> {
        self.vertices
    }

    pub(crate) fn new(
        scale_milli: u32,
        frame_width: u32,
        frame_height: u32,
        render_bounds: FloatRect,
    ) -> Result<Self> {
        if scale_milli == 0 || frame_width == 0 || frame_height == 0 || render_bounds.is_empty() {
            return Err(Error::InvalidFrame);
        }
        Ok(Self {
            scale: scale_milli as f32 / 1000.0,
            scopes: Vec::new(),
            fringe: 0.5,
            frame_width,
            frame_height,
            render_bounds,
            clip_stack: Vec::new(),
            redundant_clip: None,
            uncut: false,
            flipped: false,
            vertices: Vec::new(),
            shape_cache: ShapeCache::default(),
            vertices_needed: None,
            apart: false,
            #[cfg(test)]
            tessellation_work: TessellationWork::default(),
        })
    }

    /// Tessellate what follows in the space of a recording drawn through
    /// `transform`, given in logical units, at `factor` times the resolution.
    /// Returns `None`, without entering it, if none of it can be visible.
    pub(crate) fn enter_transform(&mut self, transform: Affine, factor: f32) -> Option<ScopeGuard> {
        let map = Affine {
            xx: transform.xx / factor,
            xy: transform.xy / factor,
            yx: transform.yx / factor,
            yy: transform.yy / factor,
            dx: transform.dx * self.scale,
            dy: transform.dy * self.scale,
        };
        let inverse = map.inverse()?;
        let visible = self.visible_bounds()?;
        let visible = inverse.map_rect(Rect::from_xywh(
            visible.x,
            visible.y,
            visible.width,
            visible.height,
        ));
        self.scopes.push(Scope {
            map,
            inverse,
            first_clip: self.clip_stack.len(),
            outer_scale: self.scale,
            visible: FloatRect::from_logical(visible, 1.0),
            fringe: fringe_inside(self.fringe, map),
        });
        self.scale *= factor;
        self.update_fringe();
        Some(ScopeGuard(()))
    }

    /// Tessellate what follows in the space of a transformed recording, to be
    /// drawn later through any map that needs edges as wide as `fringe`.
    pub(crate) fn enter_recording(&mut self, fringe: f32) {
        const EXTENT: f32 = 1e9;
        self.scopes.push(Scope {
            map: Affine::IDENTITY,
            inverse: Affine::IDENTITY,
            first_clip: self.clip_stack.len(),
            outer_scale: self.scale,
            visible: FloatRect::new(-EXTENT, -EXTENT, 2.0 * EXTENT, 2.0 * EXTENT),
            fringe,
        });
        self.update_fringe();
    }

    /// The map of the only transform around the current space, if any.
    pub(crate) fn single_map(&self) -> Option<Affine> {
        match self.scopes.as_slice() {
            [scope] => Some(scope.map),
            _ => None,
        }
    }

    pub(crate) fn current_fringe(&self) -> f32 {
        self.fringe
    }

    /// Whether the clips around the current transform can be applied to
    /// `bounds`, in its space, by the scissor alone.
    pub(crate) fn scissor_clips(&self, bounds: FloatRect) -> bool {
        let Some(scope) = self.scopes.first() else {
            return false;
        };
        let corners = [
            (bounds.x, bounds.y),
            (bounds.right(), bounds.y),
            (bounds.right(), bounds.bottom()),
            (bounds.x, bounds.bottom()),
        ]
        .map(|(x, y)| {
            let point = scope.map.apply(Point::new(x, y));
            Vertex::solid(Point2::new(point.x, point.y))
        });
        self.clip_stack[..scope.first_clip]
            .iter()
            .all(|clip| clip.contours.is_none() || clip.contains_in_rounded_core(&corners))
    }

    pub(crate) fn leave_transform(&mut self, _: ScopeGuard) {
        if let Some(scope) = self.scopes.pop() {
            self.clip_stack.truncate(scope.first_clip);
            self.scale = scope.outer_scale;
            self.update_fringe();
        }
    }

    pub(crate) fn is_transformed(&self) -> bool {
        !self.scopes.is_empty()
    }

    /// Scale of the frame itself, outside every transform.
    pub(crate) fn frame_scale(&self) -> f32 {
        self.scopes
            .first()
            .map_or(self.scale, |scope| scope.outer_scale)
    }

    fn update_fringe(&mut self) {
        self.fringe = self.scopes.last().map_or(0.5, |scope| scope.fringe);
    }

    fn first_clip(&self) -> usize {
        self.scopes.last().map_or(0, |scope| scope.first_clip)
    }

    /// The region that can still be visible, in the current space.
    fn visible_bounds(&self) -> Option<FloatRect> {
        let mut bounds = self
            .scopes
            .last()
            .map_or(self.render_bounds, |scope| scope.visible);
        for clip in &self.clip_stack[self.first_clip()..] {
            bounds = bounds.intersect(clip.bounds)?;
        }
        if self.scopes.is_empty() {
            let bounds = pixel_bounds(bounds, self.frame_width, self.frame_height)?;
            return Some(FloatRect::new(
                bounds.x as f32,
                bounds.y as f32,
                bounds.width as f32,
                bounds.height as f32,
            ));
        }
        Some(bounds)
    }

    pub(crate) fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }

    /// Apply the alpha of vertices to their other channels, for a texture with
    /// premultiplied alpha whose edge a clip fades.
    pub(crate) fn premultiply_geometry(&mut self, geometry: GeometryRange) -> Result<()> {
        let start = geometry.first_vertex as usize;
        let vertices = self
            .vertices
            .get_mut(start..start + geometry.vertex_count as usize)
            .ok_or(Error::InvalidFrame)?;
        for vertex in vertices {
            let [red, green, blue, alpha] = vertex.color;
            vertex.color = [red * alpha, green * alpha, blue * alpha, alpha];
        }
        Ok(())
    }

    /// Fade every channel of white vertices as their alpha, for blending that
    /// adds. A clip fades the alpha alone.
    pub(crate) fn spread_alpha(&mut self, geometry: GeometryRange) -> Result<()> {
        let start = geometry.first_vertex as usize;
        let vertices = self
            .vertices
            .get_mut(start..start + geometry.vertex_count as usize)
            .ok_or(Error::InvalidFrame)?;
        for vertex in vertices {
            vertex.color = [vertex.color[3]; 4];
        }
        Ok(())
    }

    pub(crate) fn color_geometry(
        &mut self,
        geometry: GeometryRange,
        color: [f32; 4],
    ) -> Result<()> {
        let start = usize::try_from(geometry.first_vertex).map_err(|_| Error::FrameTooComplex)?;
        let count = usize::try_from(geometry.vertex_count).map_err(|_| Error::FrameTooComplex)?;
        let end = start.checked_add(count).ok_or(Error::FrameTooComplex)?;
        let vertices = self
            .vertices
            .get_mut(start..end)
            .ok_or(Error::InvalidFrame)?;
        for vertex in vertices {
            for (component, tint) in vertex.color.iter_mut().zip(color) {
                *component *= tint;
            }
        }
        Ok(())
    }

    /// Color vertices from `top` to `bottom` along the height of `rect`.
    pub(crate) fn color_vertically(
        &mut self,
        geometry: GeometryRange,
        rect: Rect,
        top: [f32; 4],
        bottom: [f32; 4],
    ) {
        let bounds = FloatRect::from_logical(rect, self.scale);
        let start = geometry.first_vertex as usize;
        for vertex in &mut self.vertices[start..start + geometry.vertex_count as usize] {
            let point = self.scopes.iter().fold(
                Point::new(vertex.position[0], vertex.position[1]),
                |point, scope| scope.inverse.apply(point),
            );
            let amount = ((point.y - bounds.y) / bounds.height).clamp(0.0, 1.0);
            for (index, component) in vertex.color.iter_mut().enumerate() {
                *component *= top[index] + (bottom[index] - top[index]) * amount;
            }
        }
    }

    pub(crate) fn push_clip(&mut self, rect: Rect, corner_radius: f32) -> Result<()> {
        let bounds = FloatRect::from_logical(rect, self.scale);
        if bounds.is_empty() || !corner_radius.is_finite() {
            self.clip_stack.push(ClipShape {
                bounds: FloatRect::new(0.0, 0.0, 0.0, 0.0),
                corner_radius: 0.0,
                fringe: 0.0,
                contours: None,
            });
            return Ok(());
        }
        let radius = (corner_radius.max(0.0) * self.scale)
            .min(bounds.width * 0.5)
            .min(bounds.height * 0.5);
        // A scissor cannot follow a transform, so clip the geometry there.
        let fringe = self.fringe.min(bounds.width * 0.5).min(bounds.height * 0.5);
        let contours = (radius > 0.0 || self.is_transformed()).then(|| {
            [-fringe, fringe].map(|inset| {
                if radius > 0.0 {
                    return rounded_inset_points(bounds, radius, inset, curve_segments(radius));
                }
                let bounds = FloatRect::new(
                    bounds.x + inset,
                    bounds.y + inset,
                    bounds.width - 2.0 * inset,
                    bounds.height - 2.0 * inset,
                );
                rounded_rect_points(bounds, 0.0)
            })
        });
        self.clip_stack.push(ClipShape {
            bounds,
            corner_radius: radius,
            fringe,
            contours,
        });
        Ok(())
    }

    pub(crate) fn pop_clip(&mut self) {
        if self.clip_stack.len() > self.first_clip() {
            self.clip_stack.pop();
        }
    }

    /// Tessellate a rounded rectangle or a material. A clip of the same shape
    /// would only cut its antialiased edge into more triangles and fade it a
    /// second time.
    fn within_equal_clip<T>(
        &mut self,
        rect: Rect,
        radius: f32,
        tessellate: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let bounds = FloatRect::from_logical(rect, self.scale);
        let radius = (radius.max(0.0) * self.scale)
            .min(bounds.width * 0.5)
            .min(bounds.height * 0.5);
        let first = self.first_clip();
        self.redundant_clip = self.clip_stack[first..]
            .iter()
            .position(|clip| {
                clip.contours.is_some() && clip.bounds == bounds && clip.corner_radius == radius
            })
            .map(|index| first + index);
        let result = tessellate(self);
        self.redundant_clip = None;
        result
    }

    pub(crate) fn fill_path(&mut self, path: &[Point]) -> Result<Option<GeometryRange>> {
        let mut points = Vec::new();
        let (mut left, mut top, mut right, mut bottom) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        points
            .try_reserve(path.len())
            .map_err(|_| Error::FrameTooComplex)?;
        for point in path {
            let point = Point2::new(point.x * self.scale, point.y * self.scale);
            if !point.is_finite() {
                return Err(Error::InvalidFrame);
            }
            left = left.min(point.x);
            top = top.min(point.y);
            right = right.max(point.x);
            bottom = bottom.max(point.y);
            if points.last().is_none_or(|last| !points_near(*last, point)) {
                points.push(point);
            }
        }
        if points.len() > 2 && points_near(points[0], points[points.len() - 1]) {
            points.pop();
        }
        if points.len() < 3 {
            return Ok(None);
        }
        let upright = is_upright(&points, true);
        if self.is_transformed() && points.len() == 4 && upright {
            let rect = Rect::from_xywh(
                left / self.scale,
                top / self.scale,
                (right - left) / self.scale,
                (bottom - top) / self.scale,
            );
            return self.fill_rounded_rect(rect, 0.0);
        }

        // Validate the entire path before culling. A cold scroll tile can select
        // a large recording while only a few of its paths reach this scissor.
        // Keep a device-pixel margin for boundary rounding, as for cached shapes.
        let Some(clip) = self.visible_bounds() else {
            return Ok(None);
        };
        // Unclipped full-frame lowering also records local meshes for later
        // translation. Their offscreen vertices must survive that recording.
        // Tile/damage bounds and explicit clips can safely reject whole paths.
        let full_frame = FloatRect::new(0., 0., self.frame_width as f32, self.frame_height as f32);
        if (self.render_bounds != full_frame
            || !self.clip_stack.is_empty()
            || self.is_transformed())
            && (right < clip.x - 2. * self.fringe
                || bottom < clip.y - 2. * self.fringe
                || left > clip.right() + 2. * self.fringe
                || top > clip.bottom() + 2. * self.fringe)
        {
            return Ok(None);
        }

        let start = self.vertices.len();
        if upright && !self.is_transformed() {
            // Upright edges stay as sharp as those of a rectangle.
            self.tessellate_even_odd(&points)?;
        } else {
            self.fill_soft(alloc::vec![points], false)?;
        }
        self.finish_range(start)
    }

    /// Fill what the contours enclose, by the even-odd or the nonzero rule,
    /// with antialiased edges. No part of it is covered twice.
    fn fill_soft(&mut self, mut contours: Vec<Vec<Point2>>, nonzero: bool) -> Result<()> {
        let tolerance = 0.1 * self.fringe;
        contours.retain_mut(|contour| outline::simplify(contour, tolerance, true));
        // Work goes along one axis and looks at every edge that lies across.
        // A long chart has few of them from left to right and very many from
        // top to bottom.
        let flipped = outline::is_simpler_flipped(&contours);
        if flipped {
            for contour in &mut contours {
                for point in contour.iter_mut() {
                    *point = Point2::new(point.y, point.x);
                }
                contour.reverse();
            }
        }
        let loops = if outline::is_simple(&contours) && (nonzero || contours.len() == 1) {
            // The contours of a stroke already have their inside on one side.
            if !nonzero && outline::signed_area(&contours[0]) < 0.0 {
                contours[0].reverse();
            }
            contours
        } else {
            let mut loops = outline::loops_around(&contours, nonzero);
            loops.retain_mut(|points| {
                outline::simplify(points, tolerance, true)
                    && outline::signed_area(points).abs() > 0.01 * self.fringe * self.fringe
            });
            loops
        };
        let rings = outline::soft_edges(&loops, self.fringe);

        let mut edges = Vec::new();
        edges
            .try_reserve(rings.iter().map(Vec::len).sum())
            .map_err(|_| Error::FrameTooComplex)?;
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for ring in &rings {
            for (index, station) in ring.iter().enumerate() {
                let next = &ring[(index + 1) % ring.len()];
                edges.push(FillEdge {
                    start: station.inner,
                    end: next.inner,
                    alpha: [station.alpha, next.alpha],
                });
                for point in [station.outer, station.inner] {
                    bounds = [
                        bounds[0].min(point.x),
                        bounds[1].min(point.y),
                        bounds[2].max(point.x),
                        bounds[3].max(point.y),
                    ];
                }
            }
        }
        let [left, top, right, bottom] = bounds;
        self.uncut = self.leaves_uncut(if flipped {
            [top, left, bottom, right]
        } else {
            bounds
        });
        self.flipped = flipped;
        let result = self.fill_soft_rings(&rings, &edges);
        self.flipped = false;
        self.uncut = false;
        result
    }

    fn fill_soft_rings(&mut self, rings: &[Vec<Station>], edges: &[FillEdge]) -> Result<()> {
        // Where the inside puts a corner on an edge, the fringe needs one too.
        // Without it, rounding could leave a pixel between them empty.
        let mut seams = Seams::default();
        self.tessellate_edges(edges, Some(&mut seams))?;
        self.fill_pieces(edges, &seams.pieces)?;
        let mut cuts = seams.cuts;
        cuts.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        cuts.dedup();
        let mut cuts = cuts.as_slice();
        let mut first = 0;
        for ring in rings {
            for (index, station) in ring.iter().enumerate() {
                let edge = first + index;
                let next = &ring[(index + 1) % ring.len()];
                let count = cuts.iter().take_while(|cut| cut.0 == edge).count();
                let (here, rest) = cuts.split_at(count);
                cuts = rest;
                let inner = |station: &Station| {
                    let mut vertex = Vertex::solid(station.inner);
                    vertex.color[3] = station.alpha;
                    vertex
                };
                let outer = |station: &Station| {
                    let mut vertex = Vertex::solid(station.outer);
                    vertex.color[3] = 0.0;
                    vertex
                };
                self.push_triangle([outer(station), outer(next), inner(next)])?;
                let mut from = inner(station);
                let down = station.inner.y < next.inner.y;
                for step in 0..count {
                    let y = here[if down { step } else { count - 1 - step }].1;
                    let to = edges[edge].at(y);
                    self.push_triangle([outer(station), to, from])?;
                    from = to;
                }
                self.push_triangle([outer(station), inner(next), from])?;
            }
            first += ring.len();
        }
        Ok(())
    }

    fn shape(
        &mut self,
        rect: Rect,
        radius: f32,
        kind: u32,
        strength: f32,
    ) -> Result<Rc<Vec<Vertex>>> {
        if ![rect.size.width, rect.size.height, radius, strength]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(Error::InvalidFrame);
        }
        let key = [
            kind,
            rect.size.width.to_bits(),
            rect.size.height.to_bits(),
            radius.to_bits(),
            strength.to_bits(),
            self.scale.to_bits(),
            0,
            0,
            0,
        ];
        if let Some(vertices) = self.shape_cache.get(key) {
            return Ok(vertices);
        }
        let w = rect.size.width.max(0.0) * self.scale;
        let h = rect.size.height.max(0.0) * self.scale;
        let mut local = Tessellator::new(
            (self.scale * 1000.0) as u32,
            libm::ceilf(w).max(1.0) as u32,
            libm::ceilf(h).max(1.0) as u32,
            FloatRect::new(0.0, 0.0, w.max(1.0), h.max(1.0)),
        )?;
        let rect = Rect::from_xywh(0.0, 0.0, rect.size.width, rect.size.height);
        match kind {
            0 => {
                local.fill_rounded_rect_raw(rect, radius)?;
            }
            3 => {
                local.fill_soft_rect_raw(rect, radius, strength)?;
            }
            1 => {
                local.refractive_rect_raw(
                    rect,
                    radius,
                    FloatRect::new(0.0, 0.0, w, h),
                    strength,
                )?;
            }
            _ => {
                local.glass_rim_raw(rect, radius, 1.0)?;
            }
        }
        let vertices = Rc::new(local.vertices);
        self.shape_cache.insert(key, Rc::clone(&vertices));
        Ok(vertices)
    }

    fn replay_shape(
        &mut self,
        rect: Rect,
        vertices: &[Vertex],
        source: Option<FloatRect>,
        opacity: f32,
    ) -> Result<Option<GeometryRange>> {
        let start = self.vertices.len();
        let x = rect.left() * self.scale;
        let y = rect.top() * self.scale;
        let [left, top, right, bottom] =
            polygon_bounds(vertices.iter().map(|vertex| vertex.point()));
        let uncut = self.leaves_uncut([left + x, top + y, right + x, bottom + y]);
        let size = [rect.size.width * self.scale, rect.size.height * self.scale];
        let place = |mut v: Vertex| {
            v.position[0] += x;
            v.position[1] += y;
            v.color[3] *= opacity;
            if let Some(source) = source {
                v.tex_coord[0] = (v.tex_coord[0] * size[0] + x - source.x) / source.width;
                v.tex_coord[1] = (v.tex_coord[1] * size[1] + y - source.y) / source.height;
            }
            v
        };
        if uncut {
            self.reserve_vertices(vertices.len())?;
            let placed = vertices.chunks_exact(3);
            for triangle in placed.map(|t| [place(t[0]), place(t[1]), place(t[2])]) {
                if triangle_has_area(&triangle) {
                    self.vertices.extend_from_slice(&triangle);
                }
            }
        } else {
            for triangle in vertices.chunks_exact(3) {
                self.push_triangle([place(triangle[0]), place(triangle[1]), place(triangle[2])])?;
            }
        }
        self.finish_range(start)
    }

    pub(crate) fn fill_rounded_rect(
        &mut self,
        rect: Rect,
        radius: f32,
    ) -> Result<Option<GeometryRange>> {
        if FloatRect::from_logical(rect, self.scale).is_empty() {
            return Ok(None);
        }
        if ![
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
            radius,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return Err(Error::InvalidFrame);
        }
        let bounds = FloatRect::from_logical(rect, self.scale);
        let fringe = self.fringe.max(1.0);
        let visible = self.visible_bounds().is_some_and(|clip| {
            // Include the coverage fringe before rejecting the complete shape.
            // Cold tiles should not look up/tessellate/replay off-tile shadows.
            FloatRect::new(
                bounds.x - fringe,
                bounds.y - fringe,
                bounds.width + 2. * fringe,
                bounds.height + 2. * fringe,
            )
            .intersect(clip)
            .is_some()
        });
        if !visible {
            return Ok(None);
        }
        let vertices = if self.is_transformed() {
            self.shape(rect, radius, 3, self.fringe)?
        } else {
            self.shape(rect, radius, 0, 0.0)?
        };
        self.within_equal_clip(rect, radius, |this| {
            this.replay_shape(rect, &vertices, None, 1.0)
        })
    }

    /// Fill all layers of a shadow, which already has its offset, with black of
    /// their own opacity.
    pub(crate) fn fill_shadow(&mut self, shadow: Shadow) -> Result<Option<GeometryRange>> {
        let Shadow {
            rect,
            radius,
            blur,
            spread,
            alpha,
        } = shadow;
        let numbers = [
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
            radius,
            blur,
            spread,
            alpha,
        ];
        if !numbers.iter().all(|number| number.is_finite()) {
            return Err(Error::InvalidFrame);
        }
        let reach = (spread + blur.max(0.)).max(spread);
        let outer = Rect::from_xywh(
            rect.left() - reach,
            rect.top() - reach,
            rect.size.width + reach * 2.,
            rect.size.height + reach * 2.,
        );
        let bounds = FloatRect::from_logical(outer, self.scale);
        if bounds.is_empty() {
            return Ok(None);
        }
        // As for other shapes, skip those that cannot be seen.
        let fringe = self.fringe.max(1.0);
        let reached = FloatRect::new(
            bounds.x - fringe,
            bounds.y - fringe,
            bounds.width + 2. * fringe,
            bounds.height + 2. * fringe,
        );
        if (self.visible_bounds()).is_none_or(|clip| reached.intersect(clip).is_none()) {
            return Ok(None);
        }
        let soft = if self.is_transformed() {
            self.fringe
        } else {
            0.
        };
        let key = [
            4,
            rect.size.width.to_bits(),
            rect.size.height.to_bits(),
            radius.to_bits(),
            alpha.to_bits(),
            self.scale.to_bits(),
            blur.to_bits(),
            spread.to_bits(),
            soft.to_bits(),
        ];
        let vertices = match self.shape_cache.get(key) {
            Some(vertices) => vertices,
            None => {
                let area = FloatRect::new(0., 0., 1., 1.);
                let mut local = Tessellator::new((self.scale * 1000.0) as u32, 1, 1, area)?;
                let shadow = Shadow {
                    rect: Rect::from_xywh(0., 0., rect.size.width, rect.size.height),
                    ..shadow
                };
                local.shadow_raw(shadow, soft)?;
                let vertices = Rc::new(local.vertices);
                self.shape_cache.insert(key, Rc::clone(&vertices));
                vertices
            }
        };
        self.replay_shape(rect, &vertices, None, 1.0)
    }

    fn shadow_raw(&mut self, shadow: Shadow, soft: f32) -> Result<()> {
        // All layers cover the middle. Filling that once instead of once for each
        // of them matters for large shadows. It ends far enough inside to be
        // under what casts the shadow, as one step of its color may differ, and
        // to be within the round corners, which grow with the spread.
        let corner = shadow.radius + shadow.spread.max(0.);
        let inset = corner.max(shadow.blur).max(0.) + 1.;
        let core = FloatRect::from_logical(
            Rect::from_xywh(
                shadow.rect.left() - shadow.spread + inset,
                shadow.rect.top() - shadow.spread + inset,
                shadow.rect.size.width + (shadow.spread - inset) * 2.,
                shadow.rect.size.height + (shadow.spread - inset) * 2.,
            ),
            self.scale,
        );
        let hollow = core.width > 0. && core.height > 0.;
        let mut through = 1.;
        for (rect, radius, weight) in shadow.layers() {
            let alpha = shadow.alpha * weight;
            let color = [1., 1., 1., alpha];
            if !hollow {
                let layer = if soft > 0. {
                    self.fill_soft_rect_raw(rect, radius, soft)?
                } else {
                    self.fill_rounded_rect_raw(rect, radius)?
                };
                if let Some(layer) = layer {
                    self.color_geometry(layer, color)?;
                }
                continue;
            }
            through *= 1. - alpha;
            let bounds = FloatRect::from_logical(rect, self.scale);
            let radius = (radius.max(0.) * self.scale)
                .min(bounds.width * 0.5)
                .min(bounds.height * 0.5);
            let fringe = if soft > 0. { soft } else { 0.5 };
            let segments = curve_segments(radius);
            let outer = rounded_inset_points(bounds, radius, -fringe, segments);
            let inner = rounded_inset_points(bounds, radius, fringe, segments);
            // Each corner of the core, for all points of the one around it.
            let around = (rounded_rect_points(core, 0.).into_iter())
                .flat_map(|corner| core::iter::repeat_n(corner, segments + 1))
                .collect::<Vec<_>>();
            self.coverage_band(&outer, 0., &inner, alpha)?;
            self.coverage_band(&inner, alpha, &around, alpha)?;
        }
        if hollow {
            let corners = rounded_rect_points(core, 0.);
            for corner in [[0, 1, 2], [0, 2, 3]] {
                self.push_triangle(corner.map(|index| {
                    let mut vertex = Vertex::solid(corners[index]);
                    vertex.color[3] = 1. - through;
                    vertex
                }))?;
            }
        }
        Ok(())
    }

    pub(crate) fn refractive_rect(
        &mut self,
        rect: Rect,
        radius: f32,
        source: FloatRect,
        strength: f32,
    ) -> Result<Option<GeometryRange>> {
        let vertices = self.shape(rect, radius, 1, strength)?;
        self.within_equal_clip(rect, radius, |this| {
            this.replay_shape(rect, &vertices, Some(source), 1.0)
        })
    }

    /// Whether no clip needs to cut the rim of a material, except for the
    /// scissor. Then its mesh is the same wherever the material is.
    pub(crate) fn rim_is_uncut(&self, rect: Rect, radius: f32) -> bool {
        let bounds = FloatRect::from_logical(rect, self.scale);
        // Include the half-device-pixel coverage fringe and rounding. The
        // straight core of a rounded ancestor needs only a GPU scissor.
        let corners = [
            (bounds.x - 1., bounds.y - 1.),
            (bounds.right() + 1., bounds.y - 1.),
            (bounds.right() + 1., bounds.bottom() + 1.),
            (bounds.x - 1., bounds.bottom() + 1.),
        ]
        .map(|(x, y)| Vertex::solid(Point2::new(x, y)));
        let radius = (radius.max(0.) * self.scale)
            .min(bounds.width * 0.5)
            .min(bounds.height * 0.5);
        let mut within_equal_clip = false;
        for clip in &self.clip_stack {
            if clip.corner_radius == 0. || clip.contains_in_rounded_core(&corners) {
                continue;
            }
            // What crosses only a straight edge is cut by the scissor too.
            if clip.contours.is_none() && clip.contains_in_rounded_core(&clip.nearest(corners)) {
                continue;
            }
            // The rim fades at its own edge, so a clip of the same shape does
            // not change it, as in `within_equal_clip`.
            if !within_equal_clip && clip.bounds == bounds && clip.corner_radius == radius {
                within_equal_clip = true;
            } else {
                return false;
            }
        }
        true
    }

    pub(crate) fn rim_template(&mut self, rect: Rect, radius: f32) -> Result<Rc<Vec<Vertex>>> {
        self.shape(rect, radius, 2, 0.)
    }

    pub(crate) fn glass_rim(
        &mut self,
        rect: Rect,
        radius: f32,
        opacity: f32,
    ) -> Result<Option<GeometryRange>> {
        let vertices = self.shape(rect, radius, 2, 0.0)?;
        self.within_equal_clip(rect, radius, |this| {
            this.replay_shape(rect, &vertices, None, opacity)
        })
    }

    fn fill_rounded_rect_raw(
        &mut self,
        rect: Rect,
        corner_radius: f32,
    ) -> Result<Option<GeometryRange>> {
        if !corner_radius.is_finite() {
            return Err(Error::InvalidFrame);
        }
        let bounds = FloatRect::from_logical(rect, self.scale);
        if bounds.is_empty() {
            return Ok(None);
        }
        let radius = (corner_radius.max(0.0) * self.scale)
            .min(bounds.width * 0.5)
            .min(bounds.height * 0.5);
        let start = self.vertices.len();
        if radius > 0.0 && bounds.width > 1.0 && bounds.height > 1.0 {
            let segments = curve_segments(radius);
            let outer = rounded_inset_points(bounds, radius, -0.5, segments);
            let inner = rounded_inset_points(bounds, radius, 0.5, segments);
            self.coverage_band(&outer, 0.0, &inner, 1.0)?;
            self.tessellate_even_odd(&inner)?;
        } else {
            self.tessellate_even_odd(&rounded_rect_points(bounds, radius))?;
        }
        self.finish_range(start)
    }

    /// A rectangle with antialiased straight edges too, for transforms: they
    /// need not fall on pixel boundaries.
    fn fill_soft_rect_raw(
        &mut self,
        rect: Rect,
        corner_radius: f32,
        fringe: f32,
    ) -> Result<Option<GeometryRange>> {
        let bounds = FloatRect::from_logical(rect, self.scale);
        let radius = (corner_radius.max(0.0) * self.scale)
            .min(bounds.width * 0.5)
            .min(bounds.height * 0.5);
        let start = self.vertices.len();
        if radius > fringe && bounds.width.min(bounds.height) > 2.0 * fringe {
            let segments = curve_segments(radius);
            let outer = rounded_inset_points(bounds, radius, -fringe, segments);
            let inner = rounded_inset_points(bounds, radius, fringe, segments);
            self.coverage_band(&outer, 0.0, &inner, 1.0)?;
            self.fill_convex(&inner)?;
            return self.finish_range(start);
        }
        // Thinner than its edges: lower the peak to keep the covered area.
        let inset = |size: f32| (size * 0.5).min(fringe);
        let coverage = |size: f32| (size / (2.0 * fringe)).min(1.0);
        let corners = |x: f32, y: f32| {
            rounded_rect_points(
                FloatRect::new(
                    bounds.x + x,
                    bounds.y + y,
                    bounds.width - 2.0 * x,
                    bounds.height - 2.0 * y,
                ),
                0.0,
            )
        };
        let alpha = coverage(bounds.width) * coverage(bounds.height);
        let inner = corners(inset(bounds.width), inset(bounds.height));
        self.coverage_band(&corners(-fringe, -fringe), 0.0, &inner, alpha)?;
        for corner in [[0, 1, 2], [0, 2, 3]] {
            self.push_triangle(corner.map(|index| {
                let mut vertex = Vertex::solid(inner[index]);
                vertex.color[3] = alpha;
                vertex
            }))?;
        }
        self.finish_range(start)
    }

    /// Fill a convex polygon without points of its own on the edges, so that it
    /// fits a band around it after any transform.
    fn fill_convex(&mut self, points: &[Point2]) -> Result<()> {
        let at = |index: usize| Vertex::solid(points[index]);
        let (mut first, mut last) = (0, points.len().saturating_sub(1));
        while first + 1 < last {
            self.push_triangle([at(first), at(first + 1), at(last)])?;
            first += 1;
            if first + 1 < last {
                self.push_triangle([at(first), at(last - 1), at(last)])?;
                last -= 1;
            }
        }
        Ok(())
    }

    fn coverage_band(
        &mut self,
        outer: &[Point2],
        outer_alpha: f32,
        inner: &[Point2],
        inner_alpha: f32,
    ) -> Result<()> {
        let vertex = |p, alpha| {
            let mut v = Vertex::solid(p);
            v.color[3] = alpha;
            v
        };
        for i in 0..outer.len() {
            let next = (i + 1) % outer.len();
            self.push_triangle([
                vertex(outer[i], outer_alpha),
                vertex(outer[next], outer_alpha),
                vertex(inner[next], inner_alpha),
            ])?;
            self.push_triangle([
                vertex(outer[i], outer_alpha),
                vertex(inner[next], inner_alpha),
                vertex(inner[i], inner_alpha),
            ])?;
        }
        Ok(())
    }

    pub(crate) fn stroke_path(
        &mut self,
        path: &[Point],
        stroke_width: f32,
    ) -> Result<Option<GeometryRange>> {
        if !stroke_width.is_finite() {
            return Err(Error::InvalidFrame);
        }
        let mut points = Vec::new();
        points
            .try_reserve(path.len())
            .map_err(|_| Error::FrameTooComplex)?;
        for point in path {
            let point = Point2::new(point.x * self.scale, point.y * self.scale);
            if !point.is_finite() {
                return Err(Error::InvalidFrame);
            }
            points.push(point);
        }
        if points.len() < 2 {
            return Ok(None);
        }

        let start = self.vertices.len();
        let width = stroke_width.max(1.0) * self.scale;
        let mut closed = points.len() > 2;
        if let Some(count) = scarlet_ui_core::backend::open_line_points(&points) {
            points.truncate(count);
            closed = false;
        }
        points.dedup_by(|a, b| points_near(*a, *b));
        while closed && points.len() > 1 && points_near(points[0], points[points.len() - 1]) {
            points.pop();
        }
        let upright = is_upright(&points, closed) && !self.is_transformed();
        if points.len() == 1 || (points.len() == 2 && upright) {
            self.stroke_segment(points[0], points[points.len() - 1], width)?;
            return self.finish_range(start);
        }
        closed &= points.len() > 2;
        let half = width * 0.5;
        let bounds = polygon_bounds(points.iter().copied());
        // Farther than a corner or a cap can reach.
        let reach = 1.5 * half + 2.0 * self.fringe;
        let [left, top, right, bottom] = [
            bounds[0] - reach,
            bounds[1] - reach,
            bounds[2] + reach,
            bounds[3] + reach,
        ];
        let full_frame = FloatRect::new(0., 0., self.frame_width as f32, self.frame_height as f32);
        if self.render_bounds != full_frame || !self.clip_stack.is_empty() || self.is_transformed()
        {
            let visible = self.visible_bounds().is_some_and(|clip| {
                right >= clip.x && bottom >= clip.y && left <= clip.right() && top <= clip.bottom()
            });
            if !visible {
                return Ok(None);
            }
        }
        if upright {
            // Corners join, and the edges stay sharp.
            let outline = outline::stroke_outline(&points, closed, half);
            let mut edges = Vec::new();
            for points in outline::loops_around(&outline, true) {
                edges
                    .try_reserve(points.len())
                    .map_err(|_| Error::FrameTooComplex)?;
                edges.extend(edges_around(&points));
            }
            self.tessellate_edges(&edges, None)?;
            return self.finish_range(start);
        }
        let _ = outline::simplify(&mut points, 0.1 * self.fringe, closed);
        self.uncut = self.leaves_uncut([left, top, right, bottom]);
        let result = self.stroke_strip(&points, closed, half);
        self.uncut = false;
        if !result? {
            let outline = outline::stroke_outline(&points, closed, half);
            self.fill_soft(outline, true)?;
        }
        self.finish_range(start)
    }

    /// Stroke a line that nowhere comes near itself as a strip along it.
    /// Returns whether it is one.
    fn stroke_strip(&mut self, line: &[Point2], closed: bool, half: f32) -> Result<bool> {
        let fringe = self.fringe;
        let Some(miters) = outline::rails(line, closed, half + fringe) else {
            return Ok(false);
        };
        let at = |index: usize, distance: f32| {
            let (point, miter) = (line[index], miters[index]);
            Point2::new(point.x + miter.x * distance, point.y + miter.y * distance)
        };
        let full = half - fringe;
        let distances = [-half - fringe, -full.abs(), full.abs(), half + fringe];
        let alpha = (half / fringe).min(1.0);
        let row = |index: usize| {
            let mut row = distances.map(|distance| Vertex::solid(at(index, distance)));
            for (vertex, alpha) in row.iter_mut().zip([0.0, alpha, alpha, 0.0]) {
                vertex.color[3] = alpha;
            }
            row
        };
        let mut rows = Vec::new();
        rows.try_reserve(line.len() + 4)
            .map_err(|_| Error::FrameTooComplex)?;
        rows.extend((0..line.len()).map(row));
        if closed {
            rows.push(rows[0]);
        } else {
            let last = line.len() - 1;
            // Square ends reach half the width past the points.
            for (index, other) in [(last, last - 1), (0, 1)] {
                let end = index;
                let (dx, dy) = (line[index].x - line[other].x, line[index].y - line[other].y);
                let size = inverse_sqrt(dx * dx + dy * dy);
                let moved = |mut row: [Vertex; 4], distance: f32| {
                    for vertex in &mut row {
                        vertex.position[0] += dx * size * distance;
                        vertex.position[1] += dy * size * distance;
                    }
                    row
                };
                let edge = rows[end];
                rows[end] = moved(edge, full.max(0.0));
                let mut outside = moved(edge, half + fringe);
                for vertex in &mut outside {
                    vertex.color[3] = 0.0;
                }
                if index == 0 {
                    rows.insert(0, outside);
                } else {
                    rows.push(outside);
                }
            }
        }
        // A strip whose sides do not cross covers nothing twice.
        let side = |index: usize| rows.iter().map(move |row| row[index].point());
        let sides = if closed {
            alloc::vec![side(0).skip(1).collect(), side(3).skip(1).collect()]
        } else {
            alloc::vec![side(0).chain(side(3).rev()).collect::<Vec<_>>()]
        };
        if !outline::is_simple(&sides) {
            return Ok(false);
        }
        for pair in rows.windows(2) {
            for index in 0..3 {
                let [a, b] = [pair[0][index], pair[0][index + 1]];
                let [d, c] = [pair[1][index], pair[1][index + 1]];
                // Cut off the corner that is not covered, for even ends.
                if a.color[3] + c.color[3] >= b.color[3] + d.color[3] {
                    self.push_triangle([a, b, c])?;
                    self.push_triangle([a, c, d])?;
                } else {
                    self.push_triangle([a, b, d])?;
                    self.push_triangle([b, c, d])?;
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn stroke_rect(
        &mut self,
        rect: Rect,
        corner_radius: f32,
        stroke_width: f32,
    ) -> Result<Option<GeometryRange>> {
        self.within_equal_clip(rect, corner_radius, |this| {
            this.stroke_rect_raw(rect, corner_radius, stroke_width)
        })
    }

    fn stroke_rect_raw(
        &mut self,
        rect: Rect,
        corner_radius: f32,
        stroke_width: f32,
    ) -> Result<Option<GeometryRange>> {
        if !corner_radius.is_finite() || !stroke_width.is_finite() {
            return Err(Error::InvalidFrame);
        }
        let bounds = FloatRect::from_logical(rect, self.scale);
        if bounds.is_empty() {
            return Ok(None);
        }
        let radius = (corner_radius.max(0.0) * self.scale)
            .min(bounds.width * 0.5)
            .min(bounds.height * 0.5);
        let start = self.vertices.len();
        let width = stroke_width.max(1.0) * self.scale;
        if (radius > 0.0 || self.is_transformed())
            && width * 2.0 + 1.0 < bounds.width.min(bounds.height)
        {
            let segments = curve_segments(radius);
            let fringe = self.fringe;
            let mut distances = [-fringe, fringe, width - fringe, width + fringe];
            distances.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for pair in distances.windows(2) {
                let coverage =
                    |d: f32| ((d + fringe).min(width - d + fringe) / (2.0 * fringe)).clamp(0., 1.);
                self.coverage_band(
                    &rounded_inset_points(bounds, radius, pair[0], segments),
                    coverage(pair[0]),
                    &rounded_inset_points(bounds, radius, pair[1], segments),
                    coverage(pair[1]),
                )?;
            }
            return self.finish_range(start);
        }
        let outer = rounded_rect_points(bounds, radius);
        if width * 2.0 >= bounds.width || width * 2.0 >= bounds.height {
            self.tessellate_even_odd(&outer)?;
            return self.finish_range(start);
        }

        let inner = FloatRect::new(
            bounds.x + width,
            bounds.y + width,
            bounds.width - width * 2.0,
            bounds.height - width * 2.0,
        );
        let inner_radius = (radius - width)
            .max(0.0)
            .min(inner.width * 0.5)
            .min(inner.height * 0.5);
        let segments = if radius > 0.0 {
            ((radius * 0.5) as usize).clamp(4, 16)
        } else {
            1
        };
        let outer = rounded_rect_points_with_segments(bounds, radius, segments);
        let inner = rounded_rect_points_with_segments(inner, inner_radius, segments);
        for index in 0..outer.len() {
            let next = (index + 1) % outer.len();
            self.push_triangle([
                Vertex::solid(outer[index]),
                Vertex::solid(outer[next]),
                Vertex::solid(inner[next]),
            ])?;
            self.push_triangle([
                Vertex::solid(outer[index]),
                Vertex::solid(inner[next]),
                Vertex::solid(inner[index]),
            ])?;
        }
        self.finish_range(start)
    }

    pub(crate) fn textured_rect(
        &mut self,
        destination: FloatRect,
        tex_coords: [[f32; 2]; 4],
    ) -> Result<Option<GeometryRange>> {
        if destination.is_empty()
            || !tex_coords
                .iter()
                .flatten()
                .all(|component| component.is_finite())
        {
            return if destination.is_empty() {
                Ok(None)
            } else {
                Err(Error::InvalidFrame)
            };
        }
        let points = [
            Point2::new(destination.x, destination.y),
            Point2::new(destination.right(), destination.y),
            Point2::new(destination.right(), destination.bottom()),
            Point2::new(destination.x, destination.bottom()),
        ];
        let start = self.vertices.len();
        let corner = |index: usize| Vertex::textured(points[index], tex_coords[index]);
        let triangles = [
            [corner(0), corner(1), corner(2)],
            [corner(0), corner(2), corner(3)],
        ];
        let bounds = [points[0].x, points[0].y, points[2].x, points[2].y];
        if self.leaves_uncut(bounds) {
            self.append_triangles(triangles.into_iter())?;
        } else {
            for triangle in triangles {
                self.push_triangle(triangle)?;
            }
        }
        self.finish_range(start)
    }

    /// [`Self::textured_rect`] for an image, whose edge is a visible edge. It is
    /// antialiased inside a transform.
    pub(crate) fn image_rect(
        &mut self,
        destination: FloatRect,
        tex_coords: [[f32; 2]; 4],
    ) -> Result<Option<GeometryRange>> {
        let fringe = self.fringe;
        if !self.is_transformed()
            || destination.is_empty()
            || destination.width.min(destination.height) <= 2.0 * fringe
        {
            return self.textured_rect(destination, tex_coords);
        }
        self.soft_textured_rect(destination, tex_coords, fringe)
    }

    /// [`Self::textured_rect`] for a coverage mask at the current resolution,
    /// with empty texels around it. Returns whether it needs filtering. Then it
    /// covers the half texel around the edge where filtering fades.
    pub(crate) fn mask_rect(
        &mut self,
        destination: FloatRect,
        tex_coords: [[f32; 2]; 4],
    ) -> Result<(Option<GeometryRange>, bool)> {
        if !self.is_transformed() || destination.is_empty() {
            return Ok((self.textured_rect(destination, tex_coords)?, false));
        }
        let [near, _, far, _] = tex_coords;
        let u = 0.5 * (far[0] - near[0]) / destination.width;
        let v = 0.5 * (far[1] - near[1]) / destination.height;
        let destination = FloatRect::new(
            destination.x - 0.5,
            destination.y - 0.5,
            destination.width + 1.0,
            destination.height + 1.0,
        );
        let (left, top, right, bottom) = (near[0] - u, near[1] - v, far[0] + u, far[1] + v);
        let geometry = self.textured_rect(
            destination,
            [[left, top], [right, top], [right, bottom], [left, bottom]],
        )?;
        Ok((geometry, true))
    }

    /// Fade over `fringe` pixels to both sides of the edge.
    fn soft_textured_rect(
        &mut self,
        destination: FloatRect,
        tex_coords: [[f32; 2]; 4],
        fringe: f32,
    ) -> Result<Option<GeometryRange>> {
        if !tex_coords
            .iter()
            .flatten()
            .all(|component| component.is_finite())
        {
            return Err(Error::InvalidFrame);
        }
        // Texture coordinates of an upright rectangle are separable.
        let [near, _, far, _] = tex_coords;
        let ring = |inset: f32, alpha: f32| {
            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(right, bottom)| {
                let x = inset + right * (destination.width - 2.0 * inset);
                let y = inset + bottom * (destination.height - 2.0 * inset);
                let unit = [
                    x.min(destination.width).max(0.0) / destination.width,
                    y.min(destination.height).max(0.0) / destination.height,
                ];
                let mut vertex = Vertex::textured(
                    Point2::new(destination.x + x, destination.y + y),
                    [
                        near[0] + (far[0] - near[0]) * unit[0],
                        near[1] + (far[1] - near[1]) * unit[1],
                    ],
                );
                vertex.color[3] = alpha;
                vertex
            })
        };
        let start = self.vertices.len();
        let (outer, inner) = (ring(-fringe, 0.0), ring(fringe, 1.0));
        for index in 0..4 {
            let next = (index + 1) % 4;
            self.push_triangle([outer[index], outer[next], inner[next]])?;
            self.push_triangle([outer[index], inner[next], inner[index]])?;
        }
        self.push_triangle([inner[0], inner[1], inner[2]])?;
        self.push_triangle([inner[0], inner[2], inner[3]])?;
        self.finish_range(start)
    }

    /// Follow the curved boundary with concentric contours. A rectangular UV
    /// grid interpolates across the outside of rounded corners (where there is
    /// no refraction), creating diagonal kinks on thin background lines.
    /// This fixed-size mesh is cached, including its optical samples.
    fn refractive_rect_raw(
        &mut self,
        rect: Rect,
        radius: f32,
        source: FloatRect,
        strength: f32,
    ) -> Result<Option<GeometryRange>> {
        let start = self.vertices.len();
        let edge = scarlet_ui_core::glass::glass_bezel(rect, radius);
        let vertex = |p: Point| {
            let sample = scarlet_ui_core::glass::glass_sample(rect, radius, p, strength);
            Vertex::textured(
                Point2::new(p.x * self.scale, p.y * self.scale),
                [
                    (sample.x * self.scale - source.x) / source.width,
                    (sample.y * self.scale - source.y) / source.height,
                ],
            )
        };
        // As round as pixels can show; most glass is small.
        let corner = radius
            .max(0.)
            .min(rect.size.width.min(rect.size.height) * 0.5);
        let steps = contour_steps(corner * self.scale);
        let points = 4 * (steps + 1);
        let half_pixel = 0.5 / self.scale;
        let mut distances = [
            -half_pixel,
            0.,
            half_pixel,
            edge * 0.04,
            edge * 0.12,
            edge * 0.28,
            edge * 0.50,
            edge * 0.75,
            edge,
        ];
        distances.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut rings = [[Vertex::solid(Point2::new(0., 0.)); 100]; 9];
        for (ring, distance) in distances.into_iter().enumerate() {
            for i in 0..points {
                let mut v = vertex(glass_contour_with_steps(rect, radius, distance, i, steps));
                v.color = [(distance * self.scale + 0.5).clamp(0., 1.); 4];
                rings[ring][i] = v;
            }
        }
        let center = vertex(Point::new(
            rect.left() + rect.size.width * 0.5,
            rect.top() + rect.size.height * 0.5,
        ));
        for ring in 0..8 {
            for i in 0..points {
                let next = (i + 1) % points;
                self.push_triangle([rings[ring][i], rings[ring][next], rings[ring + 1][next]])?;
                self.push_triangle([rings[ring][i], rings[ring + 1][next], rings[ring + 1][i]])?;
            }
        }
        for i in 0..points {
            self.push_triangle([rings[8][i], rings[8][(i + 1) % points], center])?;
        }
        self.finish_range(start)
    }

    /// Contour reflection, 24 segments per corner. Colors are already
    /// assigned per vertex and must not be replaced by color_geometry.
    fn glass_rim_raw(
        &mut self,
        rect: Rect,
        radius: f32,
        opacity: f32,
    ) -> Result<Option<GeometryRange>> {
        let start = self.vertices.len();
        let r = radius
            .max(0.0)
            .min(rect.size.width * 0.5)
            .min(rect.size.height * 0.5);
        if r < 1.25 {
            return Ok(None);
        }
        let bezel = scarlet_ui_core::glass::glass_bezel(rect, radius);
        // Keep the three optical layers separate. Signed black/white opacity
        // subtraction can erase the narrow contour on pale backgrounds.
        let mut rings = Vec::new();
        rings
            .try_reserve_exact(18)
            .map_err(|_| Error::FrameTooComplex)?;
        rings.resize(18, [Vertex::solid(Point2::new(0., 0.)); 100]);
        for layer in 0..3 {
            let rgb = if layer == 1 { 1. } else { 0. };
            for i in 0..100 {
                let angle =
                    core::f32::consts::PI * (-1. + (i / 25) as f32 * 0.5 + (i % 25) as f32 / 48.);
                let nx = -libm::cosf(angle);
                let ny = -libm::sinf(angle);
                let near_width = scarlet_ui_core::glass::glass_contour_edge(nx, ny)
                    .0
                    .min(bezel);
                let line_width =
                    scarlet_ui_core::glass::glass_contour_width(nx, self.scale).min(bezel);
                let half_pixel = 0.5 / self.scale;
                let inset = 1. / self.scale;
                let rim_width = (1.25 + 0.50 * nx * nx).min(bezel * 0.10);
                let mut distances = [
                    -half_pixel,
                    0.,
                    half_pixel,
                    near_width * 0.25,
                    near_width * 0.5,
                    near_width,
                    (inset - half_pixel).max(0.),
                    inset,
                    (inset + half_pixel).min(bezel),
                    (inset + rim_width * 0.5).min(bezel),
                    (inset + rim_width).min(bezel),
                    (line_width - half_pixel).max(0.),
                    line_width,
                    (line_width + half_pixel).min(bezel),
                    bezel * 0.16,
                    bezel * 0.4,
                    bezel * 0.7,
                    bezel,
                ];
                distances.sort_by(|a, b| a.partial_cmp(b).unwrap());
                for (ring, d) in distances.into_iter().enumerate() {
                    let p = glass_contour_with_steps(rect, radius, d, i, 24);
                    let (light, near, line) = scarlet_ui_core::glass::glass_surface_layers_at_scale(
                        d.max(0.),
                        nx,
                        ny,
                        bezel,
                        self.scale,
                    );
                    let alpha =
                        [near, light, line][layer] * opacity * (d * self.scale + 0.5).clamp(0., 1.);
                    rings[ring][i] = Vertex {
                        position: [p.x * self.scale, p.y * self.scale],
                        tex_coord: [0.; 2],
                        color: [rgb, rgb, rgb, alpha],
                    };
                }
            }
            for ring in 0..17 {
                for i in 0..100 {
                    let next = (i + 1) % 100;
                    for triangle in [
                        [rings[ring][i], rings[ring][next], rings[ring + 1][next]],
                        [rings[ring][i], rings[ring + 1][next], rings[ring + 1][i]],
                    ] {
                        if triangle.iter().any(|v| v.color[3] > 0.) {
                            self.push_triangle(triangle)?;
                        }
                    }
                }
            }
        }
        self.finish_range(start)
    }

    /// From here on there is glass, which may have to wait for a draw. One that
    /// spans distant places would make the glass at all of them wait.
    pub(crate) fn keep_draws_apart(&mut self) {
        self.apart = true;
    }

    /// Whether `next`, which follows `previous`, can become a part of it.
    pub(crate) fn is_near(&self, previous: GeometryRange, next: GeometryRange) -> bool {
        const FAR: f32 = 32.0;
        if !self.apart {
            return true;
        }
        let middle = next.first_vertex as usize;
        let start = middle - (previous.vertex_count as usize).min(6);
        let end = middle + (next.vertex_count as usize).min(6);
        let span = |axis: usize| {
            let range = |vertices: &[Vertex]| {
                vertices
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| {
                        (low.min(v.position[axis]), high.max(v.position[axis]))
                    })
            };
            let before = range(&self.vertices[start..middle]);
            let after = range(&self.vertices[middle..end]);
            after.0 - before.1 < FAR && before.0 - after.1 < FAR
        };
        span(0) && span(1)
    }

    pub(crate) fn dummy_draw(&mut self) -> Result<GeometryRange> {
        let Some(scissor) = self.effective_scissor() else {
            return Err(Error::InvalidFrame);
        };
        if self.vertices.len().saturating_add(3) > MAX_FRAME_VERTICES {
            self.vertices_needed = Some(self.vertices.len() + 3);
            return Err(Error::FrameTooComplex);
        }
        let first_vertex =
            u32::try_from(self.vertices.len()).map_err(|_| Error::FrameTooComplex)?;
        let point = Point2::new(scissor.x as f32, scissor.y as f32);
        self.vertices.extend_from_slice(&[
            Vertex::solid(point),
            Vertex::solid(point),
            Vertex::solid(point),
        ]);
        Ok(GeometryRange {
            first_vertex,
            vertex_count: 3,
            scissor,
            clip_bounds: self.effective_clip_bounds(),
        })
    }

    fn tessellate_even_odd(&mut self, points: &[Point2]) -> Result<()> {
        let mut edges = Vec::new();
        edges
            .try_reserve(points.len())
            .map_err(|_| Error::FrameTooComplex)?;
        edges.extend(edges_around(points));
        self.tessellate_edges(&edges, None)
    }

    /// Fill between the edges by the even-odd rule. With `seams`, what meets
    /// there can share its points.
    fn tessellate_edges(
        &mut self,
        edges: &[FillEdge],
        mut seams: Option<&mut Seams>,
    ) -> Result<()> {
        #[cfg(test)]
        {
            self.tessellation_work.paths += 1;
        }
        let mut bands = Vec::new();
        bands
            .try_reserve(edges.len())
            .map_err(|_| Error::FrameTooComplex)?;
        bands.extend(edges.iter().map(|edge| edge.start.y));

        // Edge crossings are band boundaries too. Between consecutive
        // boundaries the left-to-right edge order is stable, so pairing
        // crossings produces the exact even-odd interior, including
        // self-intersecting paths.
        // Sweep overlapping Y intervals rather than testing every edge pair.
        // This still considers all possible self-intersections; sampled circles
        // and curves usually have only a few overlapping edges at each height.
        let mut order = Vec::new();
        order
            .try_reserve(edges.len())
            .map_err(|_| Error::FrameTooComplex)?;
        order.extend((0..edges.len()).filter(|&index| {
            let edge = edges[index];
            (edge.start.y - edge.end.y).abs() > 0.0001
        }));
        if order.len() < 2 {
            return Ok(());
        }
        order.sort_unstable_by(|&left, &right| {
            edges[left]
                .minimum_y()
                .partial_cmp(&edges[right].minimum_y())
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| left.cmp(&right))
        });
        let mut active: Vec<usize> = Vec::new();
        active
            .try_reserve(edges.len())
            .map_err(|_| Error::FrameTooComplex)?;
        for &index in &order {
            let minimum = edges[index].minimum_y();
            active.retain(|&other| edges[other].maximum_y() > minimum);
            for &other in &active {
                // Keep the original argument order, including its f32 rounding.
                let (left, right) = (index.min(other), index.max(other));
                #[cfg(test)]
                {
                    self.tessellation_work.intersection_candidates += 1;
                }
                if let Some(y) = edge_intersection_y(edges[left], edges[right]) {
                    bands.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
                    bands.push(y);
                }
            }
            active.push(index);
        }
        bands.sort_by(|left, right| {
            left.partial_cmp(right)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        bands.dedup_by(|left, right| (*left - *right).abs() <= 0.0001);

        let mut crossings: Vec<(f32, usize)> = Vec::new();
        crossings
            .try_reserve(edges.len())
            .map_err(|_| Error::FrameTooComplex)?;
        active.clear();
        let mut next_edge = 0;
        // The part between two edges is one piece for as long as nothing
        // comes between them. Cutting it wherever any other point of the path
        // lies would make the pieces of a long outline grow with the square
        // of its points. By left edge: the right edge and where it starts.
        let mut open: Vec<Option<(usize, f32)>> = Vec::new();
        let mut kept: Vec<bool> = Vec::new();
        let mut open_pairs: Vec<(usize, usize)> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        open.try_reserve(edges.len())
            .map_err(|_| Error::FrameTooComplex)?;
        open.resize(edges.len(), None);
        kept.try_reserve(edges.len())
            .map_err(|_| Error::FrameTooComplex)?;
        kept.resize(edges.len(), false);
        let mut end = 0.0;
        for band in bands.windows(2) {
            let top = band[0];
            let bottom = band[1];
            if bottom - top <= 0.0001 {
                continue;
            }
            let middle = top + (bottom - top) * 0.5;
            crossings.clear();
            while next_edge < order.len() && edges[order[next_edge]].minimum_y() < middle {
                active.push(order[next_edge]);
                next_edge += 1;
            }
            active.retain(|&index| middle < edges[index].maximum_y());
            for &index in &active {
                #[cfg(test)]
                {
                    self.tessellation_work.band_edge_visits += 1;
                }
                crossings.push((edge_x_at(edges[index], middle), index));
            }
            crossings.sort_by(|left, right| {
                left.0
                    .partial_cmp(&right.0)
                    .unwrap_or(core::cmp::Ordering::Equal)
                    // The old stable sort encountered equal Xs in edge order.
                    .then_with(|| left.1.cmp(&right.1))
            });
            // Nearly in order already for the next band.
            active.clear();
            active.extend(crossings.iter().map(|crossing| crossing.1));
            pairs.clear();
            pairs.extend(crossings.chunks_exact(2).map(|pair| (pair[0].1, pair[1].1)));
            if pairs != open_pairs {
                for &(left, right) in &pairs {
                    if let Some((partner, _)) = open[left]
                        && partner == right
                    {
                        kept[left] = true;
                    }
                }
                for &(left, right) in &open_pairs {
                    if !core::mem::take(&mut kept[left])
                        && let Some((_, start)) = open[left].take()
                    {
                        self.fill_between(
                            edges,
                            Piece {
                                left,
                                right,
                                top: start,
                                bottom: end,
                            },
                            &mut seams,
                        )?;
                    }
                }
                for &(left, right) in &pairs {
                    open[left].get_or_insert((right, top));
                }
                core::mem::swap(&mut open_pairs, &mut pairs);
            }
            end = bottom;
        }
        for &(left, _) in &open_pairs {
            if let Some((right, start)) = open[left] {
                self.fill_between(
                    edges,
                    Piece {
                        left,
                        right,
                        top: start,
                        bottom: end,
                    },
                    &mut seams,
                )?;
            }
        }
        Ok(())
    }

    /// Fill what lies between two edges from one height to another.
    fn fill_between(
        &mut self,
        edges: &[FillEdge],
        piece: Piece,
        seams: &mut Option<&mut Seams>,
    ) -> Result<()> {
        let [[top_left, top_right], [bottom_left, bottom_right]] = piece.corners(edges);
        if (top_right.position[0] - top_left.position[0]).abs() <= 0.0001
            && (bottom_right.position[0] - bottom_left.position[0]).abs() <= 0.0001
        {
            return Ok(());
        }
        if let Some(seams) = seams {
            for side in [piece.left, piece.right] {
                let edge = edges[side];
                for y in [piece.top, piece.bottom] {
                    if y > edge.minimum_y() && y < edge.maximum_y() {
                        seams
                            .cuts
                            .try_reserve(1)
                            .map_err(|_| Error::FrameTooComplex)?;
                        seams.cuts.push((side, y));
                    }
                }
            }
            if self.is_transformed() {
                seams
                    .pieces
                    .try_reserve(1)
                    .map_err(|_| Error::FrameTooComplex)?;
                seams.pieces.push(piece);
                return Ok(());
            }
        }
        self.push_triangle([top_left, top_right, bottom_right])?;
        self.push_triangle([top_left, bottom_right, bottom_left])
    }

    /// Fill pieces that are turned later. Pieces above each other then only
    /// fit together with the same points along the side they share.
    fn fill_pieces(&mut self, edges: &[FillEdge], pieces: &[Piece]) -> Result<()> {
        let mut corners: Vec<(f32, f32)> = Vec::new();
        corners
            .try_reserve(pieces.len() * 4)
            .map_err(|_| Error::FrameTooComplex)?;
        for piece in pieces {
            let corner = |vertex: Vertex| (vertex.position[1], vertex.position[0]);
            corners.extend(
                piece
                    .corners(edges)
                    .as_flattened()
                    .iter()
                    .copied()
                    .map(corner),
            );
        }
        corners.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        corners.dedup();
        for piece in pieces {
            let [top, bottom] = piece.corners(edges);
            // The points of the top seen from the last corner below, and those
            // of the bottom seen from the first one above.
            for ([from, to], other) in [(top, bottom[0]), (bottom, top[1])] {
                let y = from.position[1];
                let (left, right) = (from.position[0], to.position[0]);
                let first = corners.partition_point(|corner| *corner <= (y, left));
                let mut last = from;
                for corner in &corners[first..] {
                    if *corner >= (y, right) {
                        break;
                    }
                    let next = from.interpolate(to, (corner.1 - left) / (right - left));
                    let next = Vertex {
                        position: [corner.1, y],
                        ..next
                    };
                    self.push_triangle([last, next, other])?;
                    last = next;
                }
                self.push_triangle([last, to, other])?;
            }
        }
        Ok(())
    }

    fn stroke_segment(&mut self, from: Point2, to: Point2, width: f32) -> Result<()> {
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let length_squared = dx * dx + dy * dy;
        if !length_squared.is_finite() {
            return Err(Error::InvalidFrame);
        }
        let half = width * 0.5;
        if length_squared < 0.000_001 {
            let a = Point2::new(from.x - half, from.y - half);
            let b = Point2::new(from.x + half, from.y - half);
            let c = Point2::new(from.x + half, from.y + half);
            let d = Point2::new(from.x - half, from.y + half);
            self.push_triangle([Vertex::solid(a), Vertex::solid(b), Vertex::solid(c)])?;
            return self.push_triangle([Vertex::solid(a), Vertex::solid(c), Vertex::solid(d)]);
        }
        let inverse_length = inverse_sqrt(length_squared);
        let direction_x = dx * inverse_length;
        let direction_y = dy * inverse_length;
        let normal_x = -dy * inverse_length * half;
        let normal_y = dx * inverse_length * half;
        let start = Point2::new(from.x - direction_x * half, from.y - direction_y * half);
        let end = Point2::new(to.x + direction_x * half, to.y + direction_y * half);
        let a = Point2::new(start.x + normal_x, start.y + normal_y);
        let b = Point2::new(end.x + normal_x, end.y + normal_y);
        let c = Point2::new(end.x - normal_x, end.y - normal_y);
        let d = Point2::new(start.x - normal_x, start.y - normal_y);
        self.push_triangle([Vertex::solid(a), Vertex::solid(b), Vertex::solid(c)])?;
        self.push_triangle([Vertex::solid(a), Vertex::solid(c), Vertex::solid(d)])
    }

    /// Whether all of these can be added with [`Self::push_quad`].
    pub(crate) fn takes_quads(&self, mut rects: impl Iterator<Item = FloatRect>) -> bool {
        let Some(first) = rects.next() else {
            return false;
        };
        let bounds = [first.x, first.y, first.right(), first.bottom()];
        !self.apart
            && !self.is_transformed()
            && self.leaves_uncut(rects.fold(bounds, |bounds, rect| {
                [
                    bounds[0].min(rect.x),
                    bounds[1].min(rect.y),
                    bounds[2].max(rect.right()),
                    bounds[3].max(rect.bottom()),
                ]
            }))
    }

    /// Add a textured rectangle that no clip cuts. `near` and `far` are the
    /// texture coordinates of its first and last corner.
    pub(crate) fn push_quad(
        &mut self,
        rect: FloatRect,
        near: [f32; 2],
        far: [f32; 2],
        color: [f32; 4],
    ) -> Result<()> {
        self.push_quads([0., 0.], &[Quad { rect, near, far }], color)
    }

    /// Add many of them, each relative to `origin`.
    pub(crate) fn push_quads(
        &mut self,
        [x, y]: [f32; 2],
        quads: &[Quad],
        color: [f32; 4],
    ) -> Result<()> {
        self.reserve_vertices(quads.len() * 6)?;
        for quad in quads {
            let Quad { rect, near, far } = *quad;
            let (left, top) = (rect.x + x, rect.y + y);
            let (right, bottom) = (left + rect.width, top + rect.height);
            let corner = |x, y, u, v| Vertex {
                position: [x, y],
                color,
                tex_coord: [u, v],
            };
            let first = corner(left, top, near[0], near[1]);
            let last = corner(right, bottom, far[0], far[1]);
            self.vertices.extend_from_slice(&[
                first,
                corner(right, top, far[0], near[1]),
                last,
                first,
                last,
                corner(left, bottom, near[0], far[1]),
            ]);
        }
        Ok(())
    }

    /// Whether geometry within `bounds` (left, top, right, bottom) reaches the
    /// frame as it is, so that its triangles need no look at the clips.
    fn leaves_uncut(&self, [left, top, right, bottom]: [f32; 4]) -> bool {
        self.scopes.is_empty()
            && self.clip_stack.iter().enumerate().all(|(index, clip)| {
                self.redundant_clip == Some(index)
                    || if clip.contours.is_none() {
                        left >= clip.bounds.x
                            && top >= clip.bounds.y
                            && right <= clip.bounds.right()
                            && bottom <= clip.bounds.bottom()
                    } else {
                        let corners = [Point2::new(left, top), Point2::new(right, bottom)];
                        clip.contains_in_rounded_core(&corners.map(Vertex::solid))
                    }
            })
    }

    fn reserve_vertices(&mut self, count: usize) -> Result<()> {
        let needed = self.vertices.len() + count;
        if needed > MAX_FRAME_VERTICES {
            self.vertices_needed = Some(needed);
            return Err(Error::FrameTooComplex);
        }
        self.vertices
            .try_reserve(count)
            .map_err(|_| Error::FrameTooComplex)
    }

    fn push_triangle(&mut self, mut triangle: [Vertex; 3]) -> Result<()> {
        if !triangle_has_area(&triangle) {
            return Ok(());
        }
        if self.flipped {
            for vertex in &mut triangle {
                vertex.position.swap(0, 1);
            }
        }
        if self.uncut {
            return self.append_triangles([triangle].into_iter());
        }
        // Clip and map a single triangle in place while every clip either
        // contains or excludes it, which is by far the most common case.
        let mut parts: Option<Vec<Vec<Vertex>>> = None;
        let mut end = self.clip_stack.len();
        for level in (0..=self.scopes.len()).rev() {
            let scope = level.checked_sub(1).map(|index| &self.scopes[index]);
            let first = scope.map_or(0, |scope| scope.first_clip);
            for index in first..end {
                if self.redundant_clip == Some(index) {
                    continue;
                }
                let clip = &self.clip_stack[index];
                if parts.is_none() {
                    // Rectangular clips are applied by the GPU scissor. Reject
                    // whole invisible triangles here too, before they spend the
                    // bounded CPU and upload budget. Keep intersecting triangles
                    // unchanged.
                    if clip.excludes(&triangle) {
                        return Ok(());
                    }
                    if clip.contours.is_none() || clip.contains_in_rounded_core(&triangle) {
                        continue;
                    }
                }
                let mut cut = Vec::new();
                for part in parts
                    .take()
                    .unwrap_or_else(|| alloc::vec![Vec::from(triangle)])
                {
                    clip.cut(part, &mut cut)?;
                }
                if cut.is_empty() {
                    return Ok(());
                }
                parts = Some(cut);
            }
            end = first;
            let Some(scope) = scope else { break };
            let map = |vertex: &mut Vertex| {
                let [x, y] = vertex.position;
                let point = scope.map.apply(Point::new(x, y));
                vertex.position = [point.x, point.y];
            };
            match &mut parts {
                Some(parts) => parts.iter_mut().flatten().for_each(map),
                None => triangle.iter_mut().for_each(map),
            }
        }
        let Some(parts) = parts else {
            return self.append_triangles([triangle].into_iter());
        };
        self.append_triangles(parts.iter().flat_map(|part| {
            (1..part.len() - 1).map(move |index| [part[0], part[index], part[index + 1]])
        }))
    }

    /// Add triangles of a finished mesh, mapped to the frame.
    pub(crate) fn append_mapped(
        &mut self,
        vertices: &[Vertex],
        map: Affine,
        scissor: PixelBounds,
    ) -> Result<GeometryRange> {
        let start = self.vertices.len();
        if start + vertices.len() > MAX_FRAME_VERTICES {
            self.vertices_needed = Some(start + vertices.len());
            return Err(Error::FrameTooComplex);
        }
        self.vertices
            .try_reserve(vertices.len())
            .map_err(|_| Error::FrameTooComplex)?;
        self.vertices.extend(vertices.iter().map(|vertex| {
            let [x, y] = vertex.position;
            let point = map.apply(Point::new(x, y));
            Vertex {
                position: [point.x, point.y],
                ..*vertex
            }
        }));
        Ok(GeometryRange {
            first_vertex: u32::try_from(start).map_err(|_| Error::FrameTooComplex)?,
            vertex_count: u32::try_from(vertices.len()).map_err(|_| Error::FrameTooComplex)?,
            scissor,
            clip_bounds: FloatRect::new(
                scissor.x as f32,
                scissor.y as f32,
                scissor.width as f32,
                scissor.height as f32,
            ),
        })
    }

    fn append_triangles(&mut self, triangles: impl Iterator<Item = [Vertex; 3]>) -> Result<()> {
        for triangle in triangles.filter(triangle_has_area) {
            if self.vertices.len() + 3 > MAX_FRAME_VERTICES {
                self.vertices_needed = Some(self.vertices.len() + 3);
                return Err(Error::FrameTooComplex);
            }
            self.vertices
                .try_reserve(3)
                .map_err(|_| Error::FrameTooComplex)?;
            self.vertices.extend_from_slice(&triangle);
        }
        Ok(())
    }

    pub(crate) fn finish_range(&self, start: usize) -> Result<Option<GeometryRange>> {
        let count = self.vertices.len().saturating_sub(start);
        if count == 0 {
            return Ok(None);
        }
        let Some(scissor) = self.effective_scissor() else {
            return Ok(None);
        };
        Ok(Some(GeometryRange {
            first_vertex: u32::try_from(start).map_err(|_| Error::FrameTooComplex)?,
            vertex_count: u32::try_from(count).map_err(|_| Error::FrameTooComplex)?,
            scissor,
            clip_bounds: self.effective_clip_bounds(),
        }))
    }

    /// The rectangular clips over new geometry, in physical pixels, before
    /// they are rounded to whole pixels. The clips that the scissor sees.
    pub(crate) fn effective_clip_bounds(&self) -> FloatRect {
        let end = self
            .scopes
            .first()
            .map_or(self.clip_stack.len(), |scope| scope.first_clip);
        let mut bounds = NO_CLIP_BOUNDS;
        for clip in &self.clip_stack[..end] {
            match bounds.intersect(clip.bounds) {
                Some(intersected) => bounds = intersected,
                None => return FloatRect::new(0.0, 0.0, 0.0, 0.0),
            }
        }
        bounds
    }

    /// Pixels of the frame that can be painted. Clips inside a transform are
    /// applied to the geometry instead.
    pub(crate) fn effective_scissor(&self) -> Option<PixelBounds> {
        let mut bounds = self.render_bounds;
        let end = self
            .scopes
            .first()
            .map_or(self.clip_stack.len(), |scope| scope.first_clip);
        for clip in &self.clip_stack[..end] {
            bounds = bounds.intersect(clip.bounds)?;
        }
        pixel_bounds(bounds, self.frame_width, self.frame_height)
    }
}

/// Left, top, right and bottom.
fn polygon_bounds(points: impl Iterator<Item = Point2>) -> [f32; 4] {
    points.fold(
        [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
        |bounds, point| {
            [
                bounds[0].min(point.x),
                bounds[1].min(point.y),
                bounds[2].max(point.x),
                bounds[3].max(point.y),
            ]
        },
    )
}

/// The pixel that an area begins in. One that only a rounding error reaches is
/// not a part of it.
pub(crate) fn floor_pixel(value: f32) -> f32 {
    on_pixel(value)
        .unwrap_or_else(|| libm::floorf(value))
        .max(0.0)
}

/// The end of the last pixel that an area reaches.
pub(crate) fn ceil_pixel(value: f32) -> f32 {
    on_pixel(value)
        .unwrap_or_else(|| libm::ceilf(value))
        .max(0.0)
}

fn pixel_bounds(rect: FloatRect, frame_width: u32, frame_height: u32) -> Option<PixelBounds> {
    if rect.is_empty() {
        return None;
    }
    let left = floor_pixel(rect.x) as u32;
    let top = floor_pixel(rect.y) as u32;
    let right = ceil_pixel(rect.right()) as u32;
    let bottom = ceil_pixel(rect.bottom()) as u32;
    let left = left.min(frame_width);
    let top = top.min(frame_height);
    let right = right.min(frame_width);
    let bottom = bottom.min(frame_height);
    if right <= left || bottom <= top {
        None
    } else {
        Some(PixelBounds {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }
}

fn rounded_rect_points(rect: FloatRect, radius: f32) -> Vec<Point2> {
    if radius <= 0.0 {
        return alloc::vec![
            Point2::new(rect.x, rect.y),
            Point2::new(rect.right(), rect.y),
            Point2::new(rect.right(), rect.bottom()),
            Point2::new(rect.x, rect.bottom()),
        ];
    }
    let segments = curve_segments(radius);
    rounded_rect_points_with_segments(rect, radius, segments)
}

// Keep the chord error below approximately one eighth of a device pixel.
fn curve_segments(radius: f32) -> usize {
    (libm::ceilf(core::f32::consts::FRAC_PI_2 * libm::sqrtf(radius.max(0.0))) as usize)
        .max(((radius * 0.5) as usize).clamp(4, 16))
        .clamp(4, 64)
}

fn rounded_inset_points(rect: FloatRect, radius: f32, inset: f32, segments: usize) -> Vec<Point2> {
    rounded_rect_points_with_segments(
        FloatRect::new(
            rect.x + inset,
            rect.y + inset,
            rect.width - 2.0 * inset,
            rect.height - 2.0 * inset,
        ),
        (radius - inset).max(0.0),
        segments,
    )
}

/// Arcs begin and end exactly beside, above or below their centers, and centers
/// never pass each other. Otherwise the arcs of a capsule could meet with a tiny
/// edge that goes backwards, and a clip has nothing inside of such an edge.
fn rounded_rect_points_with_segments(rect: FloatRect, radius: f32, segments: usize) -> Vec<Point2> {
    let (left, top) = (rect.x + radius, rect.y + radius);
    let right = (rect.right() - radius).max(left);
    let bottom = (rect.bottom() - radius).max(top);
    // The center, and the directions to where the arc begins and ends.
    let arcs = [
        (left, top, [-1.0, 0.0], [0.0, -1.0]),
        (right, top, [0.0, -1.0], [1.0, 0.0]),
        (right, bottom, [1.0, 0.0], [0.0, 1.0]),
        (left, bottom, [0.0, 1.0], [-1.0, 0.0]),
    ];
    let mut points = Vec::new();
    let _ = points.try_reserve(segments.saturating_add(1).saturating_mul(4));
    for (center_x, center_y, start, end) in arcs {
        for index in 0..=segments {
            let (from, to) = if index == 0 {
                (1.0, 0.0)
            } else if index == segments {
                (0.0, 1.0)
            } else {
                let angle = core::f32::consts::FRAC_PI_2 * index as f32 / segments as f32;
                (cosine(angle), sine(angle))
            };
            points.push(Point2::new(
                center_x + radius * (from * start[0] + to * end[0]),
                center_y + radius * (from * start[1] + to * end[1]),
            ));
        }
    }
    points
}

/// The part of a convex polygon inside another one.
///
/// Polygons that share an edge, and clips that do, are cut at exactly the same
/// points. A difference in the last bit would leave pixels between them empty.
fn clip_to_convex_polygon(vertices: &[Vertex], clip: &[Point2]) -> Result<Vec<Vertex>> {
    if vertices.len() < 3 || clip.len() < 3 {
        return Ok(Vec::new());
    }
    let orientation = if signed_area(clip) >= 0.0 { 1.0 } else { -1.0 };
    let mut input = Vec::from(vertices);
    let mut output = Vec::new();
    output
        .try_reserve(vertices.len().saturating_add(clip.len()))
        .map_err(|_| Error::FrameTooComplex)?;
    for edge_index in 0..clip.len() {
        let edge_start = clip[edge_index];
        let edge_end = clip[(edge_index + 1) % clip.len()];
        // Capsule arcs meet at the same point. Floating-point trig can leave
        // a tiny reversed edge which otherwise clips away half the capsule.
        if points_near(edge_start, edge_end) {
            continue;
        }
        if input.is_empty() {
            break;
        }
        output.clear();
        let (edge_start, edge_end, orientation) =
            if (edge_start.x, edge_start.y) <= (edge_end.x, edge_end.y) {
                (edge_start, edge_end, orientation)
            } else {
                (edge_end, edge_start, -orientation)
            };
        let mut previous = input[input.len() - 1];
        let mut previous_distance =
            edge_distance(edge_start, edge_end, previous.point(), orientation);
        for current in input.iter().copied() {
            let current_distance =
                edge_distance(edge_start, edge_end, current.point(), orientation);
            let previous_inside = previous_distance >= -0.0001;
            let current_inside = current_distance >= -0.0001;
            if previous_inside != current_inside {
                let [(from, start), (to, end)] = if previous.position <= current.position {
                    [(previous, previous_distance), (current, current_distance)]
                } else {
                    [(current, current_distance), (previous, previous_distance)]
                };
                let denominator = start - end;
                if denominator.abs() > f32::EPSILON {
                    let amount = (start / denominator).clamp(0.0, 1.0);
                    output.push(from.interpolate(to, amount));
                }
            }
            if current_inside {
                output.push(current);
            }
            previous = current;
            previous_distance = current_distance;
        }
        core::mem::swap(&mut input, &mut output);
    }
    Ok(input)
}

fn edge_distance(start: Point2, end: Point2, point: Point2, orientation: f32) -> f32 {
    ((end.x - start.x) * (point.y - start.y) - (end.y - start.y) * (point.x - start.x))
        * orientation
}

fn signed_area(points: &[Point2]) -> f32 {
    let mut area = 0.0;
    for index in 0..points.len() {
        let current = points[index];
        let next = points[(index + 1) % points.len()];
        area += current.x * next.y - next.x * current.y;
    }
    area * 0.5
}

fn edge_x_at(edge: FillEdge, y: f32) -> f32 {
    if y == edge.end.y {
        return edge.end.x;
    }
    let amount = (y - edge.start.y) / (edge.end.y - edge.start.y);
    edge.start.x + (edge.end.x - edge.start.x) * amount
}

fn edge_intersection_y(left: FillEdge, right: FillEdge) -> Option<f32> {
    let left_dx = left.end.x - left.start.x;
    let left_dy = left.end.y - left.start.y;
    let right_dx = right.end.x - right.start.x;
    let right_dy = right.end.y - right.start.y;
    let denominator = left_dx * right_dy - left_dy * right_dx;
    if denominator.abs() <= 0.0001 {
        return None;
    }
    let offset_x = right.start.x - left.start.x;
    let offset_y = right.start.y - left.start.y;
    let left_amount = (offset_x * right_dy - offset_y * right_dx) / denominator;
    let right_amount = (offset_x * left_dy - offset_y * left_dx) / denominator;
    if left_amount <= 0.0001
        || left_amount >= 0.9999
        || right_amount <= 0.0001
        || right_amount >= 0.9999
    {
        return None;
    }
    Some(left.start.y + left_dy * left_amount)
}

fn edges_around(points: &[Point2]) -> impl Iterator<Item = FillEdge> + '_ {
    let next = points.iter().cycle().skip(1);
    points.iter().zip(next).map(|(&a, &b)| FillEdge::new(a, b))
}

/// Whether every edge is horizontal or vertical.
fn is_upright(points: &[Point2], closed: bool) -> bool {
    let ends = if closed { points.first() } else { None };
    let next = points.iter().skip(1).chain(ends);
    points
        .iter()
        .zip(next)
        .all(|(a, b)| a.x == b.x || a.y == b.y)
}

fn points_near(left: Point2, right: Point2) -> bool {
    (left.x - right.x).abs() <= 0.0001 && (left.y - right.y).abs() <= 0.0001
}

fn inverse_sqrt(value: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    let mut estimate = if value >= 1.0 { value } else { 1.0 };
    for _ in 0..8 {
        estimate = 0.5 * (estimate + value / estimate);
    }
    1.0 / estimate
}

fn sine(angle: f32) -> f32 {
    libm::sinf(angle)
}

fn cosine(angle: f32) -> f32 {
    libm::cosf(angle)
}

#[cfg(test)]
mod soft_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_shapes_end_like_shapes_checked_triangle_by_triangle() {
        let frame = FloatRect::new(0., 0., 200., 200.);
        let tex = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let numbers = |vertices: &[Vertex]| {
            (vertices.iter())
                .flat_map(|v| [&v.position[..], &v.color, &v.tex_coord].concat())
                .map(f32::to_bits)
                .collect::<Vec<_>>()
        };
        let (mut whole, mut checked) = (0, 0);
        for clip in [0., 12.] {
            for x in 0..24 {
                for y in [2., 11.5, 30., 58., 90., 130.] {
                    let mut tess = Tessellator::new(1000, 200, 200, frame).unwrap();
                    tess.push_clip(Rect::from_xywh(0., 0., 150., 150.), 0.)
                        .unwrap();
                    tess.push_clip(Rect::from_xywh(10., 10., 100., 60.), clip)
                        .unwrap();
                    let rect = Rect::from_xywh(x as f32 * 5.5, y, 22., 9.);
                    let bounds = FloatRect::from_logical(rect, 1.);
                    let at = [bounds.x, bounds.y, bounds.right(), bounds.bottom()];
                    if tess.leaves_uncut(at) {
                        whole += 1;
                    } else {
                        checked += 1;
                    }
                    let shape = tess.shape(rect, 4., 0, 0.).unwrap();
                    let mut expected = Tessellator::new(1000, 200, 200, frame).unwrap();
                    expected.clip_stack = core::mem::take(&mut tess.clip_stack);
                    for triangle in shape.chunks_exact(3) {
                        let mut triangle = [triangle[0], triangle[1], triangle[2]];
                        for vertex in &mut triangle {
                            vertex.position[0] += rect.left();
                            vertex.position[1] += rect.top();
                        }
                        expected.push_triangle(triangle).unwrap();
                    }
                    let corners = [
                        (at[0], at[1]),
                        (at[2], at[1]),
                        (at[2], at[3]),
                        (at[0], at[3]),
                    ];
                    let corner = |i: usize| {
                        Vertex::textured(Point2::new(corners[i].0, corners[i].1), tex[i])
                    };
                    for triangle in [[0, 1, 2], [0, 2, 3]] {
                        expected.push_triangle(triangle.map(corner)).unwrap();
                    }
                    tess.clip_stack = core::mem::take(&mut expected.clip_stack);
                    tess.fill_rounded_rect(rect, 4.).unwrap();
                    tess.textured_rect(bounds, tex).unwrap();
                    assert_eq!(numbers(&tess.vertices), numbers(&expected.vertices));
                }
            }
        }
        assert!(whole > 20 && checked > 20, "{whole} {checked}");
    }

    // Frozen pre-sweep implementation: an independent oracle for band boundaries,
    // edge tie ordering, and the resulting clipped triangles.
    fn reference_tessellate(tess: &mut Tessellator, points: &[Point2]) -> Result<()> {
        let mut edges = Vec::new();
        let mut bands = Vec::new();
        edges
            .try_reserve(points.len())
            .map_err(|_| Error::FrameTooComplex)?;
        bands
            .try_reserve(points.len())
            .map_err(|_| Error::FrameTooComplex)?;
        for index in 0..points.len() {
            let start = points[index];
            let end = points[(index + 1) % points.len()];
            bands.push(start.y);
            if (start.y - end.y).abs() > 0.0001 {
                edges.push(FillEdge::new(start, end));
            }
        }
        if edges.len() < 2 {
            return Ok(());
        }

        // Edge crossings are band boundaries too. Between consecutive
        // boundaries the left-to-right edge order is stable, so pairing
        // crossings produces the exact even-odd interior, including
        // self-intersecting paths.
        for left in 0..edges.len() {
            for right in left + 1..edges.len() {
                if let Some(y) = edge_intersection_y(edges[left], edges[right]) {
                    bands.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
                    bands.push(y);
                }
            }
        }
        bands.sort_by(|left, right| {
            left.partial_cmp(right)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        bands.dedup_by(|left, right| (*left - *right).abs() <= 0.0001);

        let mut crossings: Vec<(f32, usize)> = Vec::new();
        for band in bands.windows(2) {
            let top = band[0];
            let bottom = band[1];
            if bottom - top <= 0.0001 {
                continue;
            }
            let middle = top + (bottom - top) * 0.5;
            crossings.clear();
            for (index, edge) in edges.iter().copied().enumerate() {
                let minimum = edge.start.y.min(edge.end.y);
                let maximum = edge.start.y.max(edge.end.y);
                if middle > minimum && middle < maximum {
                    crossings
                        .try_reserve(1)
                        .map_err(|_| Error::FrameTooComplex)?;
                    crossings.push((edge_x_at(edge, middle), index));
                }
            }
            crossings.sort_by(|left, right| {
                left.0
                    .partial_cmp(&right.0)
                    .unwrap_or(core::cmp::Ordering::Equal)
            });
            for pair in crossings.chunks_exact(2) {
                let left = edges[pair[0].1];
                let right = edges[pair[1].1];
                let left_top = edge_x_at(left, top);
                let left_bottom = edge_x_at(left, bottom);
                let right_top = edge_x_at(right, top);
                let right_bottom = edge_x_at(right, bottom);
                if (right_top - left_top).abs() <= 0.0001
                    && (right_bottom - left_bottom).abs() <= 0.0001
                {
                    continue;
                }
                let top_left = Point2::new(left_top, top);
                let top_right = Point2::new(right_top, top);
                let bottom_right = Point2::new(right_bottom, bottom);
                let bottom_left = Point2::new(left_bottom, bottom);
                tess.push_triangle([
                    Vertex::solid(top_left),
                    Vertex::solid(top_right),
                    Vertex::solid(bottom_right),
                ])?;
                tess.push_triangle([
                    Vertex::solid(top_left),
                    Vertex::solid(bottom_right),
                    Vertex::solid(bottom_left),
                ])?;
            }
        }
        Ok(())
    }

    fn path_test_tessellator(scale: u32, clip: usize) -> Tessellator {
        let mut tess =
            Tessellator::new(scale, 1200, 1200, FloatRect::new(0., 0., 1200., 1200.)).unwrap();
        if clip != 0 {
            tess.push_clip(
                Rect::from_xywh(45.25, 40.125, 100.5, 104.25),
                if clip == 2 { 23.75 } else { 0. },
            )
            .unwrap();
            tess.push_clip(Rect::from_xywh(30.125, 55.5, 120.75, 100.), 0.)
                .unwrap();
        }
        tess
    }

    impl Tessellator {
        /// Fill without antialiased edges.
        pub(super) fn fill_sharp(&mut self, path: &[Point]) -> Option<GeometryRange> {
            let mut points: Vec<Point2> = path
                .iter()
                .map(|p| Point2::new(p.x * self.scale, p.y * self.scale))
                .collect();
            points.dedup_by(|a, b| points_near(*a, *b));
            if points.len() > 2 && points_near(points[0], points[points.len() - 1]) {
                points.pop();
            }
            let start = self.vertices.len();
            if points.len() > 2 {
                self.tessellate_even_odd(&points).unwrap();
            }
            self.finish_range(start).unwrap()
        }
    }

    fn assert_path_matches_reference(path: &[Point], scale: u32, origin: Point, clip: usize) {
        let path = path
            .iter()
            .map(|p| Point::new(p.x + origin.x, p.y + origin.y))
            .collect::<Vec<_>>();
        let mut actual = path_test_tessellator(scale, clip);
        let result = actual.fill_sharp(&path);
        let mut expected = path_test_tessellator(scale, clip);
        let mut points = Vec::new();
        for point in &path {
            let point = Point2::new(point.x * expected.scale, point.y * expected.scale);
            if points.last().is_none_or(|last| !points_near(*last, point)) {
                points.push(point);
            }
        }
        if points.len() > 2 && points_near(points[0], points[points.len() - 1]) {
            points.pop();
        }
        if points.len() >= 3 {
            reference_tessellate(&mut expected, &points).unwrap();
        }
        assert_eq!(result.is_some(), !expected.vertices.is_empty());
        assert!(
            actual.vertices.len() <= expected.vertices.len() + 12,
            "{} instead of {}",
            actual.vertices.len(),
            expected.vertices.len()
        );
        // The pieces differ, what they cover together must not. The sum also
        // finds pieces that overlap.
        let coverage = |vertices: &[Vertex], x: f32, y: f32| {
            let (mut sum, mut edge) = (0.0, false);
            for [a, b, c] in vertices.as_chunks::<3>().0 {
                let side = |from: &Vertex, to: &Vertex| {
                    let [dx, dy] = [0, 1].map(|axis| to.position[axis] - from.position[axis]);
                    let area = dx * (y - from.position[1]) - dy * (x - from.position[0]);
                    (area, area / (dx * dx + dy * dy).sqrt().max(1e-6))
                };
                let sides = [side(b, c), side(c, a), side(a, b)];
                let near = |sign: f32| sides.iter().all(|side| side.1 * sign > -0.02);
                if !near(1.) && !near(-1.) {
                    continue;
                }
                edge |= sides.iter().any(|side| side.1.abs() < 0.02);
                let area: f32 = sides.iter().map(|side| side.0).sum();
                sum += [a, b, c]
                    .iter()
                    .zip(sides)
                    .map(|(vertex, side)| vertex.color[3] * side.0 / area)
                    .sum::<f32>();
            }
            (!edge).then_some(sum)
        };
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for point in &points {
            for (axis, value) in [point.x, point.y].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
        // Triangles are only cut where the scissor of the draw does not do it.
        let Some(scissor) = result.map(|range| range.scissor) else {
            return;
        };
        // Whether a triangle reaches into a pixel that a clip covers in part
        // depends on the triangle, so leave out the pixels along the scissor.
        low[0] = low[0].max(scissor.x as f32 + 1.);
        low[1] = low[1].max(scissor.y as f32 + 1.);
        high[0] = high[0].min((scissor.x + scissor.width) as f32 - 1.);
        high[1] = high[1].min((scissor.y + scissor.height) as f32 - 1.);
        if high[0] <= low[0] || high[1] <= low[1] {
            return;
        }
        let mut compared = 0;
        for index in 0..240 {
            let at = |axis: usize, ratio: f32| {
                let part = (index as f32 * ratio + 0.5) % 1.0;
                low[axis] + (high[axis] - low[axis]) * part
            };
            let (x, y) = (at(0, 0.754_877_7), at(1, 0.569_840_3));
            if let (Some(a), Some(b)) = (
                coverage(&actual.vertices, x, y),
                coverage(&expected.vertices, x, y),
            ) {
                compared += 1;
                assert!(
                    (a - b).abs() < 0.02,
                    "{a} instead of {b} at ({x}, {y}), scale={scale}, origin={origin:?}, clip={clip}, path={path:?}"
                );
            }
        }
        assert!(
            compared > 100 || high[0] - low[0] < 1. || high[1] - low[1] < 1.,
            "{compared}"
        );
    }

    #[test]
    fn a_long_outline_needs_pieces_for_its_points_and_not_for_their_square() {
        // Six rings joined by bridges that are walked back, as a gauge is drawn.
        let rings = (0..6)
            .flat_map(|ring| {
                let radius = 20. + 8. * ring as f32;
                (0..=200).map(move |step| {
                    let angle = core::f32::consts::TAU * step as f32 / 200. + 0.1 * ring as f32;
                    Point::new(
                        90. + radius * libm::cosf(angle),
                        90. + radius * libm::sinf(angle),
                    )
                })
            })
            .collect::<Vec<_>>();
        let mut path = rings.clone();
        path.extend((1..6).rev().map(|ring| rings[ring * 201]));
        assert_path_matches_reference(&path, 1000, Point::ZERO, 0);
        let mut tess = path_test_tessellator(1000, 0);
        tess.fill_path(&path).unwrap().unwrap();
        // Two triangles for each point, and some where edges cross.
        let count = tess.vertices().len();
        std::eprintln!("{} points: {count} vertices", path.len());
        assert!(count < path.len() * 6 * 3 / 2, "{count}");
    }

    fn sampled_path(count: usize, f: impl Fn(f32) -> Point) -> Vec<Point> {
        (0..count)
            .map(|i| f(core::f32::consts::TAU * i as f32 / count as f32))
            .collect()
    }

    #[test]
    fn a_soft_clip_leaves_no_gap_between_the_triangles_of_a_quad() {
        let mut tessellator =
            Tessellator::new(1000, 256, 256, FloatRect::new(0., 0., 256., 256.)).unwrap();
        tessellator
            .push_clip(Rect::from_xywh(10.25, 20.5, 201.3, 150.7), 17.)
            .unwrap();
        let quad = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        for offset in 0..40 {
            let offset = offset as f32 * -1.37;
            let first = tessellator.vertices().len();
            tessellator
                .textured_rect(FloatRect::new(offset, offset, 256., 256.), quad)
                .unwrap()
                .unwrap();
            // Points on the diagonal belong to both triangles.
            let mut points = std::collections::BTreeMap::new();
            for triangle in tessellator.vertices()[first..].chunks(3) {
                let side = triangle
                    .iter()
                    .map(|vertex| vertex.position[0] - vertex.position[1])
                    .sum::<f32>()
                    > 0.;
                for vertex in triangle {
                    let [x, y] = vertex.position;
                    if (x - y).abs() < 0.001 {
                        let sides = points
                            .entry((x.to_bits(), y.to_bits()))
                            .or_insert([false; 2]);
                        sides[side as usize] = true;
                    }
                }
            }
            assert!(points.len() >= 2);
            assert!(points.values().all(|sides| *sides == [true; 2]), "{offset}");
        }
    }

    #[test]
    fn scanline_sweep_matches_original_artwork_and_even_odd_intersections() {
        let polygon = |points: &[(f32, f32)]| {
            points
                .iter()
                .map(|&(x, y)| Point::new(x, y))
                .collect::<Vec<_>>()
        };
        let mut paths = alloc::vec![
            polygon(&[(20., 20.), (140., 20.), (140., 140.), (20., 140.)]),
            polygon(&[(20., 20.), (140., 140.), (20., 140.), (140., 20.)]),
            // Retraced bridge connects an outer contour to a hole.
            polygon(&[
                (20., 20.),
                (140., 20.),
                (140., 140.),
                (20., 140.),
                (20., 20.),
                (50., 50.),
                (50., 110.),
                (110., 110.),
                (110., 50.),
                (50., 50.),
                (20., 20.),
            ]),
            // Coincident edges must still cancel in the even-odd rule.
            polygon(&[
                (20., 20.),
                (140., 20.),
                (140., 140.),
                (20., 140.),
                (20., 20.),
                (140., 20.),
                (140., 140.),
                (20., 140.),
            ]),
            polygon(&[(20., 40.), (80., 40.00005), (140., 40.0002), (80., 80.)]),
            polygon(&[(20., 20.), (20., 20.), (140., 20.), (80., 140.), (20., 20.)]),
            polygon(&[(20., 20.), (80., 80.), (140., 140.)]),
            sampled_path(48, |a| Point::new(
                80. + 50. * libm::cosf(a),
                80. + 50. * libm::sinf(a)
            )),
            sampled_path(48, |a| Point::new(
                80. + 60. * libm::cosf(a),
                80. + 25. * libm::sinf(a)
            )),
            sampled_path(60, |a| {
                let r = 50. * (0.76 + 0.24 * libm::cosf(5. * a));
                Point::new(80. + r * libm::cosf(a + 0.2), 80. + r * libm::sinf(a + 0.2))
            }),
            sampled_path(48, |a| {
                let s = libm::sinf(a);
                let h = 13. * libm::cosf(a)
                    - 5. * libm::cosf(2. * a)
                    - 2. * libm::cosf(3. * a)
                    - libm::cosf(4. * a);
                Point::new(80. + 50. * s * s * s, 80. - 50. * h / 16.)
            }),
        ];
        let pentagon = sampled_path(5, |a| {
            Point::new(80. + 60. * libm::cosf(a), 80. + 60. * libm::sinf(a))
        });
        paths.push([0, 2, 4, 1, 3].map(|i| pentagon[i]).to_vec());
        for path in &paths {
            for reverse in [false, true] {
                let mut path = path.clone();
                if reverse {
                    path.reverse();
                }
                for scale in [1000, 1250, 1333, 2000, 3000] {
                    for origin in [
                        Point::ZERO,
                        Point::new(0.25, 0.5),
                        Point::new(-13.125, 17.75),
                    ] {
                        for clip in 0..3 {
                            assert_path_matches_reference(&path, scale, origin, clip);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scanline_sweep_matches_original_for_unordered_and_coincident_edges() {
        let mut seed = 0x1234_5678_u32;
        let mut coordinate = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            30. + (seed % 800) as f32 / 8.
        };
        for count in 3..=32 {
            for _ in 0..4 {
                let path = (0..count)
                    .map(|_| Point::new(coordinate(), coordinate()))
                    .collect::<Vec<_>>();
                for scale in [1000, 1333] {
                    assert_path_matches_reference(&path, scale, Point::new(0.25, -0.125), 0);
                    assert_path_matches_reference(&path, scale, Point::new(-3.75, 2.5), 2);
                }
            }
        }
    }

    #[test]
    fn sampled_circle_sweep_avoids_quadratic_candidate_scans() {
        let path = sampled_path(48, |a| {
            Point::new(80. + 30. * libm::cosf(a), 80. + 30. * libm::sinf(a))
        });
        let mut tess = path_test_tessellator(2000, 0);
        tess.fill_path(&path).unwrap().unwrap();
        let work = &tess.tessellation_work;
        assert_eq!(work.paths, 1);
        assert!(work.intersection_candidates <= path.len() * 3);
        assert!(work.band_edge_visits <= path.len() * 3);
        assert!(work.intersection_candidates * 4 < path.len() * (path.len() - 1) / 2);
        std::eprintln!(
            "48-point circle: intersection candidates={}, active band edges={} (old pair checks={})",
            work.intersection_candidates,
            work.band_edge_visits,
            path.len() * (path.len() - 1) / 2,
        );
    }

    #[test]
    fn offscreen_paths_skip_tessellation_but_still_validate_all_coordinates() {
        let path = [
            Point::new(400., 400.),
            Point::new(440., 400.),
            Point::new(420., 440.),
        ];
        for clip in [false, true] {
            let mut tess =
                Tessellator::new(1000, 1200, 1200, FloatRect::new(10., 10., 100., 100.)).unwrap();
            if clip {
                tess.push_clip(Rect::from_xywh(20., 20., 40., 40.), 12.)
                    .unwrap();
            }
            assert!(tess.fill_path(&path).unwrap().is_none());
            assert_eq!(tess.tessellation_work.paths, 0);
            assert!(tess.vertices.is_empty());
            let mut invalid = path;
            invalid[2].x = f32::NAN;
            assert!(matches!(tess.fill_path(&invalid), Err(Error::InvalidFrame)));
        }
        let mut tess =
            Tessellator::new(1000, 1200, 1200, FloatRect::new(10., 10., 100., 100.)).unwrap();
        let crossing = [
            Point::new(109.75, 30.),
            Point::new(115., 25.),
            Point::new(115., 35.),
        ];
        assert!(tess.fill_path(&crossing).unwrap().is_some());
        assert_eq!(tess.tessellation_work.paths, 1);
    }

    #[test]
    fn full_frame_path_recording_keeps_geometry_for_later_translation() {
        for scale in [1000, 2000] {
            let side = 100 * scale / 1000;
            let full = FloatRect::new(0., 0., side as f32, side as f32);
            let mut tess = Tessellator::new(scale, side, side, full).unwrap();
            let path = [
                Point::new(20., 20.),
                Point::new(40., 20.),
                Point::new(30., 40.),
            ];
            assert!(tess.fill_path(&path).unwrap().is_some());
            for offset in [-100., 100.] {
                let outside = path.map(|p| Point::new(p.x + offset, p.y));
                assert!(tess.fill_path(&outside).unwrap().is_some());
            }
            assert_eq!(tess.tessellation_work.paths, 3);

            // An explicit local clip moves with the recording, so omitted paths
            // cannot become visible after translation.
            tess.push_clip(Rect::from_xywh(0., 0., 100., 100.), 0.)
                .unwrap();
            for offset in [-100., 100.] {
                let outside = path.map(|p| Point::new(p.x + offset, p.y));
                assert!(tess.fill_path(&outside).unwrap().is_none());
            }
            assert_eq!(tess.tessellation_work.paths, 3);
        }
    }

    #[test]
    fn fully_clipped_shapes_do_not_generate_or_evict_cached_meshes() {
        let mut tessellator =
            Tessellator::new(2000, 200, 200, FloatRect::new(0., 0., 200., 200.)).unwrap();
        for row in 0..100 {
            assert!(
                tessellator
                    .fill_rounded_rect(
                        Rect::from_xywh(10., 200. + row as f32 * 20., 80., 10.),
                        2. + row as f32,
                    )
                    .unwrap()
                    .is_none()
            );
        }
        assert!(tessellator.shape_cache.entries.is_empty());
        assert!(
            tessellator
                .fill_rounded_rect(Rect::from_xywh(10., 99.75, 80., 10.), 4.)
                .unwrap()
                .is_some(),
            "the visible edge's antialiasing must survive"
        );
    }

    #[test]
    fn translated_capsule_clip_preserves_both_halves() {
        let mut tess =
            Tessellator::new(1000, 400, 120, FloatRect::new(0.0, 0.0, 400.0, 120.0)).unwrap();
        tess.push_clip(Rect::from_xywh(123.25, 24.0, 122.0, 36.0), 18.0)
            .unwrap();
        for x in [130.0, 180.0, 230.0] {
            let range = tess
                .fill_rounded_rect(Rect::from_xywh(x, 35.0, 3.0, 3.0), 0.0)
                .unwrap()
                .unwrap();
            assert!(
                range.vertex_count >= 6,
                "capsule must retain interior at {x}"
            );
        }
    }

    #[test]
    fn a_capsule_far_from_the_origin_keeps_what_is_in_its_halves() {
        // One step of a coordinate beyond 1024 is larger than what counts as the
        // same point near the origin.
        let bounds = FloatRect::new(0.0, 0.0, 8192.0, 8192.0);
        let mut lost = 0;
        for step in 0..4000 {
            let part = step as f32;
            let (x, y) = (700.0 + part * 0.137, 500.0 + part * 0.731);
            let (long, short) = (66.0 + part * 0.0031, 52.0 + part * 0.0017);
            for (width, height) in [(long, short), (short, long), (short, short)] {
                let mut tess = Tessellator::new(2000, 8192, 8192, bounds).unwrap();
                tess.push_clip(Rect::from_xywh(x, y, width, height), 1000.0)
                    .unwrap();
                let middle = Point2::new(2.0 * x + width, 2.0 * y + height);
                let along = if width > height {
                    [30.0, 0.0]
                } else {
                    [0.0, 30.0]
                };
                for side in [-1.0, 1.0] {
                    let glyph = FloatRect::new(
                        middle.x + side * along[0] - 4.0,
                        middle.y + side * along[1] - 4.0,
                        8.0,
                        8.0,
                    );
                    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
                    lost += usize::from(tess.textured_rect(glyph, uv).unwrap().is_none());
                }
            }
        }
        assert_eq!(lost, 0);
    }

    #[test]
    fn the_middle_of_a_shadow_is_filled_once_and_as_dark_as_its_layers() {
        // What shows of white after all triangles that cover a point.
        let through = |vertices: &[Vertex], x: f32, y: f32| {
            vertices.chunks_exact(3).fold(1., |through, triangle| {
                let side = |a: usize, b: usize| {
                    let (a, b) = (triangle[a].position, triangle[b].position);
                    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
                };
                let sides = [side(1, 2), side(2, 0), side(0, 1)];
                let area = sides.iter().sum::<f32>();
                if area == 0. || sides.iter().any(|side| side * area < 0.) {
                    return through;
                }
                let alpha = (sides.iter().zip(triangle))
                    .map(|(side, vertex)| side / area * vertex.color[3])
                    .sum::<f32>();
                through * (1. - alpha)
            })
        };
        let area = |vertices: &[Vertex]| {
            (vertices.chunks_exact(3))
                .map(|triangle| {
                    let [a, b, c] = [0, 1, 2].map(|index| triangle[index].position);
                    ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.
                })
                .sum::<f32>()
        };
        for (scale, width, spread) in [(1000, 400., 0.), (1250, 400., 3.), (2000, 20., 0.)] {
            let shadow = Shadow {
                rect: Rect::from_xywh(60.25, 50.5, width, 300.),
                radius: 10.,
                blur: 24.,
                spread,
                alpha: 0.6,
            };
            let bounds = FloatRect::new(0., 0., 1200., 1200.);
            let new = || Tessellator::new(scale, 1200, 1200, bounds).unwrap();
            let mut filled = new();
            filled.fill_shadow(shadow).unwrap().unwrap();
            let mut layered = new();
            for (rect, radius, weight) in shadow.layers() {
                let layer = layered.fill_rounded_rect(rect, radius).unwrap().unwrap();
                let color = [1., 1., 1., shadow.alpha * weight];
                layered.color_geometry(layer, color).unwrap();
            }
            for step in 0..2000 {
                // Points that no edge goes through.
                let x = (step * 37 % 1000) as f32 + 0.3713;
                let y = (step * 91 % 800) as f32 + 0.6337;
                let filled = through(filled.vertices(), x, y);
                let layered = through(layered.vertices(), x, y);
                assert!(
                    (filled - layered).abs() < 0.001,
                    "{filled} for {layered} at {x}, {y}, scale {scale}"
                );
            }
            if width > 100. {
                assert!(area(filled.vertices()) * 2. < area(layered.vertices()));
            }
        }
    }

    #[test]
    fn shadow_and_optical_meshes_reuse_local_geometry_and_bound_resize_cache() {
        let mut tess =
            Tessellator::new(2000, 800, 600, FloatRect::new(0.0, 0.0, 800.0, 600.0)).unwrap();
        for kind in 0..3 {
            let a = tess
                .shape(Rect::from_xywh(0.0, 0.0, 100.0, 36.0), 12.0, kind, 1.0)
                .unwrap();
            let b = tess
                .shape(Rect::from_xywh(83.5, 102.25, 100.0, 36.0), 12.0, kind, 1.0)
                .unwrap();
            assert!(
                Rc::ptr_eq(&a, &b),
                "translation must not rebuild shadow/optics"
            );
            assert!(!a.is_empty());
        }
        assert_eq!(tess.shape_cache.hits, 3);
        for width in 1..100 {
            tess.shape(Rect::from_xywh(0.0, 0.0, width as f32, 36.0), 12.0, 0, 0.0)
                .unwrap();
        }
        assert!(tess.shape_cache.entries.len() <= 64);
        assert!(tess.shape_cache.vertices <= MAX_SHAPE_CACHE_VERTICES);
    }

    #[test]
    fn a_clip_of_the_same_shape_leaves_a_material_as_it_is() {
        let rect = Rect::from_xywh(8.0, 780.0, 374.0, 56.0);
        let source = FloatRect::new(0.0, 0.0, 1170.0, 2532.0);
        let mesh = |clip: bool, rim: bool| {
            let mut tess = Tessellator::new(3000, 1170, 2532, source).unwrap();
            if clip {
                tess.push_clip(rect, 28.0).unwrap();
            }
            if rim {
                tess.glass_rim(rect, 28.0, 1.0).unwrap();
            } else {
                tess.refractive_rect(rect, 28.0, source, 1.0).unwrap();
            }
            tess.vertices
                .iter()
                .map(|v| (v.position, v.color, v.tex_coord))
                .collect::<Vec<_>>()
        };
        for rim in [false, true] {
            assert!(!mesh(true, rim).is_empty());
            assert!(mesh(true, rim) == mesh(false, rim));
        }
    }

    #[test]
    fn rounded_clip_keeps_a_centered_textured_rect() {
        let bounds = FloatRect::new(0.0, 0.0, 2_048.0, 1_440.0);
        let mut tessellator =
            Tessellator::new(2_000, 2_048, 1_440, bounds).expect("valid tessellator");
        tessellator
            .push_clip(Rect::from_xywh(0.0, 0.0, 1_024.0, 720.0), 16.0)
            .expect("valid rounded clip");

        let geometry = tessellator
            .textured_rect(
                FloatRect::new(800.0, 600.0, 64.0, 64.0),
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            )
            .expect("valid textured rectangle")
            .expect("centered rectangle must survive the clip");

        assert_eq!(geometry.vertex_count, 6);
    }

    #[test]
    fn rounded_rect_polygon_is_convex_and_contains_its_center() {
        let rect = FloatRect::new(0.0, 0.0, 2_048.0, 1_440.0);
        let points = rounded_rect_points_with_segments(rect, 32.0, 16);
        let orientation = if signed_area(&points) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let center = Point2::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);

        for index in 0..points.len() {
            let start = points[index];
            let end = points[(index + 1) % points.len()];
            assert!(edge_distance(start, end, center, orientation) >= -0.0001);
        }
    }

    #[test]
    fn rounded_corner_clipping_preserves_finite_texture_coordinates() {
        let bounds = FloatRect::new(0.0, 0.0, 200.0, 200.0);
        let mut tessellator = Tessellator::new(1_000, 200, 200, bounds).expect("valid tessellator");
        tessellator
            .push_clip(Rect::from_xywh(0.0, 0.0, 200.0, 200.0), 32.0)
            .expect("valid rounded clip");

        let geometry = tessellator
            .textured_rect(
                FloatRect::new(0.0, 0.0, 48.0, 48.0),
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            )
            .expect("valid textured rectangle")
            .expect("corner overlap must retain visible geometry");
        let start = geometry.first_vertex as usize;
        let end = start + geometry.vertex_count as usize;

        for vertex in &tessellator.vertices()[start..end] {
            assert!(vertex.tex_coord.iter().all(|value| value.is_finite()));
            assert!(
                vertex
                    .tex_coord
                    .iter()
                    .all(|value| (0.0..=1.0).contains(value))
            );
        }
    }

    #[test]
    fn zero_area_triangles_do_not_spend_the_frame_vertex_budget() {
        let mut tess =
            Tessellator::new(1000, 100, 100, FloatRect::new(0., 0., 100., 100.)).unwrap();
        let at = |x, y| Vertex::solid(Point2::new(x, y));
        tess.push_triangle([at(0., 0.), at(1., 1.), at(2., 2.)])
            .unwrap();
        tess.push_triangle([at(1., 1.), at(1., 1.), at(2., 3.)])
            .unwrap();
        assert!(
            tess.vertices.is_empty(),
            "invisible degenerate bands must not consume geometry capacity"
        );
        tess.push_triangle([at(0., 0.), at(0.001, 0.), at(0., 0.001)])
            .unwrap();
        assert_eq!(
            tess.vertices.len(),
            3,
            "retain arbitrarily thin nonzero-area triangles"
        );
    }

    #[test]
    fn rectangular_clip_rejects_invisible_triangles_without_cutting_visible_ones() {
        let mut tess =
            Tessellator::new(2000, 200, 200, FloatRect::new(0., 0., 200., 200.)).unwrap();
        tess.push_clip(Rect::from_xywh(10., 10., 20., 20.), 0.)
            .unwrap();
        let at = |x, y| Vertex::solid(Point2::new(x, y));
        for _ in 0..MAX_FRAME_VERTICES {
            tess.push_triangle([at(1., 1.), at(2., 1.), at(1., 2.)])
                .unwrap();
        }
        assert!(tess.vertices.is_empty());
        let crossing = [at(19., 19.), at(25., 19.), at(19., 25.)];
        tess.push_triangle(crossing).unwrap();
        assert_eq!(
            tess.vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
            crossing.iter().map(|v| v.position).collect::<Vec<_>>(),
            "the GPU scissor still clips intersecting triangles with the original interpolants"
        );
    }

    #[test]
    fn dense_optics_working_set_stays_warm_with_bounded_cache_memory() {
        let mut tess =
            Tessellator::new(2000, 2400, 1800, FloatRect::new(0., 0., 2400., 1800.)).unwrap();
        let controls = [
            (130., 36., 12.),
            (354., 36., 12.),
            (174., 780., 16.),
            (160., 36., 12.),
            (20., 20., 10.),
            (280., 36., 12.),
        ];
        for frame in 0..3 {
            let before = tess.shape_cache.hits;
            for (width, height, radius) in controls {
                for kind in 0..3 {
                    tess.shape(
                        Rect::from_xywh(0., 0., width, height),
                        radius,
                        kind,
                        if kind == 1 { 1. } else { 0. },
                    )
                    .unwrap();
                }
            }
            if frame > 0 {
                assert_eq!(
                    tess.shape_cache.hits - before,
                    controls.len() * 3,
                    "a stable visible scene must not regenerate its optical meshes on scroll"
                );
            }
        }
        assert!(tess.shape_cache.vertices <= MAX_SHAPE_CACHE_VERTICES);
    }
}
