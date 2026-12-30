use crate::accessibility::{AccessibilityInfo, AccessibilityProperties, AccessibilityRole};
use crate::color::{Color, ColorPalette};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

pub(crate) const SPOKES: u32 = 8;
const TURN: Duration = Duration::from_millis(800);

/// A small turning wheel, for work whose end is not known.
///
/// Show it only while the work lasts. When the progress is known, a
/// [`ProgressView`](crate::views::ProgressView) says more.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let view = HStack::new((Spinner::new(), Text::new("Loading…"))).spacing(8.0);
/// ```
#[derive(Clone, Debug)]
pub struct Spinner {
    size: f32,
}

impl Spinner {
    pub fn new() -> Self {
        Self { size: 18.0 }
    }

    /// Width and height, 18 logical pixels unless set.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size.max(0.0);
        self
    }
}

impl Default for Spinner {
    fn default() -> Self {
        Self::new()
    }
}

impl View for Spinner {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| SpinnerRenderObject {
                size: view.size,
                elapsed: Duration::ZERO,
            },
            |object, view| {
                if core::mem::replace(&mut object.size, view.size) == view.size {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |_| Vec::new(),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct SpinnerRenderObject {
    size: f32,
    /// Within the current turn.
    elapsed: Duration,
}

impl SpinnerRenderObject {
    /// The spoke that is darkest. The wheel turns in steps, which looks as
    /// usual and draws a few times a second instead of in every frame.
    fn first(&self) -> u32 {
        step(self.elapsed)
    }
}

/// The darkest spoke of a wheel that turns since this long.
pub(crate) fn step(elapsed: Duration) -> u32 {
    (elapsed.as_millis() as u32 * SPOKES / TURN.as_millis() as u32) % SPOKES
}

/// Draw the first spokes of a wheel, of which `first` is darkest.
pub(crate) fn paint_spokes(
    ctx: &mut PaintContext,
    rect: Rect,
    color: Color,
    first: u32,
    count: u32,
) {
    let radius = rect.size.width / 2.0;
    let center = rect.center();
    let width = rect.size.width * 0.11;
    for spoke in 0..count {
        let angle = core::f32::consts::TAU * spoke as f32 / SPOKES as f32;
        let (sin, cos) = libm::sincosf(angle);
        let at = |far: f32| {
            let far = far * (radius - width / 2.0);
            Point::new(center.x + sin * far, center.y - cos * far)
        };
        // How long ago this one was first.
        let age = (first + SPOKES - spoke) % SPOKES;
        let strength = 0.62 * (1.0 - age as f32 / SPOKES as f32) + 0.06;
        ctx.draw_line(
            at(0.52),
            at(1.0),
            width,
            color.with_opacity(color.a * strength),
        );
    }
}

impl ElementRenderObject for SpinnerRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_visual_animation(&self) -> bool {
        true
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let first = self.first();
        let elapsed = (self.elapsed + elapsed).as_nanos() % TURN.as_nanos();
        self.elapsed = Duration::from_nanos(elapsed as u64);
        self.first() != first
    }

    fn layout(&mut self, _constraints: LayoutConstraints) -> Size {
        self.size()
    }

    fn size(&self) -> Size {
        Size::new(self.size, self.size)
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let color = ColorPalette::current().text_primary();
        paint_spokes(
            ctx,
            Rect::new(origin, self.size()),
            color,
            self.first(),
            SPOKES,
        );
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        Some(AccessibilityProperties::new(AccessibilityRole::ProgressIndicator).into())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
