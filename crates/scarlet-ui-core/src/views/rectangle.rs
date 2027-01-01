//! Rectangle View - Displays a filled rectangle
//!
//! Rectangle is a basic shape primitive that fills its frame with a solid color.

use crate::color::{AdaptiveColor, Color};
use crate::element::{Element, RenderObject, RenderElement};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::drawing::{PaintContext, Path};
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// Rectangle View - displays a filled rectangle
#[derive(Clone)]
pub struct Rectangle {
    color: AdaptiveColor,
    corner_radius: f32,
    border_width: f32,
    border_color: Option<AdaptiveColor>,
}

impl Rectangle {
    /// Create a new Rectangle filled with the given color
    pub fn new() -> Self {
        Self {
            color: Color::BLACK.into(),
            corner_radius: 0.0,
            border_width: 0.0,
            border_color: None,
        }
    }

    /// Set the fill color
    pub fn fill(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = color.into();
        self
    }

    /// Set the corner radius
    pub fn corner_radius(mut self, radius: f32) -> Self {
        self.corner_radius = radius;
        self
    }

    /// Set the border width and color
    pub fn border(mut self, width: f32, color: impl Into<AdaptiveColor>) -> Self {
        self.border_width = width;
        self.border_color = Some(color.into());
        self
    }

    /// Get the fill color
    pub fn get_color(&self) -> Color {
        self.color.current()
    }

    /// Get the corner radius
    pub fn get_corner_radius(&self) -> f32 {
        self.corner_radius
    }
}

impl Default for Rectangle {
    fn default() -> Self {
        Self::new()
    }
}

impl View for Rectangle {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            RectangleRenderObject::new(
                self.color.current(),
                self.corner_radius,
                self.border_width,
                self.border_color.map(AdaptiveColor::current),
            ),
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        alloc::vec::Vec::new()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.color == previous.color
                    && self.corner_radius == previous.corner_radius
                    && self.border_width == previous.border_width
                    && self.border_color == previous.border_color
            })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Rectangle RenderObject - handles rectangle rendering
pub struct RectangleRenderObject {
    color: Color,
    corner_radius: f32,
    border_width: f32,
    border_color: Option<Color>,
    size: Size,
}

impl RectangleRenderObject {
    /// Create a new RectangleRenderObject
    pub fn new(
        color: Color,
        corner_radius: f32,
        border_width: f32,
        border_color: Option<Color>,
    ) -> Self {
        Self {
            color,
            corner_radius,
            border_width,
            border_color,
            size: Size::ZERO,
        }
    }

    /// Get the fill color
    pub fn get_color(&self) -> Color {
        self.color
    }

    /// Get the corner radius
    pub fn get_corner_radius(&self) -> f32 {
        self.corner_radius
    }
}

impl RenderObject for RectangleRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: crate::element::LayoutConstraints) -> Size {
        if crate::debug::is_enabled() {
            crate::logln!(
                "[RectangleRenderObject::layout] START: constraints=({:?}, {:?}) -> ({:?}, {:?})",
                constraints.min_width,
                constraints.min_height,
                constraints.max_width,
                constraints.max_height
            );
        }
        // Rectangle takes the full available space, or min_size if specified
        // For inf constraints, use min_width/min_height
        let width = if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
            constraints.max_width.max(constraints.min_width)
        } else {
            constraints.min_width.max(1.0)
        };

        let height = if constraints.max_height.is_finite() && constraints.max_height > 0.0 {
            constraints.max_height.max(constraints.min_height)
        } else {
            constraints.min_height.max(1.0)
        };

        self.size = Size { width, height };
        if crate::debug::is_enabled() {
            crate::logln!(
                "[RectangleRenderObject::layout] calculated size={}x{}",
                width,
                height
            );
        }

        let w = libm::ceilf(width) as u32;
        let h = libm::ceilf(height) as u32;

        // Sanity check to prevent overflow
        if w > 10000 || h > 10000 {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[RectangleRenderObject] layout: WARNING calculated size {}x{} is too large, using min constraints",
                    w,
                    h
                );
            }
            // Use min constraints as fallback
            self.size = Size {
                width: constraints.min_width.max(1.0),
                height: constraints.min_height.max(1.0),
            };
            return self.size;
        }

        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) {
        let rect = Rect::new(origin, self.size);

        if self.corner_radius > 0.0 {
            // Below an opaque border the fill ends halfway, or its color would
            // show in the soft pixels around the corners.
            let covered = match self.border_color {
                Some(border) if border.a >= 1.0 => (self.border_width * 0.5)
                    .min(rect.size.width * 0.5)
                    .min(rect.size.height * 0.5)
                    .max(0.0),
                _ => 0.0,
            };
            let path = Path::rounded_rect(
                rect.inset(EdgeInsets::all(covered)),
                (self.corner_radius - covered).max(0.0),
            );
            ctx.fill_path(path, self.color);
        } else {
            ctx.fill_rect(rect, self.color);
        }

        if self.border_width > 0.0 {
            if let Some(border_color) = self.border_color {
                if self.corner_radius > 0.0 {
                    ctx.stroke_rounded_rect(
                        rect,
                        self.corner_radius,
                        self.border_width,
                        border_color,
                    );
                } else {
                    ctx.stroke_rect(rect, self.border_width, border_color);
                }
            }
        }
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(rectangle) = new_view.as_any().downcast_ref::<Rectangle>() else {
            return crate::element::UpdateResult::Replaced;
        };
        if self.color == rectangle.color.current()
            && self.corner_radius == rectangle.corner_radius
            && self.border_width == rectangle.border_width
            && self.border_color == rectangle.border_color.map(AdaptiveColor::current)
        {
            return crate::element::UpdateResult::NoChange;
        }
        self.color = rectangle.color.current();
        self.corner_radius = rectangle.corner_radius;
        self.border_width = rectangle.border_width;
        self.border_color = rectangle.border_color.map(AdaptiveColor::current);
        crate::element::UpdateResult::Updated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::{RenderObject, LayoutConstraints};
    use crate::renderer::PaintCommand;

    #[test]
    fn paint_border_emits_stroke_command() {
        let mut rect = RectangleRenderObject::new(Color::TRANSPARENT, 0.0, 2.0, Some(Color::RED));
        rect.layout(LayoutConstraints::tight(10.0, 10.0));

        let mut ctx = PaintContext::new();
        rect.paint(&mut ctx, Point::ZERO);

        assert!(
            ctx.commands()
                .iter()
                .any(|cmd| matches!(cmd, PaintCommand::StrokeRect { .. }))
        );
    }
}
