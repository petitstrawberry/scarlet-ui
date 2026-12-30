//! Layout modifiers applied to one another, as a single element.
//!
//! `.padding(8.0).alignment(..).frame(..)` only computes a size and a position.
//! The type of the view tells the whole chain, so one element computes them
//! together instead of a tree of elements with one child each.

use super::{
    AlignmentRenderObject, AspectRatioRenderObject, FrameRenderObject, PaddingRenderObject,
};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::view::View;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

/// What a layout modifier arranges.
pub(super) trait Content {
    fn is_empty(&self) -> bool;
    /// Return the largest size that is chosen.
    fn layout(&mut self, constraints: LayoutConstraints) -> Size;
    /// Set the position for each size that was chosen.
    fn place(&mut self, origin: &dyn Fn(Size) -> Point);
    /// See [`Element::hugs_content`].
    fn hugs(&self) -> (bool, bool);
}

impl Content for &mut [Box<dyn Element>] {
    fn is_empty(&self) -> bool {
        <[_]>::is_empty(self)
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.iter_mut().fold(Size::ZERO, |largest, child| {
            let size = child.layout(constraints);
            Size::new(
                largest.width.max(size.width),
                largest.height.max(size.height),
            )
        })
    }

    fn place(&mut self, origin: &dyn Fn(Size) -> Point) {
        for child in self.iter_mut() {
            child.set_position(origin(child.bounds().size));
        }
    }

    fn hugs(&self) -> (bool, bool) {
        match &**self {
            [child] => child.hugs_content(),
            _ => (false, false),
        }
    }
}

/// The render object that a modifier has on its own.
#[doc(hidden)]
pub enum LayoutStep {
    Padding(PaddingRenderObject),
    Alignment(AlignmentRenderObject),
    Frame(FrameRenderObject),
    AspectRatio(AspectRatioRenderObject),
}

impl LayoutStep {
    fn arrange(&mut self, constraints: LayoutConstraints, content: &mut dyn Content) -> Size {
        match self {
            Self::Padding(step) => step.arrange(constraints, content),
            Self::Alignment(step) => step.arrange(constraints, content),
            Self::Frame(step) => step.arrange(constraints, content),
            Self::AspectRatio(step) => step.arrange(constraints, content),
        }
    }

    fn hugs_content(&self, content: (bool, bool)) -> (bool, bool) {
        match self {
            Self::Padding(_) => content,
            // It takes the space to align its content in.
            Self::Alignment(_) => (false, false),
            Self::Frame(step) => step.hugs(content),
            // The space decides its size.
            Self::AspectRatio(_) => (false, false),
        }
    }

    fn object(&self) -> &dyn ElementRenderObject {
        match self {
            Self::Padding(step) => step,
            Self::Alignment(step) => step,
            Self::Frame(step) => step,
            Self::AspectRatio(step) => step,
        }
    }

    fn object_mut(&mut self) -> &mut dyn ElementRenderObject {
        match self {
            Self::Padding(step) => step,
            Self::Alignment(step) => step,
            Self::Frame(step) => step,
            Self::AspectRatio(step) => step,
        }
    }
}

/// A view that does nothing but arrange its content.
#[doc(hidden)]
pub trait LayoutModifier {
    fn content(&self) -> &dyn View;
    fn create_step(&self) -> LayoutStep;
    /// Take over the values of this view into the step of an earlier one.
    fn update_step(&self, step: &mut LayoutStep) -> UpdateResult;
}

/// The element for a chain that starts with `view`, or `None` for a modifier
/// whose content is something else.
pub(super) fn create_element<V: View + LayoutModifier + Clone>(
    view: &V,
) -> Option<Box<dyn Element>> {
    view.content().layout_modifier()?;
    Some(Box::new(RenderElement::with_view_content(
        view.clone(),
        |view| ChainRenderObject::new(view),
        |render, view| render.update_steps(view),
        |view| {
            let mut content = view.content();
            while let Some(modifier) = content.layout_modifier() {
                content = modifier.content();
            }
            content
        },
    )))
}

struct PlacedStep {
    step: LayoutStep,
    /// Where it puts its content.
    content: Point,
}

/// The steps of a chain, the outermost first.
pub(crate) struct ChainRenderObject {
    steps: Vec<PlacedStep>,
    constraints: Option<LayoutConstraints>,
}

impl ChainRenderObject {
    fn new(first: &dyn LayoutModifier) -> Self {
        let mut steps = Vec::new();
        let mut next = Some(first);
        while let Some(modifier) = next {
            steps.push(PlacedStep {
                step: modifier.create_step(),
                content: Point::ZERO,
            });
            next = modifier.content().layout_modifier();
        }
        steps.shrink_to_fit();
        Self {
            steps,
            constraints: None,
        }
    }

    fn update_steps(&mut self, first: &dyn LayoutModifier) -> UpdateResult {
        let mut result = UpdateResult::NoChange;
        let mut next = Some(first);
        for placed in &mut self.steps {
            let Some(modifier) = next else {
                return UpdateResult::Replaced;
            };
            match modifier.update_step(&mut placed.step) {
                UpdateResult::NoChange => {}
                UpdateResult::Updated => result = UpdateResult::Updated,
                UpdateResult::Replaced => return UpdateResult::Replaced,
            }
            next = modifier.content().layout_modifier();
        }
        if next.is_some() {
            return UpdateResult::Replaced;
        }
        result
    }

