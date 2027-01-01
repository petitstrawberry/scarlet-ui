//! Size View Modifier
//!
//! Constrains a child view to minimum/maximum dimensions.

use crate::element::LayoutConstraints;
use crate::element::{ChildViews, Element, RenderObject, RenderElement};
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// Size view modifier - sets size constraints
#[derive(Clone)]
pub struct SetSize<V: View> {
    inner: V,
    min_width: f32,
    min_height: f32,
    max_width: f32,
    max_height: f32,
}

impl<V: View> SetSize<V> {
    /// Create a new SetSize modifier with all constraints
    pub fn new(inner: V, min_width: f32, min_height: f32, max_width: f32, max_height: f32) -> Self {
        Self {
            inner,
            min_width,
            min_height,
            max_width,
            max_height,
        }
    }

    /// Set minimum width
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// Set minimum height
    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = height;
        self
    }

    /// Set maximum width
    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = width;
        self
    }

    /// Set maximum height
    pub fn max_height(mut self, height: f32) -> Self {
        self.max_height = height;
        self
    }

    /// Get the inner view
    pub fn inner(&self) -> &V {
        &self.inner
    }
}

impl<V: View + Clone> View for SetSize<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| {
                SizeRenderObject::new(
                    view.min_width,
                    view.min_height,
                    view.max_width,
                    view.max_height,
                )
            },
            None,
            ChildViews::Content(|view| &view.inner),
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.inner.listenables()
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Size RenderObject
pub struct SizeRenderObject {
    min_width: f32,
    min_height: f32,
    max_width: f32,
    max_height: f32,
    size: Size,
}

impl SizeRenderObject {
    /// Create a new SizeRenderObject
    pub fn new(min_width: f32, min_height: f32, max_width: f32, max_height: f32) -> Self {
        Self {
            min_width,
            min_height,
            max_width,
            max_height,
            size: Size::ZERO,
        }
    }

    /// The limits of this view within those around it, which come first.
    fn within(&self, around: LayoutConstraints) -> LayoutConstraints {
        let limits = |min: f32, max: f32, around_min: f32, around_max: f32| {
            let max = max.max(0.0).min(around_max).max(around_min);
            (min.max(around_min).min(max), max)
        };
        let (min_width, max_width) = limits(
            self.min_width,
            self.max_width,
            around.min_width,
            around.max_width,
        );
        let (min_height, max_height) = limits(
            self.min_height,
            self.max_height,
            around.min_height,
            around.max_height,
        );
        LayoutConstraints::new(min_width, max_width, min_height, max_height)
    }
}

impl RenderObject for SizeRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let within = self.within(constraints);
        self.size = Size::new(within.min_width, within.min_height);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.layout(constraints);
        if let Some(content) = children.first_mut() {
            let size = content.layout(self.within(constraints));
            content.set_position(Point::ZERO);
            self.size = self.within(constraints).constrain(size);
        }
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        let bounds = crate::geometry::Rect {
            origin: Point::ZERO,
            size: self.size,
        };
        bounds.contains(point)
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
mod tests {
    use super::*;
    use crate::view::ViewExt;
    use crate::views::Text;

    fn size(view: impl View, width: f32) -> Size {
        let mut element = view.create_element();
        element.layout(LayoutConstraints::loose(width, 500.0))
    }

    #[test]
    fn the_content_decides_between_the_limits() {
        let text = Text::new("Some words that can wrap").line_limit(None);
        let free = size(text.clone(), 500.0);
        let limited = |min, max| text.clone().size_constraints(min, 0.0, max, f32::INFINITY);
        assert_eq!(size(limited(0.0, 400.0), 500.0), free);
        assert_eq!(size(limited(300.0, 400.0), 500.0).width, 300.0);
        let narrow = size(limited(0.0, 80.0), 500.0);
        assert!(
            narrow.width <= 80.0 && narrow.height > free.height,
            "{narrow:?}"
        );
        // What is around has the last word.
        assert!(size(limited(300.0, 400.0), 100.0).width <= 100.0);
    }
}
