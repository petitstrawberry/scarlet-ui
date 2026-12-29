//! ZStack - Layered stack layout container
//!
//! Arranges children layered on top of each other.

use super::ViewTuple;
use crate::element::LayoutConstraints;
use crate::element::{ChildViews, Element, ElementRenderObject, RenderElement};
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::any::Any;

/// ZStack View - arranges children in layers
///
/// # Examples
///
/// ```rust
/// use scarlet_ui_core::{Alignment, Color, Rectangle, Text, ZStack};
///
/// let stack = ZStack::new((
///     Rectangle::new().fill(Color::BLUE),
///     Text::new("Overlay"),
/// ))
/// .alignment(Alignment::Center);
/// ```
pub struct ZStack<C: ViewTuple> {
    /// Shared, because the element keeps the view that describes it.
    content: Arc<C>,
    alignment: crate::geometry::Alignment,
}

impl<C: ViewTuple> ZStack<C> {
    /// Create a new ZStack with the given content tuple
    pub fn new(content: C) -> Self {
        Self {
            content: Arc::new(content),
            alignment: crate::geometry::Alignment::Center,
        }
    }

    /// Set alignment for children
    pub fn alignment(mut self, alignment: crate::geometry::Alignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Get alignment
    pub fn get_alignment(&self) -> crate::geometry::Alignment {
        self.alignment
    }
}

impl<C: ViewTuple + Clone> Clone for ZStack<C> {
    fn clone(&self) -> Self {
        Self {
            content: Arc::clone(&self.content),
            alignment: self.alignment,
        }
    }
}

impl<C: ViewTuple + Clone + 'static> View for ZStack<C> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| ZStackRenderObject::new(view.alignment, view.content.view_refs().len()),
            Some(|render: &mut ZStackRenderObject, view: &Self| {
                if render.alignment == view.alignment {
                    return crate::element::UpdateResult::NoChange;
                }
                render.alignment = view.alignment;
                crate::element::UpdateResult::Updated
            }),
            ChildViews::List(|view| view.content.view_refs()),
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        let mut listenables = alloc::vec::Vec::new();
        self.content.collect_listenables(&mut listenables);
        listenables
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// ZStack RenderObject
pub struct ZStackRenderObject {
    alignment: crate::geometry::Alignment,
    child_count: usize,
    size: Size,
    child_sizes: alloc::vec::Vec<Size>,
    measured: super::measured::Measured,
}

impl ZStackRenderObject {
    /// Create a new ZStackRenderObject
    pub fn new(alignment: crate::geometry::Alignment, child_count: usize) -> Self {
        Self {
            alignment,
            child_count,
            size: Size::ZERO,
            child_sizes: alloc::vec::Vec::new(),
            measured: Default::default(),
        }
    }
}

impl ElementRenderObject for ZStackRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn keeps_leaving_children(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        if constraints.is_tight() {
            let width = constraints.max_width;
            let height = constraints.max_height;
            self.size = Size { width, height };
            return self.size;
        }

        let width = constraints.min_width.min(constraints.max_width).max(0.0);
        let height = constraints.min_height.min(constraints.max_height).max(0.0);
        self.size = Size { width, height };
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let child_count = children.len();
        self.child_count = child_count;
        self.child_sizes.clear();
        self.child_sizes.resize(child_count, Size::ZERO);
        self.measured.begin(children);

        let mut max_width: f32 = 0.0;
        let mut max_height: f32 = 0.0;

        for (index, child) in children.iter_mut().enumerate() {
            // A filler has no size of its own to add to scrolled content.
            let child_constraints = LayoutConstraints::new(
                0.0,
                if constraints.grows_width() && child.fill_width() {
                    constraints.min_width
                } else {
                    constraints.max_width
                },
                0.0,
                if constraints.grows_height() && child.fill_height() {
                    constraints.min_height
                } else {
                    constraints.max_height
                },
            );
            let child_size = self
                .measured
                .layout(index, child.as_mut(), child_constraints);
            self.child_sizes[index] = child_size;
            max_width = max_width.max(child_size.width);
            max_height = max_height.max(child_size.height);
        }

        let final_width = if constraints.is_tight_width()
            && constraints.min_width.is_finite()
            && constraints.min_width > 0.0
        {
            constraints.max_width
        } else {
            max_width.clamp(constraints.min_width, constraints.max_width)
        };
        let final_height = if constraints.is_tight_height()
            && constraints.min_height.is_finite()
            && constraints.min_height > 0.0
        {
            constraints.max_height
        } else {
            max_height.clamp(constraints.min_height, constraints.max_height)
        };

        self.size = Size {
            width: final_width,
            height: final_height,
        };

        for (index, child) in children.iter_mut().enumerate() {
            let mut child_size = self.child_sizes[index];

            // Measured without a limit, a view that takes the offered space,
            // such as a background shape, has not seen it yet.
            let grows = (constraints.grows_width(), constraints.grows_height());
            if (grows.0 && child_size.width < final_width)
                || (grows.1 && child_size.height < final_height)
            {
                child_size = self.measured.layout(
                    index,
                    child.as_mut(),
                    LayoutConstraints::new(
                        0.0,
                        if grows.0 {
                            final_width
                        } else {
                            constraints.max_width
                        },
                        0.0,
                        if grows.1 {
                            final_height
                        } else {
                            constraints.max_height
                        },
                    ),
                );
                self.child_sizes[index] = child_size;
            }

            if child.fill_width() || child.fill_height() {
                let child_constraints = LayoutConstraints {
                    min_width: if child.fill_width() {
                        final_width
                    } else {
                        child_size.width
                    },
                    max_width: if child.fill_width() {
                        final_width
                    } else {
                        child_size.width
                    },
                    min_height: if child.fill_height() {
                        final_height
                    } else {
                        child_size.height
                    },
                    max_height: if child.fill_height() {
                        final_height
                    } else {
                        child_size.height
                    },
                };
                child_size = self
                    .measured
                    .layout(index, child.as_mut(), child_constraints);
                self.child_sizes[index] = child_size;
            }

            let origin = self.alignment.apply(self.size, child_size);
            child.set_position(origin);
        }

        self.size
    }

    fn relayout_child(&mut self, index: usize, children: &mut [Box<dyn Element>]) -> Option<bool> {
        if !self.measured.knows(children.len()) {
            return None;
        }
        self.measured
            .relayout(index, children.get_mut(index)?.as_mut())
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
        // Container doesn't directly render - children handle their own rendering
    }
}
