//! Insertion and removal transitions.

use crate::animation::{
    Animated, Transition,
    transition::{Effect, IDENTITY, Presentation},
};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, ScrollOffsetUpdate,
    UpdateResult,
};
use crate::geometry::{Affine, Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use core::{any::Any, time::Duration};

/// A view that animates when it is inserted into or removed from its parent.
#[derive(Clone)]
pub struct TransitionView<V: View> {
    inner: V,
    transition: Transition,
}

impl<V: View> TransitionView<V> {
    pub fn new(inner: V, transition: Transition) -> Self {
        Self { inner, transition }
    }

    pub fn inner(&self) -> &V {
        &self.inner
    }
}

impl<V: View + Clone> View for TransitionView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| TransitionRenderObject::new(view.transition),
            |render, view| {
                // Only the next insertion or removal reads the description.
                render.transition = view.transition;
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.inner.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Presents one child somewhere between absent and present.
pub struct TransitionRenderObject {
    transition: Transition,
    presentation: Animated<Presentation>,
    // Anchor of the scale and rotation, in units of the view's size.
    anchor: Point,
    leaving: bool,
    size: Size,
}

impl TransitionRenderObject {
    fn new(transition: Transition) -> Self {
        Self {
            transition,
            presentation: Animated::new(IDENTITY),
            anchor: Point::ZERO,
            leaving: false,
            size: Size::ZERO,
        }
    }

    fn animate(&mut self, target: Presentation, effect: Effect) {
        let transaction = crate::animation::current_transaction();
        let animation = effect
            .animation
            .filter(|_| !transaction.disables_animations)
            .or(transaction.effective_animation())
            .map(|animation| animation.once());
        self.presentation.retarget(target, animation);
    }

    pub(crate) fn begin_insertion(&mut self) {
        let effect = self.transition.insertion;
        self.presentation = Animated::new(effect.hidden);
        self.anchor = effect.anchor.unwrap_or_default().unit_point();
        self.animate(IDENTITY, effect);
    }

    /// Start leaving. Returns false when there is no motion to wait for.
    pub(crate) fn begin_removal(&mut self) -> bool {
        let effect = self.transition.removal;
        if effect.hidden == IDENTITY {
            return false;
        }
        // An interrupted insertion keeps its anchor, so nothing jumps.
        if !self.presentation.is_active() {
            self.anchor = effect.anchor.unwrap_or_default().unit_point();
        }
        self.animate(effect.hidden, effect);
        self.leaving = self.presentation.is_active();
        self.leaving
    }

    pub(crate) fn cancel_removal(&mut self) {
        self.leaving = false;
        self.animate(IDENTITY, self.transition.insertion);
    }

    /// Displayed translation, including any part relative to the view's size.
    pub fn offset(&self) -> Point {
        let [_, x, y, widths, heights, ..] = self.presentation.value();
        Point::new(x + widths * self.size.width, y + heights * self.size.height)
    }
}

impl ElementRenderObject for TransitionRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    // Descendants keep their own hit regions, as with offset and opacity.
    fn hit_test(&self, _point: Point) -> bool {
        false
    }

    fn is_leaving(&self) -> bool {
        self.leaving
    }

    fn presentation_affects_subtree_bounds(&self) -> bool {
        true
    }

    // At rest this is an ordinary wrapper, so retained layers stay available.
    fn has_opacity_scope(&self) -> bool {
        self.presentation.is_active()
            || self.subtree_opacity() != 1.0
            || self.subtree_transform().is_some()
    }

    fn subtree_transform(&self) -> Option<Affine> {
        let [.., scale, degrees] = self.presentation.value();
        let offset = self.offset();
        let anchor = Point::new(
            offset.x + self.anchor.x * self.size.width,
            offset.y + self.anchor.y * self.size.height,
        );
        Affine::scale_rotate(scale, scale, degrees, anchor).unless_identity()
    }

    fn subtree_opacity(&self) -> f32 {
        self.presentation.value()[0].clamp(0.0, 1.0)
    }

    fn update_needs_composite(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        false
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn has_visual_animation(&self) -> bool {
        self.presentation.is_active()
    }

    fn advance_visual_animation(&mut self, delta: Duration) -> bool {
        self.presentation.advance(delta)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.presentation.finish()
    }

    fn apply_scroll_offset(&mut self, children: &mut [Box<dyn Element>]) -> ScrollOffsetUpdate {
        let offset = self.offset();
        let mut changed = false;
        for child in children {
            if child.position() != offset {
                child.set_position(offset);
                changed = true;
            }
        }
        if changed {
            ScrollOffsetUpdate::NeedsComposite
        } else {
            ScrollOffsetUpdate::None
        }
    }

    fn apply_view_scroll_offset(
        &mut self,
        children: &mut [Box<dyn Element>],
    ) -> ScrollOffsetUpdate {
        self.apply_scroll_offset(children)
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let Some(child) = children.first_mut() else {
            return self.layout(constraints);
        };
        self.size = child.layout(constraints);
        child.set_position(self.offset());
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