    /// Whether a frame or a ratio decides that this takes all the offered width.
    pub(crate) fn explicit_fill_width(&self) -> Option<bool> {
        self.explicit_dimension(FrameRenderObject::width_value)
    }

    /// Whether a frame or a ratio decides that this takes all the offered height.
    pub(crate) fn explicit_fill_height(&self) -> Option<bool> {
        self.explicit_dimension(FrameRenderObject::height_value)
    }

    pub(crate) fn has_fixed_frame(&self) -> bool {
        (self.steps.iter())
            .any(|placed| matches!(&placed.step, LayoutStep::Frame(frame) if frame.is_fixed()))
    }

    fn explicit_dimension(&self, value: fn(&FrameRenderObject) -> Option<f32>) -> Option<bool> {
        self.steps.iter().find_map(|placed| match &placed.step {
            LayoutStep::Frame(frame) => value(frame).map(|value| !value.is_finite()),
            LayoutStep::AspectRatio(step) if step.sets_size() => Some(false),
            _ => None,
        })
    }

    fn any_step(&mut self, mut action: impl FnMut(&mut dyn ElementRenderObject) -> bool) -> bool {
        self.steps.iter_mut().fold(false, |changed, placed| {
            action(placed.step.object_mut()) | changed
        })
    }
}

/// The steps within one, with the elements within them all.
struct Inner<'a> {
    steps: &'a mut [PlacedStep],
    children: &'a mut [Box<dyn Element>],
    size: Size,
    position: Point,
}

impl Content for Inner<'_> {
    fn is_empty(&self) -> bool {
        false
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = arrange(self.steps, constraints, self.children);
        self.size
    }

    fn place(&mut self, origin: &dyn Fn(Size) -> Point) {
        self.position = origin(self.size);
    }

    fn hugs(&self) -> (bool, bool) {
        hugs(self.steps, self.children)
    }
}

/// Whether steps around an element that hugs its content do so as well.
fn hugs(steps: &[PlacedStep], children: &[Box<dyn Element>]) -> (bool, bool) {
    let [child] = children else {
        return (false, false);
    };
    let content = child.hugs_content();
    steps
        .iter()
        .rev()
        .fold(content, |content, placed| placed.step.hugs_content(content))
}

fn arrange(
    steps: &mut [PlacedStep],
    constraints: LayoutConstraints,
    mut children: &mut [Box<dyn Element>],
) -> Size {
    let Some((first, steps)) = steps.split_first_mut() else {
        return children.layout(constraints);
    };
    if steps.is_empty() {
        return first.step.arrange(constraints, &mut children);
    }
    let mut inner = Inner {
        steps,
        children,
        size: Size::ZERO,
        position: Point::ZERO,
    };
    let size = first.step.arrange(constraints, &mut inner);
    first.content = inner.position;
    size
}

impl ElementRenderObject for ChainRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn keeps_hits_inside(&self) -> bool {
        let bounds = Rect::new(Point::ZERO, self.size());
        let mut origin = Point::ZERO;
        self.steps.iter().all(|placed| {
            let inside = bounds.encloses(&Rect::new(origin, placed.step.object().size()));
            origin = Point::new(origin.x + placed.content.x, origin.y + placed.content.y);
            inside
        })
    }

    fn hugs_content(&self, children: &[Box<dyn Element>]) -> (bool, bool) {
        hugs(&self.steps, children)
    }

    fn decides_size(&self) -> (bool, bool) {
        let first = self.steps.first();
        first.map_or((false, false), |placed| placed.step.object().decides_size())
    }

    fn keep_layout(&mut self, constraints: LayoutConstraints) {
        self.constraints = Some(constraints);
    }

    fn animates_child_positions(&self) -> bool {
        self.steps
            .iter()
            .any(|placed| placed.step.object().animates_child_positions())
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn has_visual_animation(&self) -> bool {
        self.steps
            .iter()
            .any(|placed| placed.step.object().has_visual_animation())
    }

    fn advance_visual_animation(&mut self, delta: Duration) -> bool {
        self.any_step(|step| step.advance_visual_animation(delta))
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.any_step(|step| step.finish_visual_animation())
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layout_with_children(constraints, &mut [])
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.constraints = Some(constraints);
        let size = arrange(&mut self.steps, constraints, children);
        // The last step placed the child within itself.
        let within = self.steps.iter().fold(Point::ZERO, |sum, placed| {
            Point::new(sum.x + placed.content.x, sum.y + placed.content.y)
        });
        for child in children {
            let position = child.position();
            child.set_position(Point::new(position.x + within.x, position.y + within.y));
        }
        size
    }

    fn relayout_child(&mut self, index: usize, children: &mut [Box<dyn Element>]) -> Option<bool> {
        let constraints = self.constraints?;
        children.get_mut(index)?.begin_layout();
        let size = self.size();
        Some(self.layout_with_children(constraints, children) == size)
    }

    fn size(&self) -> Size {
        self.steps
            .first()
            .map_or(Size::ZERO, |placed| placed.step.object().size())
    }

    fn hit_test(&self, point: Point) -> bool {
        // Content can reach out of the step around it.
        let mut origin = Point::ZERO;
        self.steps.iter().any(|placed| {
            let hit = Rect::new(origin, placed.step.object().size()).contains(point);
            origin = Point::new(origin.x + placed.content.x, origin.y + placed.content.y);
            hit
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {}
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
