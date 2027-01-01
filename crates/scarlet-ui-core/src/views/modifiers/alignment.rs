//! Alignment View Modifier
//!
//! Controls the alignment of a child view within its available space.

use super::chain::{self, Content, LayoutModifier, LayoutStep};
use crate::element::LayoutConstraints;
use crate::element::{Element, RenderObject, RenderElement, UpdateResult};
use crate::geometry::Alignment;
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// Alignment view modifier - controls child alignment
#[derive(Clone)]
pub struct AlignmentFrame<V: View> {
    inner: V,
    alignment: Alignment,
}

impl<V: View> AlignmentFrame<V> {
    /// Create a new AlignmentFrame modifier
    pub fn new(inner: V, alignment: Alignment) -> Self {
        Self { inner, alignment }
    }

    /// Get the inner view
    pub fn inner(&self) -> &V {
        &self.inner
    }

    /// Get the alignment
    pub fn get_alignment(&self) -> Alignment {
        self.alignment
    }
}

impl<V: View + Clone> View for AlignmentFrame<V> {
    fn create_element(&self) -> Box<dyn Element> {
        if let Some(element) = chain::create_element(self) {
            return element;
        }
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| AlignmentRenderObject::new(view.alignment),
            |render, view| render.update_alignment(view.alignment),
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
                self.alignment == previous.alignment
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

impl<V: View + Clone> LayoutModifier for AlignmentFrame<V> {
    fn content(&self) -> &dyn View {
        &self.inner
    }

    fn create_step(&self) -> LayoutStep {
        LayoutStep::Alignment(AlignmentRenderObject::new(self.alignment))
    }

    fn update_step(&self, step: &mut LayoutStep) -> UpdateResult {
        match step {
            LayoutStep::Alignment(render) => render.update_alignment(self.alignment),
            _ => UpdateResult::Replaced,
        }
    }
}

/// Alignment RenderObject
pub struct AlignmentRenderObject {
    alignment: Alignment,
    size: Size,
}

impl AlignmentRenderObject {
    /// Create a new AlignmentRenderObject
    pub fn new(alignment: Alignment) -> Self {
        Self {
            alignment,
            size: Size::ZERO,
        }
    }

    /// Get the alignment
    pub fn get_alignment(&self) -> Alignment {
        self.alignment
    }

    fn update_alignment(&mut self, alignment: Alignment) -> UpdateResult {
        if self.alignment == alignment {
            return UpdateResult::NoChange;
        }
        self.alignment = alignment;
        UpdateResult::Updated
    }

    pub(super) fn arrange(
        &mut self,
        constraints: LayoutConstraints,
        content: &mut dyn Content,
    ) -> Size {
        if content.is_empty() {
            return self.layout(constraints);
        }
        let child_size = content.layout(LayoutConstraints::new(
            0.0,
            constraints.max_width,
            0.0,
            constraints.max_height,
        ));

        let width = if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
            constraints.max_width.max(constraints.min_width)
        } else {
            child_size.width.max(constraints.min_width)
        };
        let height = if constraints.max_height.is_finite() && constraints.max_height > 0.0 {
            constraints.max_height.max(constraints.min_height)
        } else {
            child_size.height.max(constraints.min_height)
        };

        // Measured without a limit, a view that takes the offered space has
        // not seen it yet.
        if (constraints.grows_width() && child_size.width < width)
            || (constraints.grows_height() && child_size.height < height)
        {
            content.layout(LayoutConstraints::new(0.0, width, 0.0, height));
        }

        self.size = Size { width, height };
        content.place(&|size| self.alignment.apply(self.size, size));
        self.size
    }
}

impl RenderObject for AlignmentRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn animates_child_positions(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        // Alignment frame takes all available space
        let width = if constraints.max_width > 0.0 {
            constraints.max_width.max(constraints.min_width)
        } else {
            constraints.min_width.max(0.0)
        };

        let height = if constraints.max_height > 0.0 {
            constraints.max_height.max(constraints.min_height)
        } else {
            constraints.min_height.max(0.0)
        };

        self.size = Size { width, height };
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let first = children.len().min(1);
        self.arrange(constraints, &mut &mut children[..first])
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
