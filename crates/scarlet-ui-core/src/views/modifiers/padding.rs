//! Padding View Modifier
//!
//! Adds padding around a child view.

use super::chain::{self, Content, LayoutModifier, LayoutStep};
use crate::element::LayoutConstraints;
use crate::element::{Element, RenderObject, RenderElement, UpdateResult};
use crate::geometry::EdgeInsets;
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;

/// Padding view modifier - adds space around a child view
#[derive(Clone)]
pub struct Padding<V: View> {
    inner: V,
    insets: EdgeInsets,
}

impl<V: View> Padding<V> {
    /// Create a new Padding modifier with uniform padding
    pub fn new(inner: V, padding: f32) -> Self {
        Self {
            inner,
            insets: EdgeInsets::all(padding),
        }
    }

    /// Create a new Padding modifier with custom insets
    pub fn with_insets(inner: V, insets: EdgeInsets) -> Self {
        Self { inner, insets }
    }

    /// Get the inner view
    pub fn inner(&self) -> &V {
        &self.inner
    }

    /// Get the insets
    pub fn insets(&self) -> EdgeInsets {
        self.insets
    }
}

impl<V: View + Clone> View for Padding<V> {
    fn create_element(&self) -> Box<dyn Element> {
        if let Some(element) = chain::create_element(self) {
            return element;
        }
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| PaddingRenderObject::new(view.insets),
            |render, view| render.update_insets(view.insets),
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
                self.insets == previous.insets && self.inner.is_unchanged_from(&previous.inner)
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

impl<V: View + Clone> LayoutModifier for Padding<V> {
    fn content(&self) -> &dyn View {
        &self.inner
    }

    fn create_step(&self) -> LayoutStep {
        LayoutStep::Padding(PaddingRenderObject::new(self.insets))
    }

    fn update_step(&self, step: &mut LayoutStep) -> UpdateResult {
        match step {
            LayoutStep::Padding(render) => render.update_insets(self.insets),
            _ => UpdateResult::Replaced,
        }
    }
}

/// Padding RenderObject
pub struct PaddingRenderObject {
    insets: EdgeInsets,
    size: Size,
}

impl PaddingRenderObject {
    pub(crate) fn set_insets(&mut self, insets: EdgeInsets) {
        self.insets = insets;
    }
    /// Create a new PaddingRenderObject
    pub fn new(insets: EdgeInsets) -> Self {
        Self {
            insets,
            size: Size::ZERO,
        }
    }

    fn update_insets(&mut self, insets: EdgeInsets) -> UpdateResult {
        if self.insets == insets {
            return UpdateResult::NoChange;
        }
        self.insets = insets;
        UpdateResult::Updated
    }

    pub(super) fn arrange(
        &mut self,
        constraints: LayoutConstraints,
        content: &mut dyn Content,
    ) -> Size {
        let insets = self.insets;
        let horizontal = insets.left + insets.right;
        let vertical = insets.top + insets.bottom;
        let size = content.layout(LayoutConstraints {
            min_width: (constraints.min_width - horizontal).max(0.0),
            max_width: (constraints.max_width - horizontal).max(0.0),
            min_height: (constraints.min_height - vertical).max(0.0),
            max_height: (constraints.max_height - vertical).max(0.0),
        });
        content.place(&|_| Point::new(insets.left, insets.top));
        self.size = constraints.constrain(Size {
            width: size.width + horizontal,
            height: size.height + vertical,
        });
        self.size
    }
}

impl RenderObject for PaddingRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn hugs_content(&self, children: &[Box<dyn Element>]) -> (bool, bool) {
        match children {
            [child] => child.hugs_content(),
            _ => (false, false),
        }
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        // Calculate padding contribution
        let horizontal_padding = self.insets.left + self.insets.right;
        let vertical_padding = self.insets.top + self.insets.bottom;

        // Padding takes up at least its padding size
        let width = horizontal_padding.max(constraints.min_width);
        let height = vertical_padding.max(constraints.min_height);

        self.size = Size { width, height };
        self.size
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
