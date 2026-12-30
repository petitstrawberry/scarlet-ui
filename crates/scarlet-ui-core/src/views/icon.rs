//! Typed icon views backed by Tabler alpha-mask rendering.

use crate::color::{AdaptiveColor, Color, ColorPalette};
use crate::element::{Element, ElementRenderObject, LayoutConstraints, RenderElement};
use crate::geometry::{Point, Rect, Size};
use crate::icon::{Icon, IconFill, IconSize, IconStyle, IconWeight};
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::badge::{self, Badge};
use alloc::boxed::Box;
use core::any::Any;

/// A general-purpose typed icon view.
#[derive(Clone)]
pub struct IconView {
    icon: Icon,
    size: IconSize,
    style: IconStyle,
    color: Option<AdaptiveColor>,
    /// Makes room for a mark of this height on the corner, or zero.
    badge_height: f32,
}

impl IconView {
    /// Create an icon view.
    ///
    /// # Arguments
    ///
    /// * `icon` - Typed Tabler icon to render.
    ///
    /// # Returns
    ///
    /// A medium, theme-colored outline icon.
    pub fn new(icon: Icon) -> Self {
        Self {
            icon,
            size: IconSize::default(),
            style: IconStyle::default(),
            color: None,
            badge_height: 0.0,
        }
    }

    pub(crate) fn make_room_for(&mut self, badge: &Badge) {
        self.badge_height = badge.size().height;
    }

    /// Set a standard or explicit logical size.
    ///
    /// # Arguments
    ///
    /// * `size` - Icon size.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn size(mut self, size: IconSize) -> Self {
        self.size = size;
        self
    }

    /// Set the outline rendering style.
    ///
    /// # Arguments
    ///
    /// * `style` - Stroke style used during alpha-mask rasterization.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn style(mut self, style: IconStyle) -> Self {
        self.style = style;
        self
    }

    /// Set the outline stroke width in Tabler view-box units.
    ///
    /// # Arguments
    ///
    /// * `width` - Stroke width, normally between 1.0 and 2.0.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.style = self.style.stroke_width(width);
        self
    }

    /// Set a semantic outline weight.
    ///
    /// # Arguments
    ///
    /// * `weight` - Thin, normal, or bold stroke weight.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn weight(mut self, weight: IconWeight) -> Self {
        self.style = self.style.weight(weight);
        self
    }

    /// Select the outline or filled vector treatment.
    ///
    /// # Arguments
    ///
    /// * `fill` - Requested vector treatment.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn fill(mut self, fill: IconFill) -> Self {
        self.style = self.style.fill(fill);
        self
    }

    /// Use the official Tabler filled variant when available.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn filled(self) -> Self {
        self.fill(IconFill::Filled)
    }

    /// Override the theme foreground color.
    ///
    /// # Arguments
    ///
    /// * `color` - Explicit icon tint.
    ///
    /// # Returns
    ///
    /// The updated icon view.
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Return the represented icon.
    ///
    /// # Returns
    ///
    /// The typed icon value.
    pub fn icon(&self) -> Icon {
        self.icon
    }
}

#[derive(Clone, Copy)]
struct IconRenderObject {
    icon: Icon,
    preferred_size: IconSize,
    style: IconStyle,
    color: Option<Color>,
    badge_height: f32,
    size: Size,
}

impl IconRenderObject {
    fn new(view: &IconView) -> Self {
        Self {
            icon: view.icon,
            preferred_size: view.size,
            style: view.style,
            color: view.color.map(AdaptiveColor::current),
            badge_height: view.badge_height,
            size: Size::ZERO,
        }
    }
}

pub(crate) fn paint_icon(
    ctx: &mut PaintContext,
    origin: Point,
    size: f32,
    icon: Icon,
    style: IconStyle,
    color: Color,
) {
    ctx.draw_icon(
        Rect::from_xywh(origin.x, origin.y, size, size),
        icon,
        style,
        color,
    );
}

impl ElementRenderObject for IconRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let preferred = self.preferred_size.logical_pixels() as f32;
        let maximum_width = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            preferred
        };
        let maximum_height = if constraints.max_height.is_finite() {
            constraints.max_height
        } else {
            preferred
        };
        let side = preferred.min(maximum_width).min(maximum_height).max(1.0);
        self.size = Size::new(
            side.max(constraints.min_width),
            side.max(constraints.min_height),
        );
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let side = self.size.width.min(self.size.height);
        let icon_origin = Point::new(
            origin.x + (self.size.width - side) * 0.5,
            origin.y + (self.size.height - side) * 0.5,
        );
        paint_icon(
            ctx,
            icon_origin,
            side,
            self.icon,
            badge::beside_badge(self.style, self.badge_height, side),
            self.color.unwrap_or_else(|| ColorPalette::current().text()),
        );
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(icon) = new_view.as_any().downcast_ref::<IconView>() else {
            return crate::element::UpdateResult::Replaced;
        };
        if self.icon == icon.icon
            && self.preferred_size == icon.size
            && self.style == icon.style
            && self.color == icon.color.map(AdaptiveColor::current)
            && self.badge_height == icon.badge_height
        {
            return crate::element::UpdateResult::NoChange;
        }
        *self = Self {
            size: self.size,
            ..Self::new(icon)
        };
        crate::element::UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}

impl View for IconView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            IconRenderObject::new(self),
        ))
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.icon == previous.icon
                    && self.size == previous.size
                    && self.style == previous.style
                    && self.color == previous.color
                    && self.badge_height == previous.badge_height
            })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
