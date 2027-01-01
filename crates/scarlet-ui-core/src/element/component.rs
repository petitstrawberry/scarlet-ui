//! ComponentElement - wraps Views and manages their lifecycle
//!
//! ComponentElement is the bridge between Views (immutable descriptions) and
//! the element tree (mutable runtime objects).

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use super::reconcile::update_changes_nothing;
use crate::element::{ChildSlot, Element, ElementId, LayoutConstraints, LayoutState, UpdateResult};
use crate::environment::{self, Scope, Values};
use crate::geometry::{EdgeInsets, Point, Size};
use crate::pipeline::{MountContext, PipelineId};
use crate::state::{InvalidationKind, SubscriptionId};
use crate::view::View;

/// Describes the child of a component, which some components can leave out.
enum ChildBuilder<V> {
    Always(fn(&V) -> Box<dyn View>),
    Optional(fn(&V) -> Option<Box<dyn View>>),
}

impl<V> ChildBuilder<V> {
    fn build(&self, view: &V) -> Option<Box<dyn View>> {
        match self {
            Self::Always(build) => Some(build(view)),
            Self::Optional(build) => build(view),
        }
    }
}

/// Element that wraps a View and manages its lifecycle
///
/// ComponentElement is responsible for:
/// - Owning the View instance
/// - Tracking State subscriptions for rebuilds
/// - Reconciling the child View description with a retained child Element
pub struct ComponentElement<V: View + Clone> {
    id: ElementId,
    view: V,
    build_child: ChildBuilder<V>,
    child: ChildSlot,
    /// What surrounds this component, for when it rebuilds on its own.
    environment: Values,
    /// What it surrounds its child with, if that is something else.
    provides: Option<fn(&V, Values) -> Values>,
    /// What it last surrounded its child with. Kept as long as it is the same,
    /// so that the views inside can tell that nothing changed.
    provided: Values,
    /// Whether the current child has been given a position by a layout.
    placed: bool,
    size: Size,
    position: Point,
    layout_state: LayoutState,
    safe_area_insets: EdgeInsets,
    subscriptions: Vec<SubscriptionId>,
    pipeline_id: PipelineId,
    mounted: bool,
}

impl<V: View + Clone> ComponentElement<V> {
    /// Create a new ComponentElement with a View
    pub fn new(view: V) -> Self {
        Self::new_with_builder(view, default_component_child::<V>)
    }

    /// Create a new ComponentElement with an explicit child builder.
    ///
    /// # Arguments
    ///
    /// * `view` - View value owned by this component.
    /// * `build_child` - Function that builds the child View description for `view`.
    ///
    /// # Returns
    ///
    /// Component element that subscribes to `view` listenables and rebuilds
    /// its child through `build_child`.
    pub fn new_with_builder(view: V, build_child: fn(&V) -> Box<dyn View>) -> Self {
        Self::with_builder(view, ChildBuilder::Always(build_child), None)
    }

    /// Create a component whose builder can return no child. Without one it
    /// takes no space in a stack, including the stack's spacing.
    pub fn new_with_optional_builder(
        view: V,
        build_child: fn(&V) -> Option<Box<dyn View>>,
    ) -> Self {
        Self::with_builder(view, ChildBuilder::Optional(build_child), None)
    }

    /// Create a component that changes the environment of its child.
    pub(crate) fn providing_environment(
        view: V,
        build_child: fn(&V) -> Box<dyn View>,
        provides: fn(&V, Values) -> Values,
    ) -> Self {
        Self::with_builder(view, ChildBuilder::Always(build_child), Some(provides))
    }

