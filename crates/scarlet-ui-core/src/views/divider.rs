//! Divider View - Horizontal or vertical line for separating content
//!
//! Divider is a visual separator that can be horizontal or vertical.

use crate::color::{AdaptiveColor, Color, SystemColor};
use crate::element::{Element, RenderObject, RenderElement};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// Divider View - displays a horizontal or vertical line
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DividerOrientation {
    Horizontal,
    Vertical,
}

impl Default for DividerOrientation {
    fn default() -> Self {
        Self::Horizontal
    }
}

/// Divider View
#[derive(Clone)]
pub struct Divider {
    orientation: DividerOrientation,
    color: AdaptiveColor,
    thickness: f32,
}

impl Divider {
    /// Create a new horizontal Divider
    pub fn new() -> Self {
        Self {
            orientation: DividerOrientation::Horizontal,
            color: SystemColor::Divider.into(),
            thickness: 1.0,
        }
    }

    /// Set orientation
    pub fn orientation(mut self, orientation: DividerOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Set color
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = color.into();
        self
    }

    /// Set thickness
    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = thickness;
        self
    }

    /// Get orientation
    pub fn get_orientation(&self) -> DividerOrientation {
        self.orientation
    }

    /// Get color
    pub fn get_color(&self) -> Color {
        self.color.current()
    }

    /// Get thickness
    pub fn get_thickness(&self) -> f32 {
        self.thickness
    }
}

impl Default for Divider {
    fn default() -> Self {
        Self::new()
    }
}

impl View for Divider {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            DividerRenderObject::new(self.orientation, self.color.current(), self.thickness),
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
                self.orientation == previous.orientation
                    && self.color == previous.color
                    && self.thickness == previous.thickness
            })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Divider RenderObject
pub struct DividerRenderObject {
    orientation: DividerOrientation,
    color: Color,
    thickness: f32,
    size: Size,
}

impl DividerRenderObject {
    /// Create a new DividerRenderObject
    pub fn new(orientation: DividerOrientation, color: Color, thickness: f32) -> Self {
        Self {
            orientation,
            color,
            thickness,
            size: Size::ZERO,
        }
    }

    /// Get orientation
    pub fn get_orientation(&self) -> DividerOrientation {
        self.orientation
    }

    /// Get color
    pub fn get_color(&self) -> Color {
        self.color
    }

    /// Get thickness
    pub fn get_thickness(&self) -> f32 {
        self.thickness
    }
}

impl RenderObject for DividerRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: crate::element::LayoutConstraints) -> Size {
        match self.orientation {
            DividerOrientation::Horizontal => {
                // Horizontal divider: fill width, use thickness for height
                let width = if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
                    constraints.max_width.max(constraints.min_width)
                } else {
                    constraints.min_width.max(1.0)
                };

                let height = self.thickness.max(constraints.min_height);

                self.size = Size { width, height };

            }
            DividerOrientation::Vertical => {
                // Vertical divider: use thickness for width, fill height
                let width = self.thickness.max(constraints.min_width);

                let height = if constraints.max_height.is_finite() && constraints.max_height > 0.0 {
                    constraints.max_height.max(constraints.min_height)
                } else {
                    constraints.min_height.max(1.0)
                };

                self.size = Size { width, height };

            }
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
        ctx.fill_rect(Rect::new(origin, self.size), self.color);
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(divider) = new_view.as_any().downcast_ref::<Divider>() else {
            return crate::element::UpdateResult::Replaced;
        };
        if self.orientation == divider.orientation
            && self.color == divider.color.current()
            && self.thickness == divider.thickness
        {
            return crate::element::UpdateResult::NoChange;
        }
        self.orientation = divider.orientation;
        self.color = divider.color.current();
        self.thickness = divider.thickness;
        crate::element::UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}
