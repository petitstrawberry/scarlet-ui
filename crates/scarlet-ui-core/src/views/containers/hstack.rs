//! HStack - Horizontal stack layout container
//!
//! Arranges children in a horizontal row with spacing.

use super::ViewTuple;
use crate::element::{ChildViews, Element, ElementRenderObject, LayoutConstraints, RenderElement};
use crate::geometry::{Point, Size};
use crate::view::View;
use crate::views::preference::content_of;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

/// HStack View - arranges children horizontally
///
/// # Examples
///
/// ```rust
/// use scarlet_ui_core::{HStack, Spacer, Text};
///
/// let stack = HStack::new((
///     Text::new("Left"),
///     Spacer::new(),
///     Text::new("Right"),
/// ))
/// .spacing(10.0);
/// ```
pub struct HStack<C: ViewTuple> {
    /// Shared, because the element keeps the view that describes it.
    content: Arc<C>,
    spacing: f32,
    alignment: crate::geometry::Alignment,
}

impl<C: ViewTuple> HStack<C> {
    /// Create a new HStack with the given content tuple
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

impl<C: ViewTuple + Clone> Clone for HStack<C> {
    fn clone(&self) -> Self {
        Self {
            content: Arc::clone(&self.content),
            spacing: self.spacing,
            alignment: self.alignment,
        }
    }
}

impl<C: ViewTuple + Clone + 'static> View for HStack<C> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| HStackRenderObject::new(view.spacing, view.alignment),
            Some(|render: &mut HStackRenderObject, view: &Self| {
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

/// HStack RenderObject - handles horizontal layout
pub struct HStackRenderObject {
    spacing: f32,
    alignment: crate::geometry::Alignment,
    size: Size,
    child_sizes: Vec<Size>,
    greedy_indices: Vec<usize>,
    measured: super::measured::Measured,
    /// Whether the last layout divided remaining space among children.
    shares_space: bool,
}

impl HStackRenderObject {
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

/// Whether `element` lays out several children (a stack, say) rather than
/// wrapping a single one in modifiers.
fn is_container(element: &dyn Element) -> bool {
    let mut element = element;
    loop {
        if let Some(content) = content_of(element) {
            element = content;
            continue;
        }
        match element.children() {
            [] => return false,
            [only] => element = only.as_ref(),
            _ => return true,
        }
    }
}

impl HStackRenderObject {
    /// Narrows the widest fixed children until the row fits `available`,
    /// leaving narrower ones alone: the width cap is lowered like a water
    /// level, so a long label shortens before a one-letter mark does.
    /// Children that keep their width (fixed frames, icons) are skipped, and
    /// so are nested stacks that already fill what they were offered: laying
    /// those out again would repeat their whole subtree at every level.
    /// Returns the new total width of the fixed children.
    fn narrow_to_fit(
        &mut self,
        children: &mut [Box<dyn Element>],
        constraints: LayoutConstraints,
        mut total: f32,
        available: f32,
    ) -> f32 {
        let mut candidates: Vec<usize> = (0..children.len())
            .filter(|&index| {
                let width = self.child_sizes[index].width;
                width > 0.0
                    && children[index].flex_factor() == 0
                    && !self.greedy_indices.contains(&index)
                    && !(is_container(children[index].as_ref())
                        && width + 0.5 >= constraints.max_width)
            })
            .collect();
        for _ in 0..3 {
            let excess = total - available.max(0.0);
            if excess <= 0.5 || candidates.is_empty() {
                break;
            }
            // The level where the widths above it add up to the excess.
            let mut widths: Vec<f32> = candidates
                .iter()
                .map(|&index| self.child_sizes[index].width)
                .collect();
            widths.sort_by(|a, b| b.total_cmp(a));
            let mut level = 0.0;
            let mut above = 0.0;
            for (count, width) in widths.iter().enumerate() {
                above += width;
                let candidate = (above - excess) / (count + 1) as f32;
                if widths.get(count + 1).is_none_or(|next| candidate >= *next) {
                    level = candidate.max(0.0);
                    break;
                }
            }
            let mut narrowed = Vec::new();
            for &index in &candidates {
                let old = self.child_sizes[index];
                if old.width <= level + 0.5 {
                    narrowed.push(index);
                    continue;
                }
                let size = children[index].layout(LayoutConstraints::new(
                    0.0,
                    level,
                    0.0,
                    constraints.max_height,
                ));
                if size.width < old.width - 0.5 && size.width > 0.0 {
                    narrowed.push(index);
                }
                total += size.width - old.width;
                self.child_sizes[index] = size;
            }
            // Only children that gave way can be asked again.
            candidates = narrowed;
        }
        total
    }
}

impl ElementRenderObject for HStackRenderObject {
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
                "[HStackRenderObject::layout] START: constraints=({:?}, {:?}) -> ({:?}, {:?})",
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

        let mut fixed_total_width: f32 = 0.0;
        let mut max_height: f32 = 0.0;
        let flex_total: u32 = children.iter().map(|child| child.flex_factor()).sum();
        // Without a limit this is what has to be filled, or zero.
        let room = constraints.width_to_fill();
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
                if room > 0.0 && child.fill_width() {
                    self.greedy_indices.push(index);
                    continue;
                }
                let fill_cross = child.fill_height();
                let child_constraints = if fill_cross {
                    LayoutConstraints::new(0.0, constraints.max_width, 0.0, f32::INFINITY)
                } else {
                    LayoutConstraints::new(0.0, constraints.max_width, 0.0, constraints.max_height)
                };
                let child_size = self
                    .measured
                    .layout(index, child.as_mut(), child_constraints);
                self.child_sizes[index] = child_size;
                // Intrinsic content can hit the width cap without requesting
                // expansion. Only explicit fill-width children share space.
                fixed_total_width += child_size.width;
                max_height = max_height.max(child_size.height);
            }
        }

        if constraints.max_width.is_finite()
            && fixed_total_width + spacing_total > constraints.max_width + 0.5
        {
            self.measured.set_opaque();
            fixed_total_width = self.narrow_to_fit(
                children,
                constraints,
                fixed_total_width,
                constraints.max_width - spacing_total,
            );
            max_height = self
                .child_sizes
                .iter()
                .enumerate()
                .filter(|(index, _)| !self.greedy_indices.contains(index))
                .map(|(_, size)| size.height)
                .fold(0.0, f32::max);
        }

        // Fillers come before spacers, which get what is left. A spacer allows
        // a filler to stay smaller than its share, for example in a frame with
        // a limit. The others then share what it leaves.
        while flex_total > 0 && !self.greedy_indices.is_empty() {
            let count = self.greedy_indices.len();
            let share = (room - fixed_total_width - spacing_total).max(0.0) / count as f32;
            for &index in self.greedy_indices.iter() {
                let child_constraints = LayoutConstraints {
                    min_width: 0.0,
                    max_width: share,
                    min_height: 0.0,
                    max_height: constraints.max_height,
                };
                self.child_sizes[index] =
                    self.measured
                        .layout(index, children[index].as_mut(), child_constraints);
            }
            let child_sizes = &self.child_sizes;
            self.greedy_indices.retain(|&index| {
                let child_size = child_sizes[index];
                let wants_more = child_size.width + 0.5 >= share;
                if !wants_more {
                    fixed_total_width += child_size.width;
                    max_height = max_height.max(child_size.height);
                }
                wants_more
            });
            if self.greedy_indices.len() < count {
                continue;
            }
            if !constraints.grows_width() {
                for &index in self.greedy_indices.iter() {
                    let child_size = self.child_sizes[index];
                    fixed_total_width += child_size.width;
                    max_height = max_height.max(child_size.height);
                }
                self.greedy_indices.clear();
            }
            break;
        }

        if !self.greedy_indices.is_empty() {
            let share = (room - fixed_total_width - spacing_total).max(0.0)
                / self.greedy_indices.len() as f32;
            for &index in self.greedy_indices.iter() {
                let child = &mut children[index];
                let child_constraints = LayoutConstraints {
                    min_width: share,
                    // Content in a page that scrolls can need more.
                    max_width: if constraints.grows_width() {
                        f32::INFINITY
                    } else {
                        share
                    },
                    min_height: 0.0,
                    max_height: constraints.max_height,
                };
                let child_size = self
                    .measured
                    .layout(index, child.as_mut(), child_constraints);
                self.child_sizes[index] = child_size;
                fixed_total_width += child_size.width;
                max_height = max_height.max(child_size.height);
            }
        }

        let max_width_finite = room > 0.0;
        let remaining_width = if max_width_finite {
            (room - fixed_total_width - spacing_total).max(0.0)
        } else {
            0.0
        };

        for (i, child) in children.iter_mut().enumerate() {
            let flex = child.flex_factor();
            if flex > 0 {
                let share = if flex_total > 0 {
                    remaining_width / flex_total as f32 * flex as f32
                } else {
                    remaining_width
                };
                let child_constraints = LayoutConstraints {
                    min_width: if max_width_finite { share } else { 0.0 },
                    max_width: if max_width_finite { share } else { 0.0 },
                    min_height: 0.0,
                    max_height: constraints.max_height,
                };
                let child_size = self.measured.layout(i, child.as_mut(), child_constraints);
                self.child_sizes[i] = child_size;
                fixed_total_width += child_size.width;
                max_height = max_height.max(child_size.height);
            }
        }

        let final_height = if constraints.min_height == constraints.max_height
            && constraints.min_height.is_finite()
            && constraints.min_height > 0.0
        {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[HStackRenderObject::layout] tight height detected, using constraint max_height"
                );
            }
            constraints.max_height
        } else if constraints.max_height.is_finite() {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[HStackRenderObject::layout] loose height with finite max, using min(max_height, max_height)"
                );
            }
            max_height.min(constraints.max_height)
        } else {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[HStackRenderObject::layout] loose height, using max_height from content"
                );
            }
            max_height.max(constraints.min_height)
        };

        let final_width = if constraints.min_width == constraints.max_width
            && constraints.min_width.is_finite()
            && constraints.min_width > 0.0
        {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[HStackRenderObject::layout] tight width detected, using constraint max_width"
                );
            }
            constraints.max_width
        } else {
            if crate::debug::is_enabled() {
                crate::logln!(
                    "[HStackRenderObject::layout] loose width, using child_x_offset from content"
                );
            }
            let width = (fixed_total_width + spacing_total).min(constraints.max_width);
            if constraints.grows_width() {
                width.max(constraints.min_width)
            } else {
                width
            }
        };

        for (index, child) in children.iter_mut().enumerate() {
            let fills = child.fill_height();
            // Measured without a limit, a view that takes the offered height
            // has not seen it yet.
            let unseen =
                constraints.grows_height() && self.child_sizes[index].height < final_height;
            if !fills && !unseen {
                continue;
            }
            let width = self.child_sizes[index].width;
            let child_constraints = LayoutConstraints {
                min_width: width,
                max_width: width,
                min_height: if fills { final_height } else { 0.0 },
                max_height: final_height,
            };
            let child_size = self
                .measured
                .layout(index, child.as_mut(), child_constraints);
            self.child_sizes[index] = child_size;
        }

        let mut child_x_offset = 0.0;
        for (i, child) in children.iter_mut().enumerate() {
            let child_size = self.child_sizes[i];
            let child_y = self.alignment.align_y(final_height, child_size.height);
            child.set_position(Point::new(child_x_offset, child_y));
            child_x_offset += child_size.width;
            if i < child_count.saturating_sub(1) {
                child_x_offset += self.spacing;
            }
        }

        self.shares_space = flex_total > 0 || !self.greedy_indices.is_empty();
        self.size = Size {
            width: final_width,
            height: final_height,
        };
        if crate::debug::is_enabled() {
            crate::logln!(
                "[HStackRenderObject::layout] FINAL: size={}x{}",
                self.size.width,
                self.size.height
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
            |size| (size.width, size.height),
            self.size.height,
        )?;
        self.child_sizes[index] = size;
        child.set_position(Point::new(
            child.position().x,
            self.alignment.align_y(self.size.height, size.height),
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