    fn with_builder(
        view: V,
        build_child: ChildBuilder<V>,
        provides: Option<fn(&V, Values) -> Values>,
    ) -> Self {
        let id = ElementId::generate();
        let environment = environment::current();
        let provided = provides.map_or_else(Values::default, |provides| {
            provides(&view, environment.clone())
        });
        let scope = provides.map(|_| provided.enter());
        let child = build_child.build(&view).map(|child| child.create_element());
        drop(scope);
        Self {
            id,
            view,
            build_child,
            child: ChildSlot::Single(child),
            environment,
            provides,
            provided,
            placed: false,
            size: Size::ZERO,
            position: Point::ZERO,
            layout_state: LayoutState::new(),
            safe_area_insets: EdgeInsets::ZERO,
            subscriptions: Vec::new(),
            pipeline_id: PipelineId::default(),
            mounted: false,
        }
    }

    /// Get the View
    pub fn view(&self) -> &V {
        &self.view
    }

    /// Get mutable reference to the View
    pub fn view_mut(&mut self) -> &mut V {
        &mut self.view
    }

    fn subscribe_view_listenables(&mut self) {
        let listenables = self.view.listenables();
        for listenable in listenables {
            let element_id = self.id;
            let pipeline_id = self.pipeline_id;
            let invalidation_kind = listenable.invalidation_kind();
            let callback = Arc::new(move || match invalidation_kind {
                InvalidationKind::Build => {
                    crate::pipeline::mark_element_dirty(pipeline_id, element_id)
                }
                InvalidationKind::Paint | InvalidationKind::SelfPaint => {
                    crate::pipeline::mark_element_needs_paint(pipeline_id, element_id)
                }
            });
            self.subscriptions.push(listenable.subscribe_any(callback));
        }
    }

    fn unsubscribe_view_listenables(&mut self) {
        if self.subscriptions.is_empty() {
            return;
        }

        let listenables = self.view.listenables();
        for (listenable, subscription_id) in listenables.iter().zip(self.subscriptions.iter()) {
            listenable.unsubscribe(*subscription_id);
        }
        self.subscriptions.clear();
    }

    fn child_environment(&mut self) -> Scope {
        let Some(provides) = self.provides else {
            return self.environment.enter();
        };
        let provided = provides(&self.view, self.environment.clone());
        if !provided.is_same_as(&self.provided) {
            self.provided = provided;
        }
        self.provided.enter()
    }

    fn reconcile_built_child(&mut self) -> UpdateResult {
        let _environment = self.child_environment();
        let child_view = self.build_child.build(&self.view);
        let absent = !self.occupies_layout();
        let mount_context = self.mounted.then(|| MountContext::new(self.pipeline_id));
        let result = self.child.update(child_view.as_deref(), mount_context);
        // A child that returns mid-exit continues from where it is displayed.
        if absent
            && !self
                .child
                .current()
                .is_some_and(|c| c.last_layout_constraints().is_some())
        {
            self.placed = false;
        }
        result
    }

    fn finish_reconciliation(&self, result: UpdateResult) -> UpdateResult {
        if self.mounted && matches!(result, UpdateResult::Updated) {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
            UpdateResult::NoChange
        } else {
            result
        }
    }
}

fn default_component_child<V: View + Clone>(view: &V) -> Box<dyn View> {
    view.clone_view()
}

impl<V: View + Clone> crate::element::Sealed for ComponentElement<V> {}

