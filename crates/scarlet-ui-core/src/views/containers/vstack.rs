//! VStack - Vertical stack layout container
//!
//! Arranges children in a vertical column with spacing.

use super::ViewTuple;
use crate::element::{ChildViews, Element, ElementRenderObject, LayoutConstraints, RenderElement};
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

/// VStack View - arranges children vertically
///
/// # Examples
///
/// ```rust
/// use scarlet_ui_core::{Alignment, Text, VStack};
///
/// let stack = VStack::new((
///     Text::new("Hello"),
///     Text::new("World"),
/// ))
/// .spacing(10.0)
/// .alignment(Alignment::Center);
/// ```
pub struct VStack<C: ViewTuple> {
    /// Shared, because the element keeps the view that describes it.
    content: Arc<C>,
    spacing: f32,
    alignment: crate::geometry::Alignment,
}

impl<C: ViewTuple> VStack<C> {
    /// Create a new VStack with the given content tuple
    pub fn new(content: C) -> Self {
        Self {
            content: Arc::new(content),
            spacing: 0.0,
            alignment: crate::geometry::Alignment::Center,
        }
    }

    /// Set spacing between children
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    /// Set alignment for children
    pub fn alignment(mut self, alignment: crate::geometry::Alignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Get spacing
    pub fn get_spacing(&self) -> f32 {
        self.spacing
    }

    /// Get alignment
    pub fn get_alignment(&self) -> crate::geometry::Alignment {
        self.alignment
    }
}

impl<C: ViewTuple + Clone> Clone for VStack<C> {
    fn clone(&self) -> Self {
        Self {
            content: Arc::clone(&self.content),
            spacing: self.spacing,
            alignment: self.alignment,
        }
    }
}

impl<C: ViewTuple + Clone + 'static> View for VStack<C> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| VStackRenderObject::new(view.spacing, view.alignment),
            Some(|render: &mut VStackRenderObject, view: &Self| {
                if render.spacing == view.spacing && render.alignment == view.alignment {
                    return crate::element::UpdateResult::NoChange;
                }
                render.spacing = view.spacing;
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

/// VStack RenderObject - handles vertical layout
pub struct VStackRenderObject {
    spacing: f32,
    alignment: crate::geometry::Alignment,
    size: Size,
    child_sizes: Vec<Size>,
    greedy_indices: Vec<usize>,
    measured: super::measured::Measured,
    /// Whether the last layout divided remaining space among children.
    shares_space: bool,
}

impl VStackRenderObject {
    pub fn new(spacing: f32, alignment: crate::geometry::Alignment) -> Self {
        Self {
            spacing,
            alignment,
            size: Size::ZERO,
            child_sizes: Vec::new(),
            greedy_indices: Vec::new(),
            measured: Default::default(),
            shares_space: false,
        }
    }
}

impl ElementRenderObject for VStackRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn hugs_content(&self, children: &[Box<dyn Element>]) -> (bool, bool) {
        super::hugs_content(children)
    }

    fn keeps_leaving_children(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size {
            width: constraints.min_width.min(constraints.max_width),
            height: constraints.min_height.min(constraints.max_height),
        };
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        if crate::debug::is_enabled() {
            crate::logln!(
                "[VStackRenderObject::layout] START: constraints=({:?}, {:?}) -> ({:?}, {:?})",
                constraints.min_width,
                constraints.min_height,
                constraints.max_width,
                constraints.max_height
            );
        }
        let child_count = children.len();
        let spacing_total = if child_count > 1 {
            (child_count - 1) as f32 * self.spacing
        } else {
            0.0
        };

        let mut fixed_total_height: f32 = 0.0;
        let mut max_width: f32 = 0.0;
        let flex_total: u32 = children.iter().map(|child| child.flex_factor()).sum();
        // Without a limit this is what has to be filled, or zero.
        let room = constraints.height_to_fill();
        let room = if room.is_finite() { room } else { 0.0 };
        self.greedy_indices.clear();
        self.child_sizes.clear();
        self.child_sizes.resize(child_count, Size::ZERO);
        self.measured.begin(children);

        for (index, child) in children.iter_mut().enumerate() {
            let flex = child.flex_factor();

            if flex == 0 {
                // Explicit fillers need only the final allocation. Measuring
                // them at the whole stack extent first can clamp a nested
                // scroller and destroy its position before the final layout.
                if room > 0.0 && child.fill_height() {
                    self.greedy_indices.push(index);
                    continue;
                }
                let fill_cross = child.fill_width();
                let child_constraints = if fill_cross {
                    LayoutConstraints::new(0.0, f32::INFINITY, 0.0, constraints.max_height)
                } else {
                    LayoutConstraints::new(0.0, constraints.max_width, 0.0, constraints.max_height)
                };
                let child_size = self
                    .measured
                    .layout(index, child.as_mut(), child_constraints);
                self.child_sizes[index] = child_size;
                // Hitting a height cap does not make intrinsic content
                // flexible. Re-measuring such nested stacks doubles work at
                // every overflowing ancestor. Only fill-height children opt
                // into sharing the remaining main-axis space.
                fixed_total_height += child_size.height;
                max_width = max_width.max(child_size.width);
            }
        }

        // Fillers come before spacers, which get what is left. A spacer allows
        // a filler to stay smaller than its share, for example in a frame with
        // a limit. The others then share what it leaves.
        while flex_total > 0 && !self.greedy_indices.is_empty() {
            let count = self.greedy_indices.len();
            let share = (room - fixed_total_height - spacing_total).max(0.0) / count as f32;
            for &index in self.greedy_indices.iter() {
                let child_constraints = LayoutConstraints {
                    min_width: 0.0,
                    max_width: constraints.max_width,
                    min_height: 0.0,
                    max_height: share,
                };
                self.child_sizes[index] =
                    self.measured
                        .layout(index, children[index].as_mut(), child_constraints);
            }
            let child_sizes = &self.child_sizes;
            self.greedy_indices.retain(|&index| {
                let child_size = child_sizes[index];
                let wants_more = child_size.height + 0.5 >= share;
                if !wants_more {
                    fixed_total_height += child_size.height;
                    max_width = max_width.max(child_size.width);
                }
                wants_more
            });
            if self.greedy_indices.len() < count {
                continue;
            }
            if !constraints.grows_height() {
                for &index in self.greedy_indices.iter() {
                    let child_size = self.child_sizes[index];
                    fixed_total_height += child_size.height;
                    max_width = max_width.max(child_size.width);
                }
                self.greedy_indices.clear();
            }
            break;
        }

        if !self.greedy_indices.is_empty() {
            let share = (room - fixed_total_height - spacing_total).max(0.0)
                / self.greedy_indices.len() as f32;
            for &index in self.greedy_indices.iter() {
                let child = &mut children[index];
                let child_constraints = LayoutConstraints {
                    min_width: 0.0,
                    max_width: constraints.max_width,
                    min_height: share,
                    // Content in a page that scrolls can need more.
                    max_height: if constraints.grows_height() {
                        f32::INFINITY
                    } else {
                        share
                    },
                };
                let child_size = self
                    .measured
                    .layout(index, child.as_mut(), child_constraints);
                self.child_sizes[index] = child_size;
                fixed_total_height += child_size.height;
                max_width = max_width.max(child_size.width);
            }
        }

        let max_height_finite = room > 0.0;
        let remaining_height = if max_height_finite {
            (room - fixed_total_height - spacing_total).max(0.0)
        } else {
            0.0
        };
        let mut total_height = fixed_total_height + spacing_total;

        for (i, child) in children.iter_mut().enumerate() {
            let flex = child.flex_factor();
            if flex > 0 {
                let share = if flex_total > 0 {
                    remaining_height / flex_total as f32 * flex as f32
                } else {
                    remaining_height
                };
                let child_constraints = LayoutConstraints {
                    min_width: 0.0,
                    max_width: constraints.max_width,
                    min_height: if max_height_finite { share } else { 0.0 },
                    max_height: if max_height_finite { share } else { 0.0 },
                };
                let child_size = self.measured.layout(i, child.as_mut(), child_constraints);
                self.child_sizes[i] = child_size;
                total_height += child_size.height;
                max_width = max_width.max(child_size.width);
            }
        }

        if crate::debug::is_enabled() {
            crate::logln!(
                "[VStackRenderObject::layout] after measuring: total_height={}, max_width={}",
                total_height,
                max_width
            );
        }

        let final_width = if constraints.min_width == constraints.max_width
            && constraints.min_width.is_finite()
            && constraints.min_width > 0.0
        {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[VStackRenderObject::layout] tight width detected, using constraint max_width"
                );
            }
            constraints.max_width
        } else {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[VStackRenderObject::layout] loose width, using max_width from content"
                );
            }
            // Fill-width children are measured without a width limit (a text
            // view then asks for its default 400 px); never exceed the offer.
            let width = max_width.min(constraints.max_width);
            if constraints.grows_width() {
                width.max(constraints.min_width)
            } else {
                width
            }
        };

        let final_height = if constraints.min_height == constraints.max_height
            && constraints.min_height.is_finite()
            && constraints.min_height > 0.0
        {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[VStackRenderObject::layout] tight height detected, using constraint max_height"
                );
            }
            constraints.max_height
        } else if constraints.max_height.is_finite() {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[VStackRenderObject::layout] loose height with finite max, using min(total_height, max_height)"
                );
            }
            total_height.min(constraints.max_height)
        } else {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[VStackRenderObject::layout] loose height with inf max, using total_height"
                );
            }
            total_height.max(constraints.min_height)
        };

        for (index, child) in children.iter_mut().enumerate() {
            let fills = child.fill_width();
            // Measured without a limit, a view that takes the offered width
            // has not seen it yet.
            let unseen = constraints.grows_width() && self.child_sizes[index].width < final_width;
            if !fills && !unseen {
                continue;
            }
            let height = self.child_sizes[index].height;
            let child_constraints = LayoutConstraints {
                min_width: if fills { final_width } else { 0.0 },
                max_width: final_width,
                min_height: height,
                max_height: height,
            };
            let child_size = self
                .measured
                .layout(index, child.as_mut(), child_constraints);
            self.child_sizes[index] = child_size;
        }

        let mut child_y_offset = 0.0;
        for (i, child) in children.iter_mut().enumerate() {
            let child_size = self.child_sizes[i];
            let child_x = self.alignment.align_x(final_width, child_size.width);
            child.set_position(Point::new(child_x, child_y_offset));
            child_y_offset += child_size.height;
            if i < child_count.saturating_sub(1) {
                child_y_offset += self.spacing;
            }
        }

        self.shares_space = flex_total > 0 || !self.greedy_indices.is_empty();
        self.size = Size {
            width: final_width,
            height: final_height,
        };
        if crate::debug::is_enabled() {
            crate::logln!(
                "[VStackRenderObject::layout] FINAL: size={}x{}",
                final_width,
                final_height
            );
        }
        self.size
    }

    fn relayout_child(&mut self, index: usize, children: &mut [Box<dyn Element>]) -> Option<bool> {
        if !self.measured.knows(children.len()) {
            return None;
        }
        let child = children.get_mut(index)?;
        if self.shares_space {
            return self.measured.relayout(index, child.as_mut());
        }
        let size = self.measured.relayout_across(
            index,
            child.as_mut(),
            |size| (size.height, size.width),
            self.size.width,
        )?;
        self.child_sizes[index] = size;
        child.set_position(Point::new(
            self.alignment.align_x(self.size.width, size.width),
            child.position().y,
        ));
        Some(true)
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
        // Container doesn't directly render.
    }
}
