//! Aspect Ratio View Modifier
//!
//! Gives a child view a ratio of width to height within the offered space.

use super::chain::{self, Content, LayoutModifier, LayoutStep};
use crate::element::LayoutConstraints;
use crate::element::{Element, RenderObject, RenderElement, UpdateResult};
use crate::geometry::{Alignment, Point, Rect, Size};
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// How a view with a given ratio of width to height uses the space it is offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentMode {
    /// As large as fits in the offer.
    Fit,
    /// As small as covers the offer. What extends past it is not clipped.
    Fill,
}

/// Aspect ratio view modifier - keeps a ratio of width to height
#[derive(Clone)]
pub struct AspectRatio<V: View> {
    inner: V,
    ratio: Ratio,
    mode: ContentMode,
}

#[derive(Clone, Copy, PartialEq)]
enum Ratio {
    Given(f32),
    /// That of the size the content chooses by itself.
    Own,
    /// A number that no size has. The content is laid out as without a ratio.
    Invalid,
}

impl Ratio {
    fn new(ratio: Option<f32>) -> Self {
        match ratio {
            Some(ratio) if is_ratio(ratio) => Self::Given(ratio),
            Some(_) => Self::Invalid,
            None => Self::Own,
        }
    }
}

fn is_ratio(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

impl<V: View> AspectRatio<V> {
    /// Create a new AspectRatio modifier
    pub fn new(inner: V, ratio: Option<f32>, mode: ContentMode) -> Self {
        Self {
            inner,
            ratio: Ratio::new(ratio),
            mode,
        }
    }
}

impl<V: View + Clone> View for AspectRatio<V> {
    fn create_element(&self) -> Box<dyn Element> {
        if let Some(element) = chain::create_element(self) {
            return element;
        }
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| AspectRatioRenderObject::new(view.ratio, view.mode),
            |render, view| render.update_values(view.ratio, view.mode),
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.inner.listenables()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.ratio == previous.ratio
                    && self.mode == previous.mode
                    && self.inner.is_unchanged_from(&previous.inner)
            })
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn layout_modifier(&self) -> Option<&dyn LayoutModifier> {
        Some(self)
    }
}

impl<V: View + Clone> LayoutModifier for AspectRatio<V> {
    fn content(&self) -> &dyn View {
        &self.inner
    }

    fn create_step(&self) -> LayoutStep {
        LayoutStep::AspectRatio(AspectRatioRenderObject::new(self.ratio, self.mode))
    }

    fn update_step(&self, step: &mut LayoutStep) -> UpdateResult {
        match step {
            LayoutStep::AspectRatio(render) => render.update_values(self.ratio, self.mode),
            _ => UpdateResult::Replaced,
        }
    }
}

/// AspectRatio RenderObject
pub struct AspectRatioRenderObject {
    ratio: Ratio,
    mode: ContentMode,
    size: Size,
}

impl AspectRatioRenderObject {
    fn new(ratio: Ratio, mode: ContentMode) -> Self {
        Self {
            ratio,
            mode,
            size: Size::ZERO,
        }
    }

    fn update_values(&mut self, ratio: Ratio, mode: ContentMode) -> UpdateResult {
        if self.ratio == ratio && self.mode == mode {
            return UpdateResult::NoChange;
        }
        self.ratio = ratio;
        self.mode = mode;
        UpdateResult::Updated
    }

    /// Whether the size follows from the ratio. Content that fills the space then
    /// does so within that size, and a stack must not stretch this view for it.
    pub(crate) fn sets_size(&self) -> bool {
        self.ratio != Ratio::Invalid
    }

    /// The size for the content, or `None` if it has no usable ratio.
    fn target(&self, constraints: LayoutConstraints, content: &mut dyn Content) -> Option<Size> {
        let width = Some(constraints.max_width).filter(|width| width.is_finite());
        let height = Some(constraints.max_height).filter(|height| height.is_finite());
        let given = match self.ratio {
            Ratio::Given(ratio) => Some(ratio),
            Ratio::Own => None,
            Ratio::Invalid => return None,
        };
        let own = (given.is_none() || (width.is_none() && height.is_none()))
            .then(|| content.layout(LayoutConstraints::unconstrained()));
        let ratio = given
            .or(own.map(|size| size.width / size.height))
            .filter(|ratio| is_ratio(*ratio))?;
        let fits = |size: Size| size.width / ratio <= size.height;
        let target = match (width, height) {
            (Some(width), Some(height)) => {
                // Rounding must not take the other side past the offer, or
                // leave a part of it uncovered.
                match (self.mode, fits(Size::new(width, height))) {
                    (ContentMode::Fit, true) | (ContentMode::Fill, false) => {
                        Size::new(width, width / ratio)
                    }
                    (ContentMode::Fit, false) => Size::new((height * ratio).min(width), height),
                    (ContentMode::Fill, true) => Size::new((height * ratio).max(width), height),
                }
            }
            (Some(width), None) => Size::new(width, width / ratio),
            (None, Some(height)) => Size::new(height * ratio, height),
            (None, None) => {
                let own = own?;
                if given.is_none() {
                    own
                } else if fits(own) {
                    Size::new(own.width, own.width / ratio)
                } else {
                    Size::new(own.height * ratio, own.height)
                }
            }
        };
        (target.width.is_finite() && target.height.is_finite()).then_some(target)
    }

    pub(super) fn arrange(
        &mut self,
        constraints: LayoutConstraints,
        content: &mut dyn Content,
    ) -> Size {
        self.size = match self.target(constraints, content) {
            Some(target) => {
                content.layout(LayoutConstraints::tight(target.width, target.height));
                // Offers can have a minimum above their maximum.
                Size::new(
                    (target.width.min(constraints.max_width)).max(constraints.min_width),
                    (target.height.min(constraints.max_height)).max(constraints.min_height),
                )
            }
            None => content.layout(constraints),
        };
        content.place(&|size| Alignment::Center.apply(self.size, size));
        self.size
    }
}

impl RenderObject for AspectRatioRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layout_with_children(constraints, &mut [])
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        mut children: &mut [Box<dyn Element>],
    ) -> Size {
        self.arrange(constraints, &mut children)
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {
        // Modifier doesn't directly render - child handles its own rendering
    }
}

#[cfg(test)]
#[path = "aspect_ratio_tests.rs"]
mod tests;
