//! ProgressView View - Progress indicator
//!
//! ProgressView displays the progress of a long-running task.

use crate::animation::{Animated, Animation};
use crate::color::ColorPalette;
use crate::element::{Element, RenderObject, RenderElement};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::{motion, style};
use alloc::boxed::Box;
use core::any::Any;
use core::time::Duration;

/// ProgressView View - shows progress (0.0 to 1.0)
#[derive(Clone)]
pub struct ProgressView {
    value: f32,
}

impl ProgressView {
    /// Create a new ProgressView
    pub fn new(value: f32) -> Self {
        Self {
            value: value.clamp(0.0, 1.0),
        }
    }

    /// Set progress value (0.0 to 1.0)
    pub fn value(mut self, value: f32) -> Self {
        self.value = value.clamp(0.0, 1.0);
        self
    }

    /// Get value
    pub fn get_value(&self) -> f32 {
        self.value
    }
}

impl View for ProgressView {
    fn create_element(&self) -> Box<dyn Element> {
        let mut object = ProgressViewRenderObject::new(self.value);
        object.animates = true;
        Box::new(RenderElement::new(self.clone(), object))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        alloc::vec::Vec::new()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// ProgressView RenderObject
///
/// Design matching macOS/iOS progress bar:
/// - Height: 4px (determinate), 20px (indeterminate)
/// - Width: flexible (at least 100px)
/// - Background: Light gray (#E5E5EA)
/// - Fill: Blue (#007AFF)
/// - Fully rounded
pub struct ProgressViewRenderObject {
    value: f32,
    /// The value that the bar shows on its way there.
    shown: Animated<f32>,
    /// Only a view is given time to move. Other users see each state at once.
    animates: bool,
    size: Size,
}

impl ProgressViewRenderObject {
    /// Create a new ProgressViewRenderObject
    pub fn new(value: f32) -> Self {
        Self {
            value: value.clamp(0.0, 1.0),
            shown: Animated::new(value.clamp(0.0, 1.0)),
            animates: false,
            size: Size::new(200.0, 4.0),
        }
    }

    /// Get value
    pub fn get_value(&self) -> f32 {
        self.value
    }

    /// Set value
    pub fn set_value(&mut self, value: f32) {
        self.value = value.clamp(0.0, 1.0);
        let distance = (self.value - self.shown.value()) * self.size.width;
        // Less than a pixel is not worth any frames.
        let glide = (self.animates && distance.abs() >= 1.0)
            .then(|| Animation::ease_out(Duration::from_millis(250)));
        motion::fade_to(&mut self.shown, self.value, glide);
    }

    // Layout allocation and visible track thickness are independent. A frame
    // can enlarge the control without moving the track away from its center.
    fn track_rect(&self, origin: Point) -> Rect {
        let height = self.size.height.min(4.0).max(0.0);
        Rect::from_xywh(
            origin.x,
            origin.y + (self.size.height - height) * 0.5,
            self.size.width,
            height,
        )
    }
}

impl RenderObject for ProgressViewRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_visual_animation(&self) -> bool {
        self.shown.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        self.shown.advance(elapsed)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.shown.finish()
    }

    fn layout(&mut self, constraints: crate::element::LayoutConstraints) -> Size {
        // ProgressView has fixed height (4px), flexible width
        let width = if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
            constraints.max_width.max(constraints.min_width).max(100.0) // Min 100px width
        } else {
            constraints.min_width.max(200.0)
        };

        self.size = constraints.constrain(Size::new(width, 4.0));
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
        let palette = ColorPalette::current();
        let bg_color = style::track_color(&palette);
        let fill_color = palette.primary();
        let rect = self.track_rect(origin);
        style::track(ctx, rect, bg_color);
        let fill_width = self.size.width * self.shown.value();
        if fill_width > 0.0 {
            style::track(
                ctx,
                Rect::from_xywh(rect.origin.x, rect.origin.y, fill_width, rect.size.height),
                fill_color,
            );
        }
    }

    fn update(&mut self, new_view: &dyn crate::view::View) -> crate::element::UpdateResult {
        if let Some(progress) = new_view.as_any().downcast_ref::<ProgressView>() {
            let new_value = progress.value.clamp(0.0, 1.0);
            if (self.value - new_value).abs() > 0.001 {
                self.set_value(new_value);
                crate::element::UpdateResult::Updated
            } else {
                crate::element::UpdateResult::NoChange
            }
        } else {
            crate::element::UpdateResult::Replaced
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::element::LayoutConstraints;
    use crate::renderer::{CpuPaintRenderer, PaintCommand};

    #[test]
    fn framed_progress_centers_the_track_and_can_shrink_again() {
        let mut progress = ProgressViewRenderObject::new(0.5);
        for height in [18., 28., 2., 0.] {
            assert_eq!(
                progress.layout(LayoutConstraints::tight(80., height)),
                Size::new(80., height)
            );
            let mut paint = PaintContext::new();
            progress.paint(&mut paint, Point::new(3., 5.));
            let track_height = height.min(4.);
            let top = (height - track_height) * 0.5;
            let PaintCommand::FillRoundedRect { rect, .. } = &paint.commands()[0] else {
                panic!("missing progress track")
            };
            assert_eq!(*rect, Rect::from_xywh(3., 5. + top, 80., track_height));
            let mut renderer =
                CpuPaintRenderer::new(Size::new(90., height + 10.), 1000, Color::TRANSPARENT);
            renderer.execute(&paint);
            for y in 0..height as u32 {
                let inside = y >= top as u32 && y < (top + track_height) as u32;
                // Sample the track interior, away from rounded edge antialiasing.
                let pixel = renderer.buffer().get_pixel(13, y + 5).unwrap();
                assert_eq!(pixel >> 24 != 0, inside, "height={height}, y={y}");
            }
        }
        assert_eq!(
            progress.layout(LayoutConstraints::loose(80., 100.)).height,
            4.
        );
    }
}