impl<V: View + Clone> Element for ComponentElement<V> {
    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "ComponentElement"
    }

    fn view_key(&self) -> Option<&crate::view::ViewKey> {
        self.view.key()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn children(&self) -> &[Box<dyn Element>] {
        self.child.as_slice()
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        self.child.as_mut_slice()
    }

    fn occupies_layout(&self) -> bool {
        self.child
            .current()
            .is_some_and(|child| child.occupies_layout())
    }

    fn has_layout_position(&self) -> bool {
        self.placed
    }

    fn is_leaving(&self) -> bool {
        self.child.current().is_some_and(|child| child.is_leaving())
    }

    fn is_control_disabled(&self) -> bool {
        self.child
            .current()
            .is_some_and(|child| child.is_control_disabled())
    }

    fn removal_finished(&self) -> bool {
        self.child
            .current()
            .is_some_and(|child| child.removal_finished())
    }

    fn begin_insertion(&mut self) {
        if let Some(child) = self.child.current_mut() {
            child.begin_insertion();
        }
    }

    fn begin_removal(&mut self) -> bool {
        self.child
            .current_mut()
            .is_some_and(|child| child.begin_removal())
    }

    fn cancel_removal(&mut self) {
        if let Some(child) = self.child.current_mut() {
            child.cancel_removal();
        }
    }

    fn release_removed_children(&mut self) -> bool {
        let released = self.child.release_removed();
        if released && self.mounted {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
        }
        released
    }

    fn presentation_affects_subtree_bounds(&self) -> bool {
        self.child.has_leaving()
    }

    fn perform_accessibility_action(
        &mut self,
        part: u32,
        action: &crate::accessibility::AccessibilityAction,
    ) -> bool {
        // It is what its content is.
        (self.children_mut().first_mut())
            .is_some_and(|child| child.perform_accessibility_action(part, action))
    }

    fn follows(&self, view: &dyn View) -> bool {
        view.as_any().is::<V>()
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(new_typed_view) = new_view.as_any().downcast_ref::<V>() else {
            return UpdateResult::Replaced;
        };
        if update_changes_nothing(new_typed_view, &self.view, &self.environment) {
            return UpdateResult::NoChange;
        }

        if self.mounted {
            self.unsubscribe_view_listenables();
        }
        self.view = new_typed_view.clone();
        self.environment = environment::current();
        let result = self.reconcile_built_child();
        if self.mounted {
            self.subscribe_view_listenables();
        }
        self.finish_reconciliation(result)
    }

    fn rebuild(&mut self) -> UpdateResult {
        if self.mounted {
            self.unsubscribe_view_listenables();
        }
        let result = self.reconcile_built_child();
        if self.mounted {
            self.subscribe_view_listenables();
        }
        self.finish_reconciliation(result)
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.pipeline_id = ctx.pipeline_id();
        self.mounted = true;
        self.subscribe_view_listenables();

        // Mount the child
        for child in self.child.as_mut_slice() {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        // Unmount the child first
        for child in self.child.as_mut_slice() {
            child.unmount();
        }

        self.unsubscribe_view_listenables();
        self.mounted = false;
    }

    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        if self.safe_area_insets != insets {
            self.layout_state.invalidate();
        }
        self.safe_area_insets = insets;
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.placed = true;
        self.layout_state.offer(constraints);
        if self.keeps_layout(constraints) {
            return self.size;
        }
        self.layout_state.start(constraints);
        let reuse = self.layout_state.reports_changes();
        if let Some(child) = self.child.current_mut() {
            child.set_safe_area_insets(self.safe_area_insets);
            child.set_layout_reuse(reuse);
            child.begin_layout();
        }
        // Delegate layout to the child
        if let Some(child) = self.child.current_mut() {
            self.size = child.layout(constraints);
        } else {
            self.size = Size::ZERO;
        }
        if self.children().iter().all(|c| c.layout_pass().is_some()) {
            let is_plain = self.children().iter().all(|c| c.has_plain_layout());
            self.layout_state.finish(is_plain);
        }
        self.size
    }

    fn begin_layout(&mut self) {
        self.layout_state.begin();
    }

    fn set_layout_reuse(&mut self, reuse: bool) {
        self.layout_state.set_reports_changes(reuse && self.mounted);
    }

    fn invalidate_layout(&mut self) {
        self.layout_state.invalidate();
    }

    fn keeps_layout(&mut self, constraints: LayoutConstraints) -> bool {
        let Some(last) = self.layout_state.reusable() else {
            return false;
        };
        let same = last == constraints
            || (self.child.current_mut()).is_some_and(|child| child.keeps_layout(constraints));
        if same {
            self.layout_state.keep(constraints);
        }
        same
    }

    fn layout_pass(&self) -> Option<u32> {
        self.layout_state.valid_pass()
    }

    fn has_plain_layout(&self) -> bool {
        self.layout_state.is_plain()
    }

    fn keeps_hits_inside(&self) -> bool {
        self.layout_state
            .keeps_hits_inside(self.size, self.children())
    }

    fn reported_pass(&self) -> Option<u32> {
        self.layout_state.reported_pass()
    }

    fn was_offered_repeatedly(&self) -> bool {
        self.layout_state.was_offered_repeatedly()
    }

    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        self.layout_state.constraints
    }

    fn set_last_layout_constraints(&mut self, constraints: LayoutConstraints) {
        self.layout_state.constraints = Some(constraints);
    }

    fn position(&self) -> Point {
        self.position
    }

    fn set_position(&mut self, position: Point) {
        self.position = position;
    }

    fn holds_select(&self) -> bool {
        self.children().iter().any(|child| child.holds_select())
    }

    fn holds_preference_readers(&self) -> bool {
        (self.children().iter()).any(|child| child.holds_preference_readers())
    }

    fn holds_preference_writers(&self) -> bool {
        (self.children().iter()).any(|child| child.holds_preference_writers())
    }

    fn takes_viewport_hint(&self) -> bool {
        (self.children().iter()).any(|child| child.takes_viewport_hint())
    }

    fn set_viewport_hint(&mut self, viewport: crate::geometry::Rect) -> bool {
        let mut changed = false;
        for child in self.children_mut() {
            let position = child.position();
            changed |= child.set_viewport_hint(crate::geometry::Rect::from_xywh(
                viewport.origin.x - position.x,
                viewport.origin.y - position.y,
                viewport.size.width,
                viewport.size.height,
            ));
        }
        changed
    }

    fn bounds(&self) -> crate::geometry::Rect {
        crate::geometry::Rect {
            origin: self.position,
            size: self.size,
        }
    }

    fn hit_test(&self, point: Point) -> bool {
        // `point` is expressed in the parent's coordinate space. Component
        // positions are intentionally not copied into their child Elements,
        // so translate once before delegating into the component-local tree.
        let local_point = Point {
            x: point.x - self.position.x,
            y: point.y - self.position.y,
        };
        self.child
            .current()
            .is_some_and(|child| child.hit_test(local_point))
    }

    fn handle_event(&mut self, event: &crate::event::Event, phase: crate::event::Phase) -> bool {
        // Capture already visits the child separately on the dispatch path.
        if phase == crate::event::Phase::Capture {
            return false;
        }
        // Delegate to child
        if let Some(child) = self.child.current_mut() {
            child.handle_event(event, phase)
        } else {
            false
        }
    }

    fn take_window_action(&mut self) -> Option<crate::event::WindowEvent> {
        self.child
            .current_mut()
            .and_then(|child| child.take_window_action())
    }

    fn hugs_content(&self) -> (bool, bool) {
        (self.child.current()).map_or((false, false), |child| child.hugs_content())
    }

    fn fill_width(&self) -> bool {
        self.child
            .current()
            .map(|child| child.fill_width())
            .unwrap_or(false)
    }

    fn fill_height(&self) -> bool {
        self.child
            .current()
            .map(|child| child.fill_height())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::LayoutConstraints;
    use crate::views::Text;

    #[test]
    fn component_position_does_not_propagate_to_child() {
        let mut element = ComponentElement::new(Text::new("child"));

        element.layout(LayoutConstraints::loose(200.0, 100.0));
        element.set_position(Point::new(10.0, 32.0));

        assert_eq!(element.position(), Point::new(10.0, 32.0));
        assert_eq!(element.children()[0].position(), Point::ZERO);
        assert!(!element.hit_test(Point::new(1.0, 1.0)));
        assert!(element.hit_test(Point::new(11.0, 33.0)));
    }
}
