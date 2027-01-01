//! RenderElement - wraps RenderObjects for leaf elements
//!
//! RenderElement represents leaf nodes in the element tree that directly
//! render content (text, rectangles, images, etc.).

#![allow(deprecated)]

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use super::reconcile::update_changes_nothing;
use super::update_children;
use crate::element::{Element, ElementId, LayoutConstraints, LayoutState, UpdateResult};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::pipeline::layers::{LayerClip, LayerPrimitive};
use crate::pipeline::{MountContext, PipelineId};
use crate::renderer::PaintContext;
use crate::state::{InvalidationKind, SubscriptionId};
use crate::view::View;
use crate::views::containers::ViewRef;
use crate::views::controls::ControlRenderObject;

fn update_slider_value(
    render_object: &mut crate::views::SliderRenderObject,
    slider: &crate::views::Slider,
    pipeline_id: PipelineId,
    id: ElementId,
    x: f32,
) {
    let new_value = render_object.value_from_local_x(x);
    if (render_object.get_value() - new_value).abs() > 0.001 {
        render_object.set_value(new_value);
        crate::pipeline::mark_element_needs_paint(pipeline_id, id);
    }
    if (slider.get_value().get() - new_value).abs() > 0.001 {
        slider.get_value().set(new_value);
        slider.invoke_on_change(new_value);
        render_object.set_value(slider.get_value().get());
        crate::pipeline::mark_element_needs_paint(pipeline_id, id);
    }
}

/// Take the value at a point where a press or a tap begins.
fn reach_slider_value(
    render_object: &mut crate::views::SliderRenderObject,
    slider: &crate::views::Slider,
    pipeline_id: PipelineId,
    id: ElementId,
    x: f32,
) {
    let value = render_object.value_from_local_x(x);
    render_object.reach_for(x, value);
    crate::pipeline::mark_element_needs_paint(pipeline_id, id);
    update_slider_value(render_object, slider, pipeline_id, id, x);
}

fn sync_slider_dragging(
    slider: &crate::views::Slider,
    render_object: &crate::views::SliderRenderObject,
    pipeline_id: PipelineId,
    id: ElementId,
) {
    let dragging = render_object.is_dragging();
    if slider.get_dragging().get() != dragging {
        slider.get_dragging().set(dragging);
    }
    crate::pipeline::mark_element_needs_paint(pipeline_id, id);
}

/// Give a slider an exact value and report a change.
pub(super) fn set_slider_value(
    render_object: &mut crate::views::SliderRenderObject,
    slider: &crate::views::Slider,
    pipeline_id: PipelineId,
    id: ElementId,
    value: f32,
) {
    if slider.get_value().get() != value {
        slider.get_value().set(value);
        slider.invoke_on_change(value);
    }
    render_object.set_value(slider.get_value().get());
    crate::pipeline::mark_element_needs_paint(pipeline_id, id);
}

pub(super) fn activate_toggle(
    toggle: &crate::views::Toggle,
    render_object: &mut crate::views::ToggleRenderObject,
    pipeline_id: PipelineId,
    id: ElementId,
) {
    let state = toggle.get_is_on().clone();
    let next = !state.get();
    render_object.set_is_on(next);
    state.set(next);
    toggle.invoke_on_change(next);
    render_object.set_is_on(state.get());
    crate::pipeline::mark_element_needs_paint(pipeline_id, id);
}

pub(super) fn choose_option(select: &crate::views::Select, index: usize) {
    let selected_state = select.selected_index().clone();
    if selected_state.get() != index {
        selected_state.set(index);
        select.invoke_on_change(index);
    }
}

pub(super) fn close_select(
    select: &crate::views::Select,
    render_object: &mut crate::views::SelectRenderObject,
) {
    select.expanded().set(false);
    render_object.set_expanded(false);
    render_object.set_hovered_index(None);
}

pub(super) fn open_select(
    select: &crate::views::Select,
    render_object: &mut crate::views::SelectRenderObject,
    highlight_selection: bool,
) {
    select.expanded().set(true);
    render_object.set_expanded(true);
    render_object.set_hovered_index(highlight_selection.then(|| select.selected_index().get()));
    render_object.adjust_scroll();
}

fn activate_select(
    select: &crate::views::Select,
    render_object: &mut crate::views::SelectRenderObject,
    point: Point,
    highlight_selection_on_open: bool,
    pipeline_id: PipelineId,
    id: ElementId,
) {
    if render_object.is_expanded() {
        if let Some(index) = render_object.option_index_at_point(point) {
            choose_option(select, index);
        }
        close_select(select, render_object);
    } else if select.option_count() > 0 {
        open_select(select, render_object, highlight_selection_on_open);
    }
    crate::pipeline::mark_element_needs_paint(pipeline_id, id);
}

pub(super) fn choose_sidebar_item(
    render_object: &crate::views::navigation::NavigationSidebarRenderObject,
    index: usize,
    pipeline_id: PipelineId,
    id: ElementId,
) {
    let selected_state = render_object.selected_index();
    if selected_state.get() != index {
        selected_state.set(index);
        crate::pipeline::mark_element_needs_self_paint(pipeline_id, id);
        if let Some(callback) = render_object.selection_callback(index) {
            callback();
        }
    }
}

fn activate_sidebar(
    render_object: &mut crate::views::navigation::NavigationSidebarRenderObject,
    x: f32,
    y: f32,
    pipeline_id: PipelineId,
    id: ElementId,
) -> bool {
    let Some(index) = render_object.index_at_point(x, y) else {
        return false;
    };
    choose_sidebar_item(render_object, index, pipeline_id, id);
    true
}

/// Result of syncing child positions after a scroll-like event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollOffsetUpdate {
    /// No scroll-specific child position update was applied.
    None,
    /// Child positions changed and the element must repaint.
    NeedsPaint,
    /// Child positions changed and retained layers only need recomposition.
    NeedsComposite,
    /// Mounted virtual children changed; existing paint content remains valid.
    ChildrenChanged,
}

/// RenderObject trait for leaf rendering nodes
///
/// RenderObjects are responsible for:
/// - Computing layout within constraints
/// - Rendering to a buffer
/// - Hit testing
pub trait RenderObject: Any {
    fn has_visual_animation(&self) -> bool {
        false
    }
    fn advance_visual_animation(&mut self, _elapsed: core::time::Duration) -> bool {
        false
    }
    fn finish_visual_animation(&mut self) -> bool {
        false
    }

    /// Whether this object presents a removed view that is still animating out.
    fn is_leaving(&self) -> bool {
        false
    }
    /// Whether size, paint and state of this object follow only from its own
    /// view, the constraints and the children. Changes of anything else, such
    /// as data shared with another object, must then be reported by marking the
    /// element. Layout and paint pass over such objects while nothing changes.
    fn depends_only_on_children(&self) -> bool {
        false
    }
    /// Whether a layout gives this object a size, the children their positions,
    /// and changes nothing else: neither what the children are nor how paint or
    /// input treat this object. It then also has nothing to do after a layout
    /// or before paint, such as [`Self::flush_layout_notifications`],
    /// [`Self::prepare_paint`] or [`Self::render`].
    #[doc(hidden)]
    fn has_plain_layout(&self) -> bool {
        false
    }
    /// For an object with a plain layout: whether it cannot be hit outside of
    /// its size.
    #[doc(hidden)]
    fn keeps_hits_inside(&self) -> bool {
        true
    }
    /// Whether width and height are the same whatever space is offered on that
    /// axis, with the same offer to the children.
    #[doc(hidden)]
    fn decides_size(&self) -> (bool, bool) {
        (false, false)
    }
    /// Whether this offers its only child the space that it is offered, and
    /// takes the size of the child, limited to that space.
    #[doc(hidden)]
    fn takes_layout_of_child(&self) -> bool {
        false
    }
    /// See [`Element::hugs_content`].
    #[doc(hidden)]
    fn hugs_content(&self, children: &[Box<dyn Element>]) -> (bool, bool) {
        match children {
            [child] if self.takes_layout_of_child() => child.hugs_content(),
            _ => (false, false),
        }
    }
    /// Other constraints were offered that lead to the same layout.
    #[doc(hidden)]
    fn keep_layout(&mut self, _constraints: LayoutConstraints) {}
    /// Whether insertion and removal transitions belong to the single child.
    fn forwards_transitions(&self) -> bool {
        false
    }
    /// Whether this object arranges a variable list of children and can keep
    /// removed ones painted, outside layout, until their exit ends.
    fn keeps_leaving_children(&self) -> bool {
        false
    }
    /// Whether positions this layout assigns may be approached by animation.
    fn animates_child_positions(&self) -> bool {
        self.keeps_leaving_children()
    }

    /// Update policy inherited by children during reconciliation.
    fn child_update_transaction(
        &self,
        transaction: crate::animation::Transaction,
    ) -> crate::animation::Transaction {
        transaction
    }

    /// Multiplied with ancestor opacity during paint, without changing layout.
    fn subtree_opacity(&self) -> f32 {
        1.0
    }
    /// Map applied to the children while painting and hit testing, in this
    /// object's coordinates. It does not change layout. An object that returns
    /// one must also return true from [`Self::has_opacity_scope`], because
    /// retained CPU layers cannot be mapped.
    fn subtree_transform(&self) -> Option<crate::geometry::Affine> {
        None
    }
    /// Whether descendants need painting in one pass with their ancestors, for
    /// opacity or a transform, instead of from retained CPU layers.
    fn has_opacity_scope(&self) -> bool {
        false
    }
    /// Presentation metadata changed while recorded child drawing stays valid.
    fn update_needs_composite(&self) -> bool {
        false
    }
    /// This property changes the presentation of descendants outside layout bounds.
    fn presentation_affects_subtree_bounds(&self) -> bool {
        false
    }

    /// Whether an event this object just handled calls for layout or painting.
    /// Return false when the states it listens to have asked for all of it.
    fn event_needs_update(&self) -> bool {
        true
    }

    /// The modifier keys held during the press that comes next.
    fn set_pointer_modifiers(&mut self, _modifiers: crate::event::KeyModifiers) {}

    /// Whether the pointer can hit this object and its descendants. Otherwise it
    /// reaches what is painted below them.
    fn allows_hit_testing(&self) -> bool {
        true
    }

    /// Build the current right-click menu. The pipeline presents it above the scene
    /// without changing keyboard focus. Called only when opening the menu.
    fn context_menu(&self) -> Option<crate::views::Menu> {
        None
    }

    /// A context menu is about to open at a point of this object, for something
    /// in it, around it or itself. Called before the menu is built, so that a
    /// list can select what the menu is about.
    fn context_menu_opens(&self, _local_point: Point) {}

    /// Describe this object to assistive technology. Built-in controls do so
    /// already. Called only while such technology is active.
    fn accessibility(&self) -> Option<crate::accessibility::AccessibilityInfo> {
        None
    }

    /// Carry out an action that [`Self::accessibility`] offers, for this
    /// object (part zero) or one of its parts. Return whether anything was
    /// done; the object is then painted again.
    fn perform_accessibility_action(
        &mut self,
        _part: u32,
        _action: &crate::accessibility::AccessibilityAction,
    ) -> bool {
        false
    }

    /// Whether this render object expands to the offered viewport width.
    /// Intrinsic overflow alone must not opt a child into stack redistribution.
    fn fill_width(&self) -> bool {
        false
    }

    /// Whether this render object expands to the offered viewport height.
    fn fill_height(&self) -> bool {
        false
    }

    /// Receive this scope's unconsumed platform safe-area reservations.
    fn set_safe_area_insets(&mut self, _insets: EdgeInsets) {}

    /// Reservations forwarded to descendants. Consumers remove handled edges.
    fn child_safe_area_insets(&self, insets: EdgeInsets) -> EdgeInsets {
        insets
    }

    /// Layout this RenderObject and return its size
    fn layout(&mut self, constraints: LayoutConstraints) -> Size;

    /// Get the current size
    fn size(&self) -> Size;

    /// Deliver notifications collected during the most recent layout pass.
    ///
    /// Called after the element tree has finished layout so callbacks can
    /// update state without interrupting the layout traversal.
    fn flush_layout_notifications(&mut self) {}

    /// Prepare mutable paint resources after layout and before recording this
    /// dirty object's paint. Paint-only data changes need not request layout.
    /// Called for CPU and command backends; implementations should reuse
    /// resources when their data and final layout size are unchanged.
    fn prepare_paint(&mut self) {}

    /// Render to buffer.
    ///
    /// For leaf nodes, this renders content to the buffer.
    ///
    /// Legacy buffer rendering is kept during the PaintCommand migration. New
    /// render objects should implement [`RenderObject::paint`] instead.
    #[deprecated(
        since = "0.1.0",
        note = "legacy buffer rendering path; implement RenderObject::paint() and emit PaintCommand instead"
    )]
    fn render(&mut self);

    /// Emit paint commands instead of rendering to a local buffer.
    ///
    /// `origin` is where this element begins in the coordinates of `ctx`. Draw
    /// relative to it. It is not the place in the window: what an element paints
    /// is recorded on its own and moved into place later. To learn that place,
    /// use [`anchor_preference`](crate::ViewExt::anchor_preference).
    ///
    /// Return `true` if commands were emitted (skips the legacy render/buffer path).
    /// Default `false` keeps the old path.
    fn paint<'a>(&'a self, _ctx: &mut PaintContext<'a>, _origin: Point) -> bool {
        false
    }

    /// Return whether this render object emits renderer-specific paint extensions.
    ///
    /// Repaint boundaries backed by CPU buffers cannot flatten such content;
    /// the paint pipeline keeps the containing subtree as live paint commands.
    ///
    /// # Returns
    ///
    /// `true` when [`Self::paint`] may append a renderer-specific extension.
    fn emits_paint_extension(&self) -> bool {
        false
    }

    /// Return whether this object reads the previously painted scene.
    ///
    /// Implementations emitting `BackdropFilterRoundedRect`, including through
    /// a nested display list or popup, must return true while that effect is
    /// present. Such content cannot be rasterized into an isolated picture
    /// cache. This query must not paint or mutate damage-tracking state.
    fn reads_backdrop(&self) -> bool {
        false
    }

    /// Return true when this render object must refresh its legacy buffer
    /// before its PaintCommand implementation can draw correctly.
    fn requires_buffer_render_for_paint(&self) -> bool {
        false
    }

    /// Emit overlay paint commands after this render object's children.
    ///
    /// Container render objects use this for chrome that must appear above
    /// child content, such as scroll indicators. The overlay is emitted while
    /// the element's clip is still active.
    ///
    /// # Arguments
    ///
    /// * `ctx` - Paint command context receiving overlay commands.
    /// * `origin` - Where this element begins in the coordinates of `ctx`, as in
    ///   [`paint`](Self::paint).
    ///
    /// # Returns
    ///
    /// `true` if commands were emitted.
    fn paint_overlay(&self, _ctx: &mut PaintContext<'_>, _origin: Point) -> bool {
        false
    }

    /// Emit retained overlay primitives after this render object's children.
    ///
    /// Retained primitives are used by the layer compositor on composite-only
    /// frames, so dynamic chrome can move without rebuilding paint commands.
    fn retained_overlay_primitives(
        &self,
        _owner: ElementId,
        _origin: Point,
        _clip: Option<LayerClip>,
        _out: &mut [Option<LayerPrimitive>; 2],
    ) {
    }

    /// Return the local bounds of a retained repaint boundary.
    ///
    /// The paint pipeline may rasterize this element's descendants into an
    /// offscreen buffer and reuse that buffer while ancestors move or repaint.
    fn repaint_boundary_size(&self) -> Option<Size> {
        None
    }

    /// Optional physical pixel limit for this repaint boundary cache.
    ///
    /// Returning `None` lets the paint pipeline use its default safety limit.
    fn repaint_boundary_max_cache_pixels(&self) -> Option<u64> {
        None
    }

    /// Return whether this repaint boundary may flatten descendant repaint
    /// boundaries into its own picture content.
    ///
    /// The retained paint pipeline preserves descendant repaint boundaries as
    /// ordered child layers even when this returns `false`; `false` no longer
    /// discards the parent boundary cache.
    fn repaint_boundary_cache_nested_boundaries(&self) -> bool {
        true
    }

    /// Get the buffer (for compositing).
    ///
    /// Returns the buffer if this RenderObject has rendered content.
    /// Returns None for container nodes.
    ///
    /// Legacy buffer compositing is kept during the PaintCommand migration.
    /// Pixel-producing views such as Canvas should emit `PaintCommand::DrawBuffer`
    /// from [`RenderObject::paint`] with `PaintContext::draw_buffer_ref` instead.
    #[deprecated(
        since = "0.1.0",
        note = "legacy buffer compositing path; emit PaintCommand from RenderObject::paint() instead"
    )]
    fn get_buffer(&self) -> Option<&crate::buffer::Buffer> {
        None
    }

    /// Local position of the legacy buffer's top-left pixel.
    ///
    /// Renderers with paint outside layout bounds can allocate a larger buffer,
    /// paint at the inverse of this offset, and preserve negative coordinates
    /// during composition. This offset never changes layout or event coordinates.
    fn buffer_origin(&self) -> Point {
        Point::ZERO
    }

    /// Clear any cached buffers owned by this RenderObject.
    #[deprecated(
        since = "0.1.0",
        note = "legacy buffer cache hook; prefer stateless PaintCommand emission from RenderObject::paint()"
    )]
    fn clear_buffer(&mut self) {}

    /// Hit test - check if a point is within this RenderObject
    fn hit_test(&self, point: Point) -> bool {
        let bounds = Rect {
            origin: Point::ZERO,
            size: self.size(),
        };
        bounds.contains(point)
    }

    /// Get as Any for downcasting
    fn as_any(&self) -> &dyn Any;

    /// Get as Any mut for downcasting
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// Update this RenderObject from a new View
    ///
    /// This is called when the View has changed and the RenderObject
    /// should update its properties to match.
    ///
    /// Returns UpdateResult indicating whether the RenderObject was updated,
    /// needs replacement, or has no changes.
    ///
    /// Default implementation returns Replaced (requires full rebuild).
    /// Implementations should override this to provide efficient updates.
    fn update(&mut self, _new_view: &dyn View) -> UpdateResult {
        // Default: cannot update, need to replace
        UpdateResult::Replaced
    }

    /// Return true when a self-rebuild update can change this object's layout size.
    fn update_needs_layout(&self) -> bool {
        false
    }

    /// Whether a paint-only property update can change descendant painting.
    /// Clips and opacity use the conservative subtree default; overlays such
    /// as borders can repaint only themselves and retain their child records.
    fn update_needs_subtree_paint(&self) -> bool {
        true
    }

    /// Whether recording this object's own paint can wait while it is outside
    /// the window. Opt in only for side-effect-free, self-contained paint whose
    /// complete output is covered by `paint_outsets`, with no external reads.
    /// The pipeline flushes deferred recordings before geometry, subtree or
    /// composite changes can expose them. Custom objects default to eager paint.
    fn can_defer_offscreen_paint(&self) -> bool {
        false
    }

    /// Return the absolute bounds affected by repainting only this render object.
    ///
    /// This hook is used for self-paint invalidations, where descendants and
    /// layout are unchanged. The returned rectangle must conservatively cover
    /// every pixel that can differ between the previous and current self paint.
    /// Returning `None` falls back to the element's complete paint bounds.
    ///
    /// # Arguments
    ///
    /// * `origin` - Absolute origin of this element in the window.
    ///
    /// # Returns
    ///
    /// The absolute self-paint bounds, or `None` to use the full element bounds.
    fn self_paint_bounds(&self, _origin: Point) -> Option<Rect> {
        None
    }

    /// Return visual overflow painted outside this render object's layout box.
    ///
    /// Shadows and similar effects must report conservative positive outsets so
    /// retained damage and partial repainting include every affected pixel.
    fn paint_outsets(&self) -> EdgeInsets {
        EdgeInsets::ZERO
    }

    /// Return an element-local clip region for this render object.
    ///
    /// # Arguments
    ///
    /// * `origin` - Absolute origin of this element.
    ///
    /// # Returns
    ///
    /// A clipping rectangle and corner radius when this render object clips its
    /// children.
    fn clip_bounds(&self, _origin: Point) -> Option<(Rect, f32)> {
        None
    }

    /// Return whether this render object should capture a wheel gesture.
    ///
    /// Containers such as `ScrollView` use this to lock a wheel gesture to the
    /// scrollable element selected at gesture start. The method is queried
    /// before event dispatch and must not mutate render state.
    ///
    /// # Arguments
    ///
    /// * `event` - Wheel event localized to this element.
    ///
    /// # Returns
    ///
    /// `true` when this object should become the wheel gesture target.
    fn captures_wheel_event(&self, _event: &crate::event::MouseEvent) -> bool {
        false
    }

    /// Whether a direct-touch drag can scroll this object.
    fn accepts_touch_scroll(&self) -> bool {
        false
    }

    /// Whether a finger that moves sideways scrolls this object, which then
    /// goes before a row around it that can be swiped.
    #[doc(hidden)]
    fn scrolls_sideways(&self) -> bool {
        false
    }

    /// Whether a finger that moves up or down scrolls this object.
    #[doc(hidden)]
    fn scrolls_up_and_down(&self) -> bool {
        false
    }

    /// Whether a view around this that scrolls in the direction of
    /// [`Self::touch_drag_axis`] gets the finger, and this only the mouse.
    /// Otherwise something as long as the screen could not be scrolled.
    #[doc(hidden)]
    fn yields_drag_to_scroll(&self) -> bool {
        false
    }

    /// Whether this is a row that a swipe pushes aside. It is told with a
    /// cancelled press of the contact `u64::MAX` when something else is used.
    #[doc(hidden)]
    fn can_be_swiped(&self) -> bool {
        false
    }

    /// Direction in which this control can claim a drag from `local_point`.
    fn touch_drag_axis(&self, _local_point: Point) -> Option<crate::event::TouchDragAxis> {
        None
    }

    /// How many fingers can drag parts of this at the same time. One more than
    /// that is told as if a second finger were on any other view.
    #[doc(hidden)]
    fn touch_drags_at_once(&self) -> usize {
        1
    }

    /// Handle an input event dispatched to this render object.
    ///
    /// # Arguments
    ///
    /// * `event` - Event localized to this element.
    /// * `phase` - Current event dispatch phase.
    ///
    /// # Returns
    ///
    /// `true` when the event was handled.
    fn handle_event(&mut self, _event: &crate::event::Event, _phase: crate::event::Phase) -> bool {
        false
    }

    /// Adjust internal scrolling for a native keyboard overlay.
    fn avoid_input_occlusion(
        &mut self,
        _occlusion: Option<Rect>,
        _caret: Option<Rect>,
        _reveal: bool,
    ) -> bool {
        false
    }

    /// Keep release activation valid while a touch stays within this control.
    fn keeps_touch_press_within_bounds(&self) -> bool {
        false
    }

    /// Whether this can have the keyboard focus now.
    ///
    /// Tab reaches it and a press gives it the focus, without a
    /// [`focusable`](crate::ViewExt::focusable) around it. While it has the
    /// focus, [`handle_event`](Self::handle_event) gets the keyboard events in
    /// the target phase. A key that it does not use goes on to the views around
    /// it. An object that stops accepting the focus has to give it up as well.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    /// use scarlet_ui_core::event::{KeyCode, Phase};
    ///
    /// struct StepsObject {
    ///     steps: State<u32>,
    ///     focused: bool,
    ///     size: Size,
    /// }
    ///
    /// impl ElementRenderObject for StepsObject {
    ///     fn accepts_focus(&self) -> bool {
    ///         true
    ///     }
    ///
    ///     fn has_focus(&self) -> bool {
    ///         self.focused
    ///     }
    ///
    ///     fn focus_changed(&mut self, focused: bool, _visible: bool) -> bool {
    ///         std::mem::replace(&mut self.focused, focused) != focused
    ///     }
    ///
    ///     fn handle_event(&mut self, event: &Event, _phase: Phase) -> bool {
    ///         if let Event::Keyboard(KeyEvent::Pressed { keycode: KeyCode::Up, .. }) = event {
    ///             self.steps.update(|steps| *steps += 1);
    ///             return true;
    ///         }
    ///         false
    ///     }
    ///
    ///     // The size, the drawing and the rest as for any other object.
    /// #   fn layout(&mut self, constraints: LayoutConstraints) -> Size {
    /// #       self.size = constraints.constrain(Size::new(40.0, 20.0));
    /// #       self.size
    /// #   }
    /// #   fn size(&self) -> Size {
    /// #       self.size
    /// #   }
    /// #   fn render(&mut self) {}
    /// #   fn as_any(&self) -> &dyn std::any::Any {
    /// #       self
    /// #   }
    /// #   fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
    /// #       self
    /// #   }
    /// }
    /// ```
    fn accepts_focus(&self) -> bool {
        false
    }

    /// Whether this has the keyboard focus, as [`Self::focus_changed`] said.
    fn has_focus(&self) -> bool {
        false
    }

    /// The keyboard focus came or went. `visible` tells whether people move
    /// with Tab, so that the focus has to be seen.
    ///
    /// This is also called when only `visible` changes. Returns whether this
    /// has to be drawn again.
    fn focus_changed(&mut self, _focused: bool, _visible: bool) -> bool {
        false
    }

    /// The gestures that this takes part in.
    #[doc(hidden)]
    fn gestures(&self) -> &[crate::event::GestureSpec] {
        &[]
    }

    /// A gesture was recognized. Its points are in the coordinates of this
    /// object. Returns whether it was used.
    #[doc(hidden)]
    fn handle_gesture(&mut self, _gesture: &crate::event::GestureInput) -> bool {
        false
    }

    /// What this watches without taking part in any event. It has to be of the
    /// same kind as long as this object lives.
    #[doc(hidden)]
    fn input_observer(&self) -> Option<&crate::event::InputObserver> {
        None
    }

    /// The element has left the tree for good.
    #[doc(hidden)]
    fn unmounted(&mut self) {}

    /// Whether input has changed something that the content is described from.
    /// Asking forgets it.
    #[doc(hidden)]
    fn takes_rebuild(&mut self) -> bool {
        false
    }

    /// Whether input has changed what this draws itself, but not its content.
    /// Asking forgets it.
    #[doc(hidden)]
    fn takes_repaint(&mut self) -> bool {
        false
    }

    /// Whether this describes itself and its content to assistive technology,
    /// which then does not hear of the content.
    #[doc(hidden)]
    fn speaks_for_content(&self) -> bool {
        false
    }

    /// Whether the pointer can hit this and its content at `point`, which is in
    /// the coordinates of this object. Elsewhere it reaches what is behind.
    #[doc(hidden)]
    fn accepts_point(&self, _point: Point) -> bool {
        true
    }

    /// How long a press lasts before it repeats, and how often it does then.
    #[doc(hidden)]
    fn press_repeat(&self) -> Option<(core::time::Duration, core::time::Duration)> {
        None
    }

    /// Act once more for a press that lasts. Returns whether anything happened.
    #[doc(hidden)]
    fn repeat_press(&self) -> bool {
        false
    }

    /// Layout this RenderObject and its children
    ///
    /// Container render objects can override this to implement custom layout
    /// of their children (Flutter-style).
    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let size = self.layout(constraints);

        for child in children {
            let child_constraints = if size.width.is_infinite() || size.height.is_infinite() {
                constraints
            } else {
                LayoutConstraints::tight(size.width, size.height)
            };
            child.layout(child_constraints);
            child.set_position(crate::geometry::Point::ZERO);
        }

        size
    }

    /// Lay out one child as the last layout did, for a change within it.
    /// Return whether nothing else has to move, or `None` if unknown. The
    /// child itself can move.
    #[doc(hidden)]
    fn relayout_child(
        &mut self,
        _index: usize,
        _children: &mut [Box<dyn Element>],
    ) -> Option<bool> {
        None
    }

    /// Whether the last layout took more of what is below than sizes, so that it
    /// has to run again after any layout there.
    #[doc(hidden)]
    fn watches_layout_below(&self) -> bool {
        false
    }

    /// Whether layout values below are for this, also if it has one child, and
    /// not for a layout around it.
    #[doc(hidden)]
    fn takes_layout_values(&self) -> bool {
        self.keeps_leaving_children() || self.owns_child_viewport()
    }

    /// Opt-in caret reveal. Rectangles are local to this render object.
    /// `None` removes temporary platform occlusion allowances.
    fn reveal_text_input(&mut self, _request: Option<(Rect, Rect)>) -> bool {
        false
    }

    /// Sync child positions after an input event without a full re-layout.
    ///
    /// Scroll-like containers override this to translate their children by the
    /// current scroll offset directly, so that an offset change only needs a
    /// repaint instead of re-laying out the child subtree.
    ///
    /// # Arguments
    ///
    /// * `children` - Mutable child elements whose positions may need syncing.
    ///
    /// # Returns
    ///
    /// [`ScrollOffsetUpdate::NeedsPaint`] when the caller may skip layout and
    /// only request a repaint for this event, or
    /// [`ScrollOffsetUpdate::NeedsComposite`] when retained layers only need
    /// recomposition. The default implementation does nothing and returns
    /// [`ScrollOffsetUpdate::None`], leaving the layout/paint decision to
    /// [`crate::element::ElementRenderObject::update_needs_layout`].
    fn apply_scroll_offset(&mut self, _children: &mut [Box<dyn Element>]) -> ScrollOffsetUpdate {
        ScrollOffsetUpdate::None
    }

    /// Apply a position-only request from a compatible view update using the
    /// last measured viewport. Geometry-changing updates still go through layout.
    fn apply_view_scroll_offset(
        &mut self,
        _children: &mut [Box<dyn Element>],
    ) -> ScrollOffsetUpdate {
        ScrollOffsetUpdate::None
    }

    /// Opt into content-local viewport notifications from ancestor scroll views.
    /// Custom document renderers can use these hints to cull offscreen paint
    /// commands while retaining their full layout size.
    fn depends_on_viewport(&self) -> bool {
        false
    }

    /// Whether this container owns view-state bindings in addition to its children.
    /// Bound scroll targets must rebuild the container itself, not its ancestors.
    fn owns_view_state(&self) -> bool {
        false
    }

    /// Update the visible rectangle in this render object's local coordinates.
    /// Return true when this object's paint commands must be recorded again.
    /// This does not request layout or invalidate descendant paint records.
    fn set_viewport_hint(&mut self, _viewport: Rect) -> bool {
        false
    }

    /// Scroll containers provide their own content-local viewport during
    /// layout and scrolling; an ancestor's hint must not replace it.
    fn owns_child_viewport(&self) -> bool {
        false
    }

    /// How much at the top of this viewport is below something that stays there
    /// while the first child is scrolled.
    #[doc(hidden)]
    fn covered_top(&self) -> f32 {
        0.0
    }

    /// Accept the bottom portion of this viewport covered by container chrome.
    /// Scroll containers add travel so their last item can clear the overlay.
    /// `None` means unsupported; `Some` reports whether layout changed.
    fn set_bottom_overlay_inset(&mut self, _inset: f32) -> Option<bool> {
        None
    }
}

/// Element that wraps a RenderObject
///
/// RenderElement holds both a View and its corresponding RenderObject,
/// enabling reconciliation during updates.
///
/// # Type Parameters
/// * `V` - The View type that created this element (must be Clone)
/// * `R` - The RenderObject type that handles rendering
struct Move {
    target: Point,
    position: crate::animation::Animated<Point>,
}

/// Where an element takes the views of its children from.
pub(crate) enum ChildViews<V, R> {
    /// They are made from the view.
    Built(fn(&V) -> Vec<Box<dyn View>>),
    /// The view holds the only one.
    Content(fn(&V) -> &dyn View),
    /// The view holds them.
    List(fn(&V) -> Vec<ViewRef<'_>>),
    /// The only one is made from the view and what its render object knows,
    /// such as where the pointer is. See [`RenderObject::takes_rebuild`].
    Interactive(fn(&V, &R) -> Box<dyn View>),
}

impl<V, R> Clone for ChildViews<V, R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V, R> Copy for ChildViews<V, R> {}

/// Until when an answer about what is below an element holds.
#[derive(Clone, Copy, PartialEq)]
enum Structure {
    /// While nothing below is laid out or reported.
    Settled { revision: usize, serial: u32 },
    /// Until any layout.
    Frame(usize),
}

/// Answers that take a look at what is below an element.
#[derive(Clone, Copy, Default)]
struct Known {
    structure: Option<Structure>,
    scrolls: Option<bool>,
    takes_viewport: Option<bool>,
    holds_select: Option<bool>,
    reads_preferences: Option<bool>,
    gives_preferences: Option<bool>,
    fills_width: Option<bool>,
    fills_height: Option<bool>,
}

pub struct RenderElement<V: View + Clone, R: RenderObject> {
    id: ElementId,
    view: V,
    render_object: R,
    children: Vec<Box<dyn Element>>,
    known: core::cell::Cell<Known>,
    flexible: bool,
    position: Point,
    layout_state: LayoutState,
    safe_area_insets: EdgeInsets,
    pipeline_id: PipelineId,
    subscriptions: Vec<SubscriptionId>,
    /// Whether every child notices changes of its view by itself.
    children_follow: bool,
    /// Whether `subscriptions` leave out what comes from the children.
    subscribed_own: bool,
    mounted: bool,
    animation_registered: bool,
    /// Children on their way to a position assigned by an animated layout.
    moves: BTreeMap<ElementId, Move>,
    activation_key: Option<crate::event::KeyCode>,
    render_object_builder: Option<fn(&V) -> R>,
    render_object_updater: Option<fn(&mut R, &V) -> UpdateResult>,
    child_views: Option<ChildViews<V, R>>,
    /// What surrounds the view, for when it rebuilds on its own.
    environment: crate::environment::Values,
}

impl<V: View + Clone, R: RenderObject> RenderElement<V, R> {
    // Check the view, not just hit testing: captured input can outlive enabled state.
    /// Move the children to a changed scroll offset and request their drawing.
    fn show_scroll_offset(&mut self) {
        match self.render_object.apply_scroll_offset(&mut self.children) {
            ScrollOffsetUpdate::ChildrenChanged => {
                crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id)
            }
            ScrollOffsetUpdate::NeedsComposite => {
                crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id)
            }
            ScrollOffsetUpdate::NeedsPaint | ScrollOffsetUpdate::None => {
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id)
            }
        }
    }

    /// Describe the content again if input has changed what it follows from.
    fn follow_input(&mut self) {
        if self.render_object.takes_rebuild() {
            crate::pipeline::mark_element_dirty(self.pipeline_id, self.id);
        }
        if self.render_object.takes_repaint() {
            crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
        }
    }

    /// Request what an event calls for that the render object has just used.
    fn show_event_result(&mut self) {
        if !self.render_object.event_needs_update() {
            return;
        }
        match self.render_object.apply_scroll_offset(&mut self.children) {
            ScrollOffsetUpdate::ChildrenChanged => {
                crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id);
            }
            ScrollOffsetUpdate::NeedsPaint => {
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                for child in &self.children {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, child.id());
                }
            }
            ScrollOffsetUpdate::NeedsComposite => {
                crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
            }
            ScrollOffsetUpdate::None => {
                if self.render_object.update_needs_layout() {
                    crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
                } else {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
            }
        }
    }

    /// Disable a control that is inside a disabled view. Returns whether that
    /// changed the view. The next description starts out enabled again.
    fn follow_environment(&mut self) -> bool {
        use crate::environment::{EnvironmentKey, IsEnabled};
        if self.environment.is_empty() || IsEnabled::current() {
            return false;
        }
        let view: &mut dyn Any = &mut self.view;
        if let Some(button) = view.downcast_mut::<crate::views::Button>() {
            button.disable();
        } else if let Some(field) = view.downcast_mut::<crate::views::TextField>() {
            field.disable();
        } else if let Some(select) = view.downcast_mut::<crate::views::Select>() {
            select.disable();
        } else if let Some(toggle) = view.downcast_mut::<crate::views::Toggle>() {
            toggle.disable();
        } else if let Some(slider) = view.downcast_mut::<crate::views::Slider>() {
            slider.disable();
        } else {
            return false;
        }
        true
    }

    /// A text the user may select, although it cannot be edited.
    fn selectable_text(&self) -> Option<&dyn crate::views::SelectableText> {
        let object = self.render_object.as_any();
        let text: &dyn crate::views::SelectableText =
            if let Some(text) = object.downcast_ref::<crate::views::TextRenderObject>() {
                text
            } else {
                object.downcast_ref::<crate::views::RichTextRenderObject>()?
            };
        text.selecting().is_some().then_some(text)
    }

    fn selectable_text_mut(&mut self) -> Option<&mut dyn crate::views::SelectableText> {
        self.selectable_text()?;
        let object = self.render_object.as_any_mut();
        if object.is::<crate::views::TextRenderObject>() {
            object
                .downcast_mut::<crate::views::TextRenderObject>()
                .map(|text| text as _)
        } else {
            object
                .downcast_mut::<crate::views::RichTextRenderObject>()
                .map(|text| text as _)
        }
    }

    fn control_is_disabled(&self) -> bool {
        self.view
            .as_any()
            .downcast_ref::<crate::views::Button>()
            .is_some_and(|view| !view.is_enabled())
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::TextField>()
                .is_some_and(|view| !view.is_enabled())
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::Select>()
                .is_some_and(|view| !view.is_enabled() || view.option_count() == 0)
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::Toggle>()
                .is_some_and(|view| !view.is_enabled())
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::Slider>()
                .is_some_and(|view| !view.is_enabled())
            || self
                .shared_control()
                .is_some_and(|control| !control.is_enabled())
    }

    /// One of the controls that take input in the same way.
    fn shared_control(&self) -> Option<&ControlRenderObject> {
        self.render_object.as_any().downcast_ref()
    }

    fn shared_control_mut(&mut self) -> Option<&mut ControlRenderObject> {
        self.render_object.as_any_mut().downcast_mut()
    }

    /// Create a new RenderElement with a View and RenderObject
    pub fn new(view: V, render_object: R) -> Self {
        let mut element = Self {
            id: ElementId::generate(),
            view,
            render_object,
            children: Vec::new(),
            known: Default::default(),
            flexible: core::any::type_name::<R>().contains("SpacerRenderObject"),
            position: Point::ZERO,
            layout_state: LayoutState::new(),
            safe_area_insets: EdgeInsets::ZERO,
            pipeline_id: PipelineId::default(),
            subscriptions: Vec::new(),
            children_follow: false,
            subscribed_own: false,
            mounted: false,
            animation_registered: false,
            moves: BTreeMap::new(),
            activation_key: None,
            render_object_builder: None,
            render_object_updater: None,
            child_views: None,
            environment: crate::environment::current(),
        };
        if element.follow_environment() {
            element.render_object.update(&element.view);
        }
        element
    }

    /// Create a leaf RenderElement whose RenderObject can be recreated locally.
    ///
    /// A builder is required when the RenderObject does not support an in-place
    /// update. Reconciliation then preserves the Element while replacing only
    /// its RenderObject.
    pub fn new_with_builder(view: V, render_object_builder: fn(&V) -> R) -> Self {
        let render_object = render_object_builder(&view);
        Self {
            id: ElementId::generate(),
            view,
            render_object,
            children: Vec::new(),
            known: Default::default(),
            flexible: core::any::type_name::<R>().contains("SpacerRenderObject"),
            position: Point::ZERO,
            layout_state: LayoutState::new(),
            safe_area_insets: EdgeInsets::ZERO,
            pipeline_id: PipelineId::default(),
            subscriptions: Vec::new(),
            children_follow: false,
            subscribed_own: false,
            mounted: false,
            animation_registered: false,
            moves: BTreeMap::new(),
            activation_key: None,
            render_object_builder: Some(render_object_builder),
            render_object_updater: None,
            child_views: None,
            environment: crate::environment::current(),
        }
    }

    /// Create a new RenderElement with a View, RenderObject, and children
    pub fn with_children(view: V, render_object: R, children: Vec<Box<dyn Element>>) -> Self {
        Self {
            id: ElementId::generate(),
            view,
            render_object,
            children,
            known: Default::default(),
            flexible: core::any::type_name::<R>().contains("SpacerRenderObject"),
            position: Point::ZERO,
            layout_state: LayoutState::new(),
            safe_area_insets: EdgeInsets::ZERO,
            pipeline_id: PipelineId::default(),
            subscriptions: Vec::new(),
            children_follow: false,
            subscribed_own: false,
            mounted: false,
            animation_registered: false,
            moves: BTreeMap::new(),
            activation_key: None,
            render_object_builder: None,
            render_object_updater: None,
            child_views: None,
            environment: crate::environment::current(),
        }
    }

    /// Create a RenderElement from View-to-RenderObject and View-to-children builders.
    ///
    /// The builders are retained and used by later reconciliation passes, so
    /// child Elements are updated in place instead of being inflated again.
    pub fn with_view_children(
        view: V,
        render_object_builder: fn(&V) -> R,
        child_views_builder: fn(&V) -> Vec<Box<dyn View>>,
    ) -> Self {
        Self::with_child_views(
            view,
            render_object_builder,
            None,
            ChildViews::Built(child_views_builder),
        )
    }

    /// Create a RenderElement with explicit builders and an in-place updater.
    ///
    /// This is useful when the concrete View type contains generic callbacks
    /// that a type-erased RenderObject cannot downcast on its own.
    ///
    /// # Arguments
    ///
    /// * `view` - Initial View description.
    /// * `render_object_builder` - Function that creates the RenderObject.
    /// * `render_object_updater` - Function that updates it from the typed View.
    /// * `child_views_builder` - Function that builds child View descriptions.
    ///
    /// # Returns
    ///
    /// A RenderElement that preserves its RenderObject when the updater accepts
    /// a compatible View.
    pub fn with_view_children_and_updater(
        view: V,
        render_object_builder: fn(&V) -> R,
        render_object_updater: fn(&mut R, &V) -> UpdateResult,
        child_views_builder: fn(&V) -> Vec<Box<dyn View>>,
    ) -> Self {
        Self::with_child_views(
            view,
            render_object_builder,
            Some(render_object_updater),
            ChildViews::Built(child_views_builder),
        )
    }

    /// Like [`Self::with_view_children_and_updater`] around a view that the
    /// view itself holds.
    pub(crate) fn with_view_content(
        view: V,
        render_object_builder: fn(&V) -> R,
        render_object_updater: fn(&mut R, &V) -> UpdateResult,
        content: fn(&V) -> &dyn View,
    ) -> Self {
        Self::with_child_views(
            view,
            render_object_builder,
            Some(render_object_updater),
            ChildViews::Content(content),
        )
    }

    pub(crate) fn with_child_views(
        view: V,
        render_object_builder: fn(&V) -> R,
        render_object_updater: Option<fn(&mut R, &V) -> UpdateResult>,
        child_views: ChildViews<V, R>,
    ) -> Self {
        let render_object = render_object_builder(&view);
        let create = |children: &mut dyn Iterator<Item = &dyn View>| {
            let mut follow = true;
            let children = children
                .map(|view| {
                    let child = view.create_element();
                    follow &= child.follows(view);
                    child
                })
                .collect::<Vec<_>>();
            (children, follow)
        };
        let (children, children_follow) = match child_views {
            ChildViews::Built(build) => create(&mut build(&view).iter().map(|view| view.as_ref())),
            ChildViews::Content(content) => create(&mut core::iter::once(content(&view))),
            ChildViews::List(list) => create(&mut list(&view).iter().map(|view| &**view)),
            ChildViews::Interactive(build) => {
                create(&mut core::iter::once(build(&view, &render_object).as_ref()))
            }
        };
        Self {
            id: ElementId::generate(),
            view,
            render_object,
            children,
            known: Default::default(),
            flexible: core::any::type_name::<R>().contains("SpacerRenderObject"),
            position: Point::ZERO,
            layout_state: LayoutState::new(),
            safe_area_insets: EdgeInsets::ZERO,
            pipeline_id: PipelineId::default(),
            subscriptions: Vec::new(),
            children_follow,
            subscribed_own: false,
            mounted: false,
            animation_registered: false,
            moves: BTreeMap::new(),
            activation_key: None,
            render_object_builder: Some(render_object_builder),
            render_object_updater,
            child_views: Some(child_views),
            environment: crate::environment::current(),
        }
    }

    fn should_subscribe_view_listenables(&self) -> bool {
        self.children.is_empty()
            || self.render_object.owns_view_state()
            || self
                .render_object
                .as_any()
                .is::<crate::views::FocusableRenderObject>()
    }

    fn subscribe_view_listenables(&mut self) {
        if !self.should_subscribe_view_listenables() {
            return;
        }

        let own = (self.children_follow)
            .then(|| self.view.own_listenables())
            .flatten();
        self.subscribed_own = own.is_some();
        let listenables = own.unwrap_or_else(|| self.view.listenables());
        for listenable in listenables {
            let element_id = self.id;
            let pipeline_id = self.pipeline_id;
            if self.presenter().is_some() {
                // Only the window has to change, not the wrapped view.
                self.subscriptions
                    .push(listenable.subscribe_any(Arc::new(move || {
                        crate::pipeline::mark_presentations_changed(pipeline_id)
                    })));
                continue;
            }
            let invalidation_kind = listenable.invalidation_kind();
            let callback = Arc::new(move || match invalidation_kind {
                InvalidationKind::Build => {
                    crate::pipeline::mark_element_dirty(pipeline_id, element_id)
                }
                InvalidationKind::Paint => {
                    crate::pipeline::mark_element_needs_paint(pipeline_id, element_id)
                }
                InvalidationKind::SelfPaint => {
                    crate::pipeline::mark_element_needs_self_paint(pipeline_id, element_id)
                }
            });
            self.subscriptions.push(listenable.subscribe_any(callback));
        }
    }

    fn unsubscribe_view_listenables(&mut self) {
        if self.subscriptions.is_empty() {
            return;
        }

        let own = (self.subscribed_own)
            .then(|| self.view.own_listenables())
            .flatten();
        let listenables = own.unwrap_or_else(|| self.view.listenables());
        for (listenable, subscription_id) in listenables.iter().zip(self.subscriptions.iter()) {
            listenable.unsubscribe(*subscription_id);
        }
        self.subscriptions.clear();
    }

    /// Get the View
    pub fn view(&self) -> &V {
        &self.view
    }

    /// Get mutable reference to the View
    pub fn view_mut(&mut self) -> &mut V {
        &mut self.view
    }

    /// Get the RenderObject
    pub fn render_object(&self) -> &R {
        &self.render_object
    }

    /// Get mutable reference to the RenderObject
    pub fn render_object_mut(&mut self) -> &mut R {
        &mut self.render_object
    }

    /// Add a child element
    pub fn add_child(&mut self, child: Box<dyn Element>) {
        self.children.push(child);
    }

    fn mount_context(&self) -> Option<MountContext> {
        self.mounted.then(|| MountContext::new(self.pipeline_id))
    }

    fn sync_visual_animation(&mut self) {
        let active =
            self.mounted && (self.render_object.has_visual_animation() || !self.moves.is_empty());
        if active != self.animation_registered {
            crate::animation::set_active(self.pipeline_id, self.id, active);
            self.animation_registered = active;
        }
    }

    /// Continue gliding children toward their positions from the last layout.
    fn advance_moves(&mut self, elapsed: Option<core::time::Duration>) -> bool {
        if self.moves.is_empty() {
            return false;
        }
        for child in &mut self.children {
            if let Some(moving) = self.moves.get_mut(&child.id()) {
                match elapsed {
                    Some(elapsed) => moving.position.advance(elapsed),
                    None => moving.position.finish(),
                };
                child.set_position(moving.position.value());
            }
        }
        self.moves.retain(|_, moving| moving.position.is_active());
        if self.mounted {
            crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
        }
        true
    }

    /// Layout assigned final positions. Present children that moved because of
    /// an animated structural change on their way there instead.
    fn animate_moves(
        &mut self,
        animation: Option<crate::animation::Animation>,
        previous: &[Option<Point>],
    ) {
        if animation.is_none() && self.moves.is_empty() {
            return;
        }
        let mut old_moves = core::mem::take(&mut self.moves);
        for (index, child) in self
            .children
            .iter_mut()
            .filter(|child| child.occupies_layout())
            .enumerate()
        {
            let target = child.position();
            let moving = match (old_moves.remove(&child.id()), animation) {
                (Some(mut moving), Some(animation)) if moving.target != target => {
                    moving.position.retarget(target, Some(animation));
                    Some(moving)
                }
                (Some(mut moving), _) => {
                    // Ordinary layout moved the destination; keep the remaining
                    // distance so other animations do not restart this one.
                    moving.position.translate(Point::new(
                        target.x - moving.target.x,
                        target.y - moving.target.y,
                    ));
                    Some(moving)
                }
                (None, Some(animation)) => previous
                    .get(index)
                    .copied()
                    .flatten()
                    .filter(|from| *from != target)
                    .map(|from| {
                        let mut position = crate::animation::Animated::new(from);
                        position.retarget(target, Some(animation));
                        Move { target, position }
                    }),
                (None, None) => None,
            };
            if let Some(mut moving) = moving.filter(|moving| moving.position.is_active()) {
                moving.target = target;
                child.set_position(moving.position.value());
                self.moves.insert(child.id(), moving);
            }
        }
    }

    fn presenter(&self) -> Option<&crate::views::modal::PresenterRenderObject> {
        self.render_object.as_any().downcast_ref()
    }

    /// A presented modal was described anew, or its presenter comes or goes.
    fn presentation_changed(&self) {
        if self.mounted
            && self
                .presenter()
                .is_some_and(|presenter| presenter.is_presented())
        {
            crate::pipeline::mark_presentations_changed(self.pipeline_id);
        }
    }

    fn transition_mut(&mut self) -> Option<&mut crate::views::modifiers::TransitionRenderObject> {
        self.render_object.as_any_mut().downcast_mut()
    }

    /// The only child taking part in layout, if there is exactly one.
    /// Until when an answer about this element holds, if a change is reported.
    fn settled(&self) -> Option<Structure> {
        let serial = self.layout_state.structure()?;
        let revision = crate::element::scroll_structure_revision();
        Some(Structure::Settled { revision, serial })
    }

    fn recall(
        &self,
        structure: Structure,
        answer: fn(&mut Known) -> &mut Option<bool>,
        find: impl FnOnce() -> bool,
    ) -> bool {
        let mut known = self.known.get();
        if known.structure != Some(structure) {
            known = Known {
                structure: Some(structure),
                ..Known::default()
            };
        }
        if let Some(answer) = *answer(&mut known) {
            return answer;
        }
        let found = find();
        *answer(&mut known) = Some(found);
        self.known.set(known);
        found
    }

    fn sets_aspect_ratio(&self) -> bool {
        (self.render_object.as_any())
            .downcast_ref::<crate::views::modifiers::AspectRatioRenderObject>()
            .is_some_and(|object| object.sets_size())
    }

    fn finds_fill_width(&self) -> bool {
        if let Some(frame) = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::FrameRenderObject>()
        {
            if let Some(width) = frame.width_value() {
                return !width.is_finite();
            }
        }
        if let Some(fills) = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::modifiers::ChainRenderObject>()
            .and_then(|chain| chain.explicit_fill_width())
        {
            return fills;
        }
        if self.sets_aspect_ratio() {
            return false;
        }

        if self.render_object.fill_width() {
            return true;
        }

        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::TextViewRenderObject>()
            .is_some()
        {
            return true;
        }

        self.only_layout_child()
            .is_some_and(|child| child.fill_width())
    }

    fn finds_fill_height(&self) -> bool {
        if let Some(frame) = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::FrameRenderObject>()
        {
            if let Some(height) = frame.height_value() {
                return !height.is_finite();
            }
        }
        if let Some(fills) = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::modifiers::ChainRenderObject>()
            .and_then(|chain| chain.explicit_fill_height())
        {
            return fills;
        }
        if self.sets_aspect_ratio() {
            return false;
        }

        if self.render_object.fill_height() {
            return true;
        }

        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::TextViewRenderObject>()
            .is_some()
        {
            return true;
        }

        self.only_layout_child()
            .is_some_and(|child| child.fill_height())
    }

    fn only_layout_child(&self) -> Option<&dyn Element> {
        let mut children = self.children.iter().filter(|child| child.occupies_layout());
        let only = children.next()?;
        children.next().is_none().then_some(only.as_ref())
    }

    fn visual_animation_changed(&mut self, changed: bool) -> bool {
        self.sync_visual_animation();
        if self.render_object.is_leaving() && !self.render_object.has_visual_animation() {
            crate::animation::removal_finished(self.pipeline_id, self.id);
        }
        if !changed || !self.mounted {
            return changed;
        }
        if self.render_object.owns_child_viewport() {
            // Only the content of a scroll view moved.
            self.show_scroll_offset();
        } else if self.render_object.update_needs_layout() {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
        } else {
            match self
                .render_object
                .apply_view_scroll_offset(&mut self.children)
            {
                ScrollOffsetUpdate::NeedsComposite => {
                    crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id)
                }
                ScrollOffsetUpdate::ChildrenChanged => {
                    crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id)
                }
                ScrollOffsetUpdate::NeedsPaint => {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id)
                }
                ScrollOffsetUpdate::None => {
                    if self.render_object.update_needs_composite() {
                        crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                    } else if self.render_object.update_needs_subtree_paint() {
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    } else {
                        crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                    }
                }
            }
        }
        true
    }

    fn update_render_object_from_view(&mut self) -> (UpdateResult, bool) {
        let needs_layout = self.render_object.update_needs_layout();
        let disabled = crate::animation::current_transaction().disables_animations;
        if disabled
            || (!self.moves.is_empty() && <crate::ReduceMotion as crate::EnvironmentKey>::current())
        {
            self.advance_moves(None);
        }
        let forced_finish = disabled && self.render_object.finish_visual_animation();
        let update_result = if let Some(updater) = self.render_object_updater {
            updater(&mut self.render_object, &self.view)
        } else {
            self.render_object.update(&self.view)
        };
        match update_result {
            UpdateResult::Replaced => {
                let Some(builder) = self.render_object_builder else {
                    return (UpdateResult::Replaced, true);
                };
                let had_focus = self.render_object.has_focus();
                self.render_object = builder(&self.view);
                if had_focus && self.render_object.accepts_focus() {
                    self.render_object.focus_changed(true, false);
                }
                (UpdateResult::Updated, true)
            }
            UpdateResult::Updated => {
                // The change may have been one that needs it.
                let needs_layout = needs_layout || self.render_object.update_needs_layout();
                (UpdateResult::Updated, needs_layout)
            }
            UpdateResult::NoChange if forced_finish => (UpdateResult::Updated, needs_layout),
            UpdateResult::NoChange => (UpdateResult::NoChange, false),
        }
    }

    fn update_children_from_view(&mut self) -> UpdateResult {
        let Some(child_views) = self.child_views else {
            return UpdateResult::NoChange;
        };
        let mount_context = self.mount_context();
        let keep_leaving = self.render_object.keeps_leaving_children();
        let transaction = self
            .render_object
            .child_update_transaction(crate::animation::current_transaction());
        let (view, object) = (&self.view, &self.render_object);
        let children = &mut self.children;
        let children_follow = &mut self.children_follow;
        let mut update = |views: &[ViewRef<'_>]| {
            let result = crate::animation::with_transaction(transaction, || {
                update_children(children, views, mount_context, keep_leaving)
            });
            let mut views = views.iter();
            *children_follow = children
                .iter()
                .filter(|child| !child.is_leaving())
                .all(|child| views.next().is_some_and(|view| child.follows(&**view)));
            result
        };
        // What builds the views is not part of the transaction.
        match child_views {
            ChildViews::Built(build) => {
                let views: Vec<_> = build(view).into_iter().map(ViewRef::Owned).collect();
                update(&views)
            }
            ChildViews::Content(content) => update(&[ViewRef::Borrowed(content(view))]),
            ChildViews::List(list) => update(&list(view)),
            ChildViews::Interactive(build) => update(&[ViewRef::Owned(build(view, object))]),
        }
    }
}

impl<V: View + Clone, R: RenderObject> Element for RenderElement<V, R> {
    fn environment(&self) -> Option<&crate::environment::Values> {
        Some(&self.environment)
    }

    fn advance_visual_animation(&mut self, elapsed: core::time::Duration) -> bool {
        let moved = self.advance_moves(Some(elapsed));
        let changed = self.render_object.advance_visual_animation(elapsed);
        self.visual_animation_changed(changed) || moved
    }

    fn finish_visual_animation(&mut self) -> bool {
        let moved = self.advance_moves(None);
        let changed = self.render_object.finish_visual_animation();
        self.visual_animation_changed(changed) || moved
    }

    fn occupies_layout(&self) -> bool {
        if self.render_object.forwards_transitions() {
            return self
                .children
                .first()
                .is_none_or(|child| child.occupies_layout());
        }
        !self.render_object.is_leaving()
    }

    fn is_leaving(&self) -> bool {
        self.render_object.is_leaving()
            || (self.render_object.forwards_transitions()
                && self
                    .children
                    .first()
                    .is_some_and(|child| child.is_leaving()))
    }

    fn removal_finished(&self) -> bool {
        if self.render_object.forwards_transitions() {
            return self
                .children
                .first()
                .is_some_and(|child| child.removal_finished());
        }
        self.render_object.is_leaving() && !self.render_object.has_visual_animation()
    }

    fn begin_insertion(&mut self) {
        let _environment = self.environment.enter_for_motion();
        if let Some(transition) = self.transition_mut() {
            transition.begin_insertion();
            self.sync_visual_animation();
        } else if self.render_object.forwards_transitions()
            && let Some(child) = self.children.first_mut()
        {
            child.begin_insertion();
        }
    }

    fn begin_removal(&mut self) -> bool {
        let _environment = self.environment.enter_for_motion();
        if let Some(transition) = self.transition_mut() {
            let leaving = transition.begin_removal();
            self.sync_visual_animation();
            return leaving;
        }
        self.render_object.forwards_transitions()
            && self
                .children
                .first_mut()
                .is_some_and(|child| child.begin_removal())
    }

    fn cancel_removal(&mut self) {
        let _environment = self.environment.enter_for_motion();
        if let Some(transition) = self.transition_mut() {
            transition.cancel_removal();
            // Without an animation it is back at once.
            let is_back = !self.render_object.has_visual_animation();
            self.visual_animation_changed(is_back);
        } else if self.render_object.forwards_transitions()
            && let Some(child) = self.children.first_mut()
        {
            child.cancel_removal();
        }
    }

    fn release_removed_children(&mut self) -> bool {
        if !self.render_object.keeps_leaving_children()
            || !crate::element::release_removed(&mut self.children)
        {
            return false;
        }
        if self.mounted {
            crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
        }
        true
    }

    fn presentation_affects_subtree_bounds(&self) -> bool {
        self.render_object.presentation_affects_subtree_bounds()
            || !self.moves.is_empty()
            || (self.render_object.keeps_leaving_children()
                && self.children.iter().any(|child| child.is_leaving()))
    }

    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "RenderElement"
    }

    fn view_key(&self) -> Option<&crate::view::ViewKey> {
        self.view.key()
    }

    fn type_name_debug(&self) -> alloc::string::String {
        alloc::format!(
            "RenderElement<{}, {}>",
            core::any::type_name::<V>(),
            core::any::type_name::<R>()
        )
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn children(&self) -> &[Box<dyn Element>] {
        &self.children
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        self.known.take();
        &mut self.children
    }

    fn visit_children_mut(&mut self) -> &mut [Box<dyn Element>] {
        &mut self.children
    }

    fn follows(&self, view: &dyn View) -> bool {
        view.as_any().is::<V>() && (self.children.is_empty() || self.children_follow)
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(typed_view) = new_view.as_any().downcast_ref::<V>() else {
            return UpdateResult::Replaced;
        };
        if update_changes_nothing(typed_view, &self.view, &self.environment) {
            return UpdateResult::NoChange;
        }

        if self.mounted {
            self.unsubscribe_view_listenables();
        }
        self.known.take();
        self.view = typed_view.clone();
        let outer = core::mem::replace(&mut self.environment, crate::environment::current());
        let recolored = !self.environment.has_look_of(&outer);
        self.follow_environment();
        if self.control_is_disabled() {
            self.activation_key = None;
        }
        let (mut render_result, mut render_needs_layout) = self.update_render_object_from_view();
        if matches!(render_result, UpdateResult::Replaced) {
            if self.mounted {
                self.subscribe_view_listenables();
            }
            return UpdateResult::Replaced;
        }
        // Many render objects ask for the palette only when they draw.
        if recolored && !matches!(render_result, UpdateResult::Updated) {
            (render_result, render_needs_layout) = (UpdateResult::Updated, false);
        }
        self.sync_visual_animation();
        let child_result = self.update_children_from_view();
        if self.mounted {
            self.subscribe_view_listenables();
        }

        self.presentation_changed();

        let needs_layout = matches!(child_result, UpdateResult::Updated)
            || (matches!(render_result, UpdateResult::Updated) && render_needs_layout);
        if needs_layout {
            self.layout_state.invalidate();
        }
        let scroll_update = if !needs_layout {
            self.render_object
                .apply_view_scroll_offset(&mut self.children)
        } else {
            ScrollOffsetUpdate::None
        };
        if self.mounted {
            match scroll_update {
                ScrollOffsetUpdate::ChildrenChanged => {
                    crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id);
                }
                ScrollOffsetUpdate::NeedsComposite => {
                    crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                }
                ScrollOffsetUpdate::NeedsPaint => {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                ScrollOffsetUpdate::None => {}
            }
            if needs_layout {
                crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
            } else if matches!(render_result, UpdateResult::Updated) {
                if self.render_object.update_needs_composite() {
                    crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                } else if self.render_object.update_needs_subtree_paint() {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                } else {
                    crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                }
            }
            UpdateResult::NoChange
        } else if needs_layout || matches!(render_result, UpdateResult::Updated) {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    fn rebuild(&mut self) -> UpdateResult {
        self.known.take();
        let _environment = self.environment.enter();
        let (render_result, render_needs_layout) = self.update_render_object_from_view();
        if matches!(render_result, UpdateResult::Replaced) {
            return UpdateResult::Replaced;
        }
        self.sync_visual_animation();
        let child_result = self.update_children_from_view();
        self.presentation_changed();

        let needs_layout = matches!(child_result, UpdateResult::Updated)
            || (matches!(render_result, UpdateResult::Updated) && render_needs_layout);
        if needs_layout {
            self.layout_state.invalidate();
        }
        let scroll_update = if !needs_layout {
            self.render_object
                .apply_view_scroll_offset(&mut self.children)
        } else {
            ScrollOffsetUpdate::None
        };
        if self.mounted {
            match scroll_update {
                ScrollOffsetUpdate::ChildrenChanged => {
                    crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id);
                }
                ScrollOffsetUpdate::NeedsComposite => {
                    crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                }
                ScrollOffsetUpdate::NeedsPaint => {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                ScrollOffsetUpdate::None => {}
            }
            if needs_layout {
                crate::pipeline::mark_element_needs_layout(self.pipeline_id, self.id);
            } else if matches!(render_result, UpdateResult::Updated) {
                if self.render_object.update_needs_composite() {
                    crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                } else if self.render_object.update_needs_subtree_paint() {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                } else {
                    crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                }
            }
            UpdateResult::NoChange
        } else if needs_layout || matches!(render_result, UpdateResult::Updated) {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.pipeline_id = ctx.pipeline_id();
        self.mounted = true;
        self.sync_visual_animation();
        self.subscribe_view_listenables();
        if self
            .presenter()
            .is_some_and(|presenter| presenter.wants_presentation())
        {
            crate::pipeline::mark_presentations_changed(self.pipeline_id);
        }
        for child in &mut self.children {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        for child in &mut self.children {
            child.unmount();
        }
        self.render_object.unmounted();
        self.unsubscribe_view_listenables();
        self.presentation_changed();
        if self.animation_registered {
            crate::animation::set_active(self.pipeline_id, self.id, false);
            self.animation_registered = false;
        }
        self.mounted = false;
    }

    fn flex_factor(&self) -> u32 {
        // Check if this is a Spacer (which should expand to fill available space)
        u32::from(self.flexible)
    }

    fn fill_width(&self) -> bool {
        match self.settled() {
            Some(structure) => self.recall(
                structure,
                |known| &mut known.fills_width,
                || self.finds_fill_width(),
            ),
            None => self.finds_fill_width(),
        }
    }

    fn fill_height(&self) -> bool {
        match self.settled() {
            Some(structure) => self.recall(
                structure,
                |known| &mut known.fills_height,
                || self.finds_fill_height(),
            ),
            None => self.finds_fill_height(),
        }
    }

    fn move_focus_within(&mut self, backwards: bool) -> bool {
        let moved = (self.shared_control_mut()).is_some_and(|control| control.next_part(backwards));
        if moved {
            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
        }
        moved
    }

    fn wants_keyboard_focus(&self) -> bool {
        if self.control_is_disabled() {
            return false;
        }
        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::ToggleRenderObject>()
            .is_some_and(|object| object.is_focused())
            || self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::SliderRenderObject>()
                .is_some_and(|object| object.is_focused())
        {
            return true;
        }
        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::ButtonRenderObject>()
            .is_some_and(|button| button.is_focused())
            || self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::LinkRenderObject>()
                .is_some_and(|link| link.is_focused())
            || self.selectable_text().is_some_and(|text| text.is_focused())
            || self
                .shared_control()
                .is_some_and(|control| control.is_focused())
        {
            return true;
        }

        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::TextFieldRenderObject>()
            .is_some_and(|field| field.is_focused())
        {
            return true;
        }
        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::TextViewRenderObject>()
            .is_some_and(|text_view| text_view.is_focused())
        {
            return true;
        }
        if self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::SelectRenderObject>()
            .is_some_and(|select| select.is_focused())
        {
            return true;
        }
        if self.render_object.has_focus() {
            return true;
        }
        self.render_object
            .as_any()
            .downcast_ref::<crate::views::modifiers::FocusableRenderObject>()
            .is_some_and(|focusable| focusable.is_focused())
    }

    fn show_focus_ring(&mut self, shown: bool) -> bool {
        let object = self.render_object.as_any_mut();
        let ring = if let Some(button) = object.downcast_mut::<crate::views::ButtonRenderObject>() {
            &mut button.focus_ring
        } else if let Some(toggle) = object.downcast_mut::<crate::views::ToggleRenderObject>() {
            &mut toggle.focus_ring
        } else if let Some(slider) = object.downcast_mut::<crate::views::SliderRenderObject>() {
            &mut slider.focus_ring
        } else if let Some(control) = object.downcast_mut::<ControlRenderObject>() {
            &mut control.focus_ring
        } else {
            // The others show every focus, or leave it to the application.
            let changed =
                self.render_object.has_focus() && self.render_object.focus_changed(true, shown);
            self.follow_input();
            if changed {
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
            }
            return changed;
        };
        if core::mem::replace(ring, shown) == shown {
            return false;
        }
        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
        true
    }

    fn accepts_keyboard_focus(&self) -> bool {
        if self.control_is_disabled() {
            return false;
        }
        self.view.as_any().is::<crate::views::Button>()
            || self.view.as_any().is::<crate::views::Toggle>()
            || self.view.as_any().is::<crate::views::Slider>()
            || self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::LinkRenderObject>()
                .is_some_and(|link| link.is_enabled())
            || self.selectable_text().is_some()
            || self.shared_control().is_some()
            || self.render_object.accepts_focus()
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::TextField>()
                .is_some()
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::TextView>()
                .is_some()
            || self
                .view
                .as_any()
                .downcast_ref::<crate::views::Select>()
                .is_some()
            || self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::modifiers::FocusableRenderObject>()
                .is_some_and(|focusable| focusable.is_enabled())
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layout_state.offer(constraints);
        if self.keeps_layout(constraints) {
            return self.render_object.size();
        }
        self.layout_state.start(constraints);
        crate::element::note_layout();
        let reuse = self.layout_state.reports_changes();
        self.render_object
            .set_safe_area_insets(self.safe_area_insets);
        let child_insets = self
            .render_object
            .child_safe_area_insets(self.safe_area_insets);
        for child in &mut self.children {
            child.set_safe_area_insets(child_insets);
            child.set_layout_reuse(reuse);
            child.begin_layout();
        }
        // Delegate layout to the RenderObject (which may layout children)
        let type_name = core::any::type_name_of_val(&self.render_object);
        if crate::debug::is_enabled() {
            crate::logln!(
                "[RenderElement::layout] START: type_name={}, constraints=({:?}, {:?}) -> ({:?}, {:?})",
                type_name,
                constraints.min_width,
                constraints.min_height,
                constraints.max_width,
                constraints.max_height
            );
        }
        let animation = (self.mounted && self.render_object.animates_child_positions())
            .then(|| crate::animation::layout_animation(self.pipeline_id))
            .flatten()
            .filter(|_| {
                let _environment = self.environment.enter_for_motion();
                !<crate::ReduceMotion as crate::EnvironmentKey>::current()
            });
        let previous: Vec<Option<Point>> = if animation.is_some() {
            self.children
                .iter()
                .filter(|child| child.occupies_layout())
                .map(|child| child.has_layout_position().then(|| child.position()))
                .collect()
        } else {
            Vec::new()
        };
        let size = if self.children.iter().all(|child| child.occupies_layout()) {
            self.render_object
                .layout_with_children(constraints, &mut self.children)
        } else {
            // Containers see only the children they arrange. The others keep
            // their paint order and the position they were last given.
            let slots: Vec<bool> = self.children.iter().map(|c| c.occupies_layout()).collect();
            let (mut placed, others): (Vec<_>, Vec<_>) = core::mem::take(&mut self.children)
                .into_iter()
                .partition(|child| child.occupies_layout());
            let size = self
                .render_object
                .layout_with_children(constraints, &mut placed);
            let (mut placed, mut others) = (placed.into_iter(), others.into_iter());
            self.children = slots
                .into_iter()
                .filter_map(|occupied| {
                    if occupied {
                        placed.next()
                    } else {
                        others.next()
                    }
                })
                .collect();
            size
        };
        self.animate_moves(animation, &previous);
        self.sync_visual_animation();
        if crate::debug::is_enabled() {
            crate::logln!(
                "[RenderElement::layout] render_object returned size={}x{}",
                size.width,
                size.height
            );
        }
        if size == self.render_object.size()
            && self.render_object.depends_only_on_children()
            && self.children.iter().all(|c| c.layout_pass().is_some())
        {
            let is_plain = self.render_object.has_plain_layout()
                && self.children.iter().all(|c| c.has_plain_layout());
            self.layout_state.finish(is_plain);
        }
        size
    }

    fn hugs_content(&self) -> (bool, bool) {
        self.render_object.hugs_content(&self.children)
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
        if last == constraints {
            return true;
        }
        let decided = self.render_object.decides_size();
        let same = if last.is_same_except(constraints, decided) {
            true
        } else if let [child] = &mut self.children[..] {
            let size = child.bounds().size;
            self.render_object.takes_layout_of_child()
                && child.occupies_layout()
                && self.render_object.size() == size
                && constraints.constrain(size) == size
                && child.keeps_layout(constraints)
        } else {
            false
        };
        if same {
            self.layout_state.keep(constraints);
            self.render_object.keep_layout(constraints);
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
        self.moves.is_empty()
            && self.render_object.keeps_hits_inside()
            && self
                .layout_state
                .keeps_hits_inside(self.render_object.size(), &self.children)
    }

    fn children_near(&self, area: Rect) -> core::ops::Range<usize> {
        self.layout_state.children_near(area, &self.children)
    }

    fn reported_pass(&self) -> Option<u32> {
        self.layout_state.reported_pass()
    }

    fn was_offered_repeatedly(&self) -> bool {
        self.layout_state.was_offered_repeatedly()
    }

    fn relayout_child(&mut self, index: usize) -> Option<bool> {
        // A container only knows the children that take part in its layout, and
        // not where they glide.
        let settled = self.moves.is_empty()
            && crate::animation::layout_animation(self.pipeline_id).is_none()
            && self.children.iter().all(|child| child.occupies_layout());
        settled
            .then(|| self.render_object.relayout_child(index, &mut self.children))
            .flatten()
    }

    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        self.layout_state.constraints
    }

    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        if self.safe_area_insets != insets {
            self.layout_state.invalidate();
        }
        self.safe_area_insets = insets;
        self.render_object.set_safe_area_insets(insets);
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

    fn has_scroll_dependencies(&self) -> bool {
        if self.render_object.owns_child_viewport() {
            return false;
        }
        let structure =
            (self.settled()).unwrap_or(Structure::Frame(crate::element::layout_revision()));
        self.recall(
            structure,
            |known| &mut known.scrolls,
            || {
                self.render_object.depends_on_viewport()
                    || self.view_key().is_some()
                    || self
                        .children
                        .iter()
                        .any(|child| child.has_scroll_dependencies())
            },
        )
    }

    fn holds_select(&self) -> bool {
        let structure =
            (self.settled()).unwrap_or(Structure::Frame(crate::element::layout_revision()));
        self.recall(
            structure,
            |known| &mut known.holds_select,
            || {
                (self.render_object.as_any()).is::<crate::views::SelectRenderObject>()
                    || self.children.iter().any(|child| child.holds_select())
            },
        )
    }

    fn holds_preference_readers(&self) -> bool {
        let structure =
            (self.settled()).unwrap_or(Structure::Frame(crate::element::layout_revision()));
        self.recall(
            structure,
            |known| &mut known.reads_preferences,
            || (self.children.iter()).any(|child| child.holds_preference_readers()),
        )
    }

    fn holds_preference_writers(&self) -> bool {
        let structure =
            (self.settled()).unwrap_or(Structure::Frame(crate::element::layout_revision()));
        self.recall(
            structure,
            |known| &mut known.gives_preferences,
            || {
                crate::views::preference::gives_preference(self.render_object.as_any())
                    || (self.children.iter()).any(|child| child.holds_preference_writers())
            },
        )
    }

    fn takes_viewport_hint(&self) -> bool {
        if self.render_object.owns_child_viewport() {
            return false;
        }
        let structure =
            (self.settled()).unwrap_or(Structure::Frame(crate::element::layout_revision()));
        self.recall(
            structure,
            |known| &mut known.takes_viewport,
            || {
                self.render_object.depends_on_viewport()
                    || (self.children.iter()).any(|child| child.takes_viewport_hint())
            },
        )
    }

    fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
        if !self.takes_viewport_hint() {
            return false;
        }
        if self.render_object.set_viewport_hint(viewport) && self.mounted {
            crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
        }
        // The region of the untransformed children that can be visible.
        let viewport = match self.render_object.subtree_transform() {
            Some(transform) => transform
                .inverse()
                .map_or(viewport, |inverse| inverse.map_rect(viewport)),
            None => viewport,
        };
        let mut changed = false;
        for child in self.children.iter_mut() {
            let child_pos = child.position();
            let child_viewport = Rect::from_xywh(
                viewport.origin.x - child_pos.x,
                viewport.origin.y - child_pos.y,
                viewport.size.width,
                viewport.size.height,
            );
            if child.set_viewport_hint(child_viewport) {
                changed = true;
            }
        }
        changed
    }

    fn bounds(&self) -> Rect {
        Rect {
            origin: self.position,
            size: self.render_object.size(),
        }
    }

    fn hit_test(&self, point: Point) -> bool {
        // Translate point to local coordinates
        let local_point = Point {
            x: point.x - self.position.x,
            y: point.y - self.position.y,
        };
        self.render_object.hit_test(local_point)
    }

    fn render(&mut self) {
        // Render this element first
        let scope = self.environment.enter();
        self.render_object.render();
        drop(scope);

        // Render children
        for child in &mut self.children {
            child.render();
        }

        // TODO: Composite child buffers into parent buffer if parent has a buffer
        // This is currently handled by specialized Elements like WindowRenderElement
    }

    fn get_buffer(&self) -> Option<&crate::buffer::Buffer> {
        self.render_object.get_buffer()
    }

    fn clear_buffers(&mut self) {
        self.render_object.clear_buffer();
        for child in self.children.iter_mut() {
            child.clear_buffers();
        }
    }

    fn render_object(&self) -> Option<&dyn RenderObject> {
        Some(&self.render_object)
    }

    fn render_object_mut(&mut self) -> Option<&mut dyn RenderObject> {
        Some(&mut self.render_object)
    }

    fn avoid_input_occlusion(
        &mut self,
        occlusion: Option<Rect>,
        caret: Option<Rect>,
        reveal: bool,
    ) -> bool {
        if !self
            .render_object
            .avoid_input_occlusion(occlusion, caret, reveal)
        {
            return false;
        }
        self.show_scroll_offset();
        true
    }

    fn reveal_text_input(&mut self, request: Option<(Rect, Rect)>) -> bool {
        if !self.render_object.reveal_text_input(request) {
            return false;
        }
        self.show_scroll_offset();
        true
    }

    fn accessibility(&self) -> Option<crate::accessibility::AccessibilityInfo> {
        super::accessibility::describe(self.view.as_any(), self.render_object.as_any())
            .or_else(|| self.render_object.accessibility())
    }

    fn perform_accessibility_action(
        &mut self,
        part: u32,
        action: &crate::accessibility::AccessibilityAction,
    ) -> bool {
        if self.control_is_disabled() {
            return false;
        }
        if let Some(done) = super::accessibility::perform(
            self.view.as_any(),
            self.render_object.as_any_mut(),
            self.pipeline_id,
            self.id,
            part,
            action,
        ) {
            self.sync_visual_animation();
            return done;
        }
        if !self
            .render_object
            .perform_accessibility_action(part, action)
        {
            return false;
        }
        self.follow_input();
        self.sync_visual_animation();
        if action.required() == crate::accessibility::AccessibilityActions::SCROLL {
            self.show_scroll_offset();
        } else {
            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
        }
        true
    }

    fn text_is_read_only(&self) -> bool {
        self.selectable_text().is_some()
    }

    fn text_edit_state(&self) -> Option<crate::clipboard::TextEditState> {
        if let Some(text) = self.selectable_text() {
            return text.edit_state();
        }
        if self.control_is_disabled() {
            return None;
        }
        if let Some(view) = self.view.as_any().downcast_ref::<crate::views::TextField>() {
            let object = self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::TextFieldRenderObject>()?;
            return crate::views::text_field::text_edit_state(view, object);
        }
        let view = self
            .view
            .as_any()
            .downcast_ref::<crate::views::TextView>()?;
        let object = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::TextViewRenderObject>()?;
        crate::views::text_view::text_edit_state(view, object)
    }

    fn pointer_drag_needs_animation(&self) -> bool {
        if let Some(control) = self.shared_control() {
            return control.needs_press_ticks();
        }
        !self.control_is_disabled()
            && self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::TextViewRenderObject>()
                .is_some_and(|object| object.selection_drag_needs_animation())
    }

    fn advance_pointer_drag(&mut self, elapsed: core::time::Duration) -> bool {
        if self.control_is_disabled() {
            return false;
        }
        if let Some(control) = self.shared_control_mut() {
            return control.advance_press(elapsed);
        }
        let Some(view) = self.view.as_any().downcast_ref::<crate::views::TextView>() else {
            return false;
        };
        let Some(object) = self
            .render_object
            .as_any_mut()
            .downcast_mut::<crate::views::TextViewRenderObject>()
        else {
            return false;
        };
        let changed = crate::views::text_view::advance_text_selection_drag(view, object, elapsed);
        if changed {
            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
        }
        changed
    }

    fn apply_text_edit(
        &mut self,
        action: crate::clipboard::TextEditAction,
        text: Option<&str>,
    ) -> bool {
        if self.control_is_disabled() {
            return false;
        }
        let handled = if let Some(text) = self.selectable_text_mut() {
            text.apply(action)
        } else if let Some(view) = self.view.as_any().downcast_ref::<crate::views::TextField>() {
            self.render_object
                .as_any_mut()
                .downcast_mut::<crate::views::TextFieldRenderObject>()
                .is_some_and(|object| {
                    crate::views::text_field::apply_text_edit(view, object, action, text)
                })
        } else if let Some(view) = self.view.as_any().downcast_ref::<crate::views::TextView>() {
            self.render_object
                .as_any_mut()
                .downcast_mut::<crate::views::TextViewRenderObject>()
                .is_some_and(|object| {
                    crate::views::text_view::apply_text_edit(view, object, action, text)
                })
        } else {
            false
        };
        if handled {
            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
        }
        handled
    }

    fn text_input_state(&self) -> Option<crate::element::TextInputElementState> {
        if self.control_is_disabled() {
            return None;
        }
        if let Some(focusable) = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::modifiers::FocusableRenderObject>()
        {
            return focusable.text_input_state();
        }
        if self
            .view
            .as_any()
            .downcast_ref::<crate::views::TextField>()
            .is_some()
        {
            let render_object = self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::TextFieldRenderObject>()?;
            return render_object
                .is_focused()
                .then(|| render_object.text_input_state());
        }

        let render_object = self
            .render_object
            .as_any()
            .downcast_ref::<crate::views::TextViewRenderObject>()?;
        render_object
            .is_focused()
            .then(|| render_object.text_input_state())
    }

    fn handle_event(&mut self, event: &crate::event::Event, phase: crate::event::Phase) -> bool {
        let scope = self.environment.enter_for_motion();
        let handled = self.take_event(event, phase);
        drop(scope);
        self.follow_input();
        // What it did may have set something in motion.
        self.sync_visual_animation();
        handled
    }

    fn handle_gesture(&mut self, gesture: &crate::event::GestureInput) -> bool {
        let scope = self.environment.enter_for_motion();
        let handled = self.render_object.handle_gesture(gesture);
        drop(scope);
        self.follow_input();
        if handled {
            self.sync_visual_animation();
        }
        handled
    }

    fn press_repeat_timing(&self) -> Option<(core::time::Duration, core::time::Duration)> {
        self.view
            .as_any()
            .downcast_ref::<crate::views::Button>()
            .filter(|button| button.is_enabled())
            .and_then(crate::views::Button::press_repeat_timing)
            .or_else(|| self.render_object.press_repeat())
    }

    fn invoke_press_repeat(&self) -> bool {
        let Some(button) = self.view.as_any().downcast_ref::<crate::views::Button>() else {
            return self.render_object.repeat_press();
        };
        if !button.is_enabled() || button.press_repeat_timing().is_none() {
            return false;
        }
        button.invoke_on_click();
        true
    }
}

impl<V: View + Clone, R: RenderObject> RenderElement<V, R> {
    fn take_event(&mut self, _event: &crate::event::Event, _phase: crate::event::Phase) -> bool {
        use crate::event::{Event, MouseButton, MouseEvent, Phase};

        if let Event::ModifiersChanged(modifiers) = _event {
            if let Some(object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::TextViewRenderObject>()
            {
                object.pointer_modifiers = *modifiers;
            }
            if let Some(text) = self.selectable_text_mut() {
                text.set_pointer_modifiers(*modifiers);
            }
            self.render_object.set_pointer_modifiers(*modifiers);
            return false;
        }

        if self.control_is_disabled() {
            self.activation_key = None;
            return false;
        }

        if let Event::Keyboard(key_event) = _event {
            if _phase == Phase::Target {
                if let Some(toggle) = self.view.as_any().downcast_ref::<crate::views::Toggle>()
                    && let Some(object) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::ToggleRenderObject>()
                    && object.is_focused()
                    && let Some(activate) = object.activation_key(*key_event)
                {
                    if activate {
                        activate_toggle(toggle, object, self.pipeline_id, self.id);
                    }
                    return true;
                }
                if let Some(slider) = self.view.as_any().downcast_ref::<crate::views::Slider>()
                    && let Some(object) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::SliderRenderObject>()
                    && object.is_focused()
                    && let crate::event::KeyEvent::Pressed { keycode, .. } = key_event
                {
                    use crate::event::KeyCode;
                    let step = slider.keyboard_step();
                    let value = slider.get_value().get();
                    let next = match keycode {
                        KeyCode::Left | KeyCode::Down => Some(value - step),
                        KeyCode::Right | KeyCode::Up => Some(value + step),
                        KeyCode::PageDown => Some(value - step * 10.0),
                        KeyCode::PageUp => Some(value + step * 10.0),
                        KeyCode::Home => Some(slider.get_min()),
                        KeyCode::End => Some(slider.get_max()),
                        _ => None,
                    };
                    if let Some(next) = next {
                        let next = next.clamp(slider.get_min(), slider.get_max());
                        set_slider_value(object, slider, self.pipeline_id, self.id, next);
                        return true;
                    }
                }
            }
            if _phase == Phase::Target
                && let Some(text) = self.selectable_text_mut()
            {
                let handled = text.handle_keyboard(*key_event);
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Target
                && let Some(link) = self
                    .render_object
                    .as_any()
                    .downcast_ref::<crate::views::LinkRenderObject>()
            {
                return link.handle_keyboard(*key_event);
            }
            if _phase == Phase::Target
                && let Some(control) = self.shared_control_mut()
            {
                let handled = control.handle_keyboard(*key_event);
                if handled {
                    // Also what is not a state can look different.
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Target
                && let Some(button) = self.view.as_any().downcast_ref::<crate::views::Button>()
                && let Some(object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::ButtonRenderObject>()
                && let Some(activate) = object.handle_keyboard(*key_event)
            {
                if activate {
                    button.invoke_on_click();
                }
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                return true;
            }

            if self
                .render_object
                .as_any()
                .is::<crate::views::modifiers::OnEventRenderObject>()
                && self.render_object.handle_event(_event, _phase)
            {
                return true;
            }
            if _phase == Phase::Target
                && let Some(text_field) =
                    self.view.as_any().downcast_ref::<crate::views::TextField>()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextFieldRenderObject>()
            {
                let handled = crate::views::text_field::handle_text_field_keyboard(
                    text_field,
                    render_object,
                    *key_event,
                );
                // Enter writes the number anew, but is left to others as well.
                let is_rewritten = text_field.edits_number()
                    && matches!(
                        key_event,
                        crate::event::KeyEvent::Pressed {
                            keycode: crate::event::KeyCode::Enter,
                            ..
                        }
                    );
                if handled || is_rewritten {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Target
                && let Some(text_view) = self.view.as_any().downcast_ref::<crate::views::TextView>()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextViewRenderObject>()
            {
                let handled = crate::views::text_view::handle_text_view_keyboard(
                    text_view,
                    render_object,
                    *key_event,
                );
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if (_phase == Phase::Target || _phase == Phase::Bubble)
                && let Some(render_object) =
                    self.render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::modifiers::OnKeyRenderObject>()
            {
                return render_object.invoke_on_key(*key_event);
            }
            if _phase == Phase::Target
                && let Some(select_view) = self.view.as_any().downcast_ref::<crate::views::Select>()
                && let Some(select_ro) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::SelectRenderObject>()
                && select_ro.is_focused()
            {
                if let crate::event::KeyEvent::Released { keycode, .. } = key_event {
                    if self.activation_key == Some(*keycode) {
                        self.activation_key = None;
                        return true;
                    }
                }
                let handled = match key_event {
                    crate::event::KeyEvent::Pressed { keycode, .. } => {
                        if matches!(
                            keycode,
                            crate::event::KeyCode::Enter | crate::event::KeyCode::Space
                        ) {
                            if self.activation_key.is_some() {
                                return true;
                            }
                            self.activation_key = Some(*keycode);
                        }
                        if !select_ro.is_expanded() {
                            if matches!(
                                keycode,
                                crate::event::KeyCode::Enter
                                    | crate::event::KeyCode::Space
                                    | crate::event::KeyCode::Down
                                    | crate::event::KeyCode::Up
                                    | crate::event::KeyCode::Home
                                    | crate::event::KeyCode::End
                            ) {
                                activate_select(
                                    select_view,
                                    select_ro,
                                    Point::ZERO,
                                    true,
                                    self.pipeline_id,
                                    self.id,
                                );
                                return true;
                            }
                            return false;
                        }
                        match keycode {
                            crate::event::KeyCode::Home | crate::event::KeyCode::End => {
                                let index = if *keycode == crate::event::KeyCode::Home {
                                    0
                                } else {
                                    select_view.option_count().saturating_sub(1)
                                };
                                select_ro.set_hovered_index(Some(index));
                                select_ro.adjust_scroll();
                                true
                            }
                            crate::event::KeyCode::PageUp | crate::event::KeyCode::PageDown => {
                                let last = select_view.option_count().saturating_sub(1);
                                let current = select_ro.active_index().unwrap_or(0);
                                let index = if *keycode == crate::event::KeyCode::PageUp {
                                    current.saturating_sub(select_ro.page_step())
                                } else {
                                    current.saturating_add(select_ro.page_step()).min(last)
                                };
                                select_ro.set_hovered_index(Some(index));
                                select_ro.adjust_scroll();
                                true
                            }
                            crate::event::KeyCode::Up => {
                                let last = select_view.option_count().saturating_sub(1);
                                let new = (select_ro.active_index())
                                    .map_or(last, |index| index.saturating_sub(1));
                                select_ro.set_hovered_index(Some(new));
                                select_ro.adjust_scroll();
                                true
                            }
                            crate::event::KeyCode::Down => {
                                let last = select_view.option_count().saturating_sub(1);
                                let new = (select_ro.active_index())
                                    .map_or(0, |index| (index + 1).min(last));
                                select_ro.set_hovered_index(Some(new));
                                select_ro.adjust_scroll();
                                true
                            }
                            crate::event::KeyCode::Enter | crate::event::KeyCode::Space => {
                                if let Some(hovered) = select_ro.hovered_index() {
                                    if select_view.selected_index().get() != hovered {
                                        select_view.selected_index().set(hovered);
                                        select_view.invoke_on_change(hovered);
                                    }
                                }
                                select_view.expanded().set(false);
                                select_ro.set_expanded(false);
                                select_ro.set_hovered_index(None);
                                true
                            }
                            crate::event::KeyCode::Escape => {
                                select_view.expanded().set(false);
                                select_ro.set_expanded(false);
                                select_ro.set_hovered_index(None);
                                true
                            }
                            _ => false,
                        }
                    }
                    crate::event::KeyEvent::Char { c } if select_ro.is_expanded() => {
                        select_ro.typeahead(*c)
                    }
                    _ => false,
                };
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            // The dispatcher visits each ancestor during capture. Descending
            // here would invoke capture handlers again on the same path.
            if _phase == Phase::Capture {
                return false;
            }
            let has_focus = _phase == Phase::Target && self.render_object.has_focus();
            if has_focus && self.render_object.handle_event(_event, _phase) {
                self.show_event_result();
                return true;
            }
            if let Some(modal) = self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::modal::ModalLayerRenderObject>()
            {
                // Without focus the modal stands in for the window root, which
                // also offers unrouted keys to its content.
                return (_phase == Phase::Target
                    && self
                        .children
                        .iter_mut()
                        .any(|child| child.handle_event(_event, _phase)))
                    || modal.handle_key(key_event);
            }
            // Scroll containers receive unconsumed navigation on the normal
            // ancestor route, after the focused editor/control has handled it.
            if !has_focus
                && self.render_object.owns_child_viewport()
                && self.render_object.handle_event(_event, _phase)
            {
                match self.render_object.apply_scroll_offset(&mut self.children) {
                    ScrollOffsetUpdate::ChildrenChanged => {
                        crate::pipeline::mark_element_children_changed(self.pipeline_id, self.id);
                    }
                    ScrollOffsetUpdate::NeedsComposite => {
                        crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                    }
                    ScrollOffsetUpdate::NeedsPaint => {
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        for child in &self.children {
                            crate::pipeline::mark_element_needs_paint(self.pipeline_id, child.id());
                        }
                    }
                    ScrollOffsetUpdate::None => {}
                }
                return true;
            }
            for child in self.children.iter_mut() {
                if child.handle_event(_event, _phase) {
                    return true;
                }
            }
            return false;
        }

        if matches!(
            _event,
            Event::TextInputSelection { .. }
                | Event::TextInputPreedit { .. }
                | Event::TextInputCommit { .. }
                | Event::TextInputDeleteSurroundingText { .. }
                | Event::TextInputDone { .. }
        ) {
            if self
                .render_object
                .as_any()
                .is::<crate::views::modifiers::OnEventRenderObject>()
                && self.render_object.handle_event(_event, _phase)
            {
                return true;
            }
            if _phase == Phase::Target
                && let Some(text_field) =
                    self.view.as_any().downcast_ref::<crate::views::TextField>()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextFieldRenderObject>()
            {
                let handled = crate::views::text_field::handle_text_field_text_input(
                    text_field,
                    render_object,
                    _event,
                );
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Target
                && let Some(text_view) = self.view.as_any().downcast_ref::<crate::views::TextView>()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextViewRenderObject>()
            {
                let handled = crate::views::text_view::handle_text_view_text_input(
                    text_view,
                    render_object,
                    _event,
                );
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Capture {
                return false;
            }
            for child in self.children.iter_mut() {
                if child.handle_event(_event, _phase) {
                    return true;
                }
            }
            return false;
        }

        if let Event::Focus(focus_event) = _event {
            if _phase == Phase::Target {
                let focused = *focus_event == crate::event::FocusEvent::Gained;
                if !focused {
                    self.activation_key = None;
                }
                if let Some(text) = self.selectable_text_mut() {
                    text.handle_focus(*focus_event);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::ToggleRenderObject>()
                {
                    object.set_focused(focused);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(link) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::LinkRenderObject>()
                {
                    link.set_focused(focused);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(control) = self.shared_control_mut() {
                    control.set_focused(focused);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::SliderRenderObject>()
                {
                    object.set_focused(focused);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(button) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::ButtonRenderObject>()
                {
                    button.set_focused(focused);
                    if !focused {
                        button.set_keyboard_pressed(false);
                        button.set_pressed(false);
                    }
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(select) = self.view.as_any().downcast_ref::<crate::views::Select>()
                    && let Some(render_object) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::SelectRenderObject>()
                {
                    render_object.set_focused(focused);
                    if !focused {
                        select.expanded().set(false);
                        render_object.set_expanded(false);
                        render_object.set_hovered_index(None);
                        render_object.set_pressed(false);
                    }
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
            }

            if _phase == Phase::Target
                && self
                    .view
                    .as_any()
                    .downcast_ref::<crate::views::TextField>()
                    .is_some()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextFieldRenderObject>()
            {
                let handled =
                    crate::views::text_field::handle_text_field_focus(render_object, *focus_event);
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Target
                && self
                    .view
                    .as_any()
                    .downcast_ref::<crate::views::TextView>()
                    .is_some()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextViewRenderObject>()
            {
                let handled =
                    crate::views::text_view::handle_text_view_focus(render_object, *focus_event);
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }
            if _phase == Phase::Target
                && let Some(render_object) =
                    self.render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::modifiers::FocusableRenderObject>()
            {
                return render_object.handle_focus(*focus_event);
            }
            let focused = *focus_event == crate::event::FocusEvent::Gained;
            if _phase == Phase::Target
                && if focused {
                    self.render_object.accepts_focus()
                } else {
                    self.render_object.has_focus()
                }
            {
                if self.render_object.focus_changed(focused, false) {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                } else {
                    // Nothing to draw, but the pipeline keeps track of the focus.
                    crate::pipeline::mark_element_needs_composite(self.pipeline_id, self.id);
                }
                return true;
            }
            return false;
        }

        if let Event::TouchGesture(gesture) = _event {
            if _phase == Phase::Target
                && let Some(bar) =
                    self.render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::navigation::NavigationSidebarRenderObject>()
            {
                use crate::event::{GesturePhase, TouchGesture};
                use crate::views::navigation::Holder;
                match *gesture {
                    TouchGesture::CancelPress { id } | TouchGesture::Tap { id, .. } => {
                        bar.release(Holder::Touch(id));
                    }
                    TouchGesture::LongPress { id, x, y } => {
                        let at = Point::new(x, y);
                        // Whoever watches the lens for a while chooses as well.
                        if let Some(index) = bar.drop_lens(at, Holder::Touch(id)) {
                            choose_sidebar_item(bar, index, self.pipeline_id, self.id);
                            return true;
                        }
                    }
                    TouchGesture::Drag {
                        id, phase, x, y, ..
                    } if bar.has_lens() => {
                        let holder = Holder::Touch(id);
                        let at = Point::new(x, y);
                        let is_lit = match phase {
                            GesturePhase::Started => bar.press(at, holder),
                            GesturePhase::Moved => bar.drag(at, holder),
                            GesturePhase::Cancelled => {
                                bar.release(holder);
                                false
                            }
                            GesturePhase::Ended => {
                                if let Some(index) = bar.drop_lens(at, holder) {
                                    choose_sidebar_item(bar, index, self.pipeline_id, self.id);
                                }
                                false
                            }
                        };
                        if is_lit {
                            crate::pipeline::mark_element_needs_self_paint(
                                self.pipeline_id,
                                self.id,
                            );
                        }
                        return true;
                    }
                    _ => {}
                }
            }
            if matches!(_phase, Phase::Target | Phase::Bubble)
                && matches!(
                    gesture,
                    crate::event::TouchGesture::Scroll { .. }
                        | crate::event::TouchGesture::ScrollMomentum { .. }
                )
                && let Some(view) = self.view.as_any().downcast_ref::<crate::views::TextView>()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::TextViewRenderObject>()
            {
                let handled = crate::views::text_view::handle_text_view_scroll_gesture(
                    view,
                    render_object,
                    gesture,
                );
                if handled {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                return handled;
            }

            if matches!(_phase, Phase::Target | Phase::Bubble)
                && let crate::event::TouchGesture::Tap { x, y, .. } = gesture
                && self.render_object.hit_test(Point::new(*x, *y))
            {
                if let Some(click) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::modifiers::OnClickRenderObject>()
                    .filter(|click| click.is_enabled())
                {
                    click.invoke_on_click();
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if _phase == Phase::Target {
                    if let Some(link) = self
                        .render_object
                        .as_any()
                        .downcast_ref::<crate::views::LinkRenderObject>()
                    {
                        link.activate();
                        return true;
                    }
                    if let Some(control) = self.shared_control_mut() {
                        control.tap(Point::new(*x, *y));
                        return true;
                    }
                    if let Some(button) = self.view.as_any().downcast_ref::<crate::views::Button>()
                    {
                        button.invoke_on_click();
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return button.has_click_callback();
                    }
                    if let Some(item) = self.view.as_any().downcast_ref::<crate::views::MenuItem>()
                    {
                        item.invoke_on_click();
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    if let Some(toggle) = self.view.as_any().downcast_ref::<crate::views::Toggle>()
                        && let Some(render_object) =
                            self.render_object
                                .as_any_mut()
                                .downcast_mut::<crate::views::ToggleRenderObject>()
                    {
                        activate_toggle(toggle, render_object, self.pipeline_id, self.id);
                        return true;
                    }
                    if let Some(select) = self.view.as_any().downcast_ref::<crate::views::Select>()
                        && let Some(render_object) =
                            self.render_object
                                .as_any_mut()
                                .downcast_mut::<crate::views::SelectRenderObject>()
                    {
                        activate_select(
                            select,
                            render_object,
                            Point::new(*x, *y),
                            false,
                            self.pipeline_id,
                            self.id,
                        );
                        return true;
                    }
                    if let Some(slider) = self.view.as_any().downcast_ref::<crate::views::Slider>()
                        && let Some(render_object) =
                            self.render_object
                                .as_any_mut()
                                .downcast_mut::<crate::views::SliderRenderObject>()
                    {
                        reach_slider_value(render_object, slider, self.pipeline_id, self.id, *x);
                        return true;
                    }
                    if let Some(render_object) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::navigation::NavigationSidebarRenderObject>()
                    {
                        return activate_sidebar(
                            render_object,
                            *x,
                            *y,
                            self.pipeline_id,
                            self.id,
                        );
                    }
                }
            }
            if _phase == Phase::Target
                && let crate::event::TouchGesture::LongPress { x, y, .. } = gesture
                && let Some(control) = self.shared_control_mut()
                && control.long_press(Point::new(*x, *y))
            {
                return true;
            }
            if _phase == Phase::Target
                && let crate::event::TouchGesture::Tap { x, y, .. }
                | crate::event::TouchGesture::LongPress { x, y, .. } = gesture
                && self.render_object.hit_test(Point::new(*x, *y))
            {
                let select_word = matches!(gesture, crate::event::TouchGesture::LongPress { .. });
                let point = Point::new(*x, *y);
                if let Some(text) = self.selectable_text_mut()
                    && text.handle_touch(point, select_word)
                {
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
                if let Some(text_field) =
                    self.view.as_any().downcast_ref::<crate::views::TextField>()
                    && let Some(render_object) =
                        self.render_object
                            .as_any_mut()
                            .downcast_mut::<crate::views::TextFieldRenderObject>()
                {
                    let handled = crate::views::text_field::handle_text_field_touch(
                        text_field,
                        render_object,
                        *x,
                        *y,
                        select_word,
                    );
                    if handled {
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    }
                    return handled;
                }
                if let Some(view) = self.view.as_any().downcast_ref::<crate::views::TextView>()
                    && let Some(render_object) =
                        self.render_object
                            .as_any_mut()
                            .downcast_mut::<crate::views::TextViewRenderObject>()
                {
                    let handled = crate::views::text_view::handle_text_view_touch(
                        view,
                        render_object,
                        *x,
                        *y,
                        select_word,
                    );
                    if handled {
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    }
                    return handled;
                }
            }
            if let crate::event::TouchGesture::Drag { id, phase, x, .. } = gesture
                && _phase == Phase::Target
                && let Some(slider) = self.view.as_any().downcast_ref::<crate::views::Slider>()
                && let Some(render_object) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::SliderRenderObject>()
            {
                match phase {
                    crate::event::GesturePhase::Started => {
                        if render_object.begin_touch_drag(*id) {
                            sync_slider_dragging(slider, render_object, self.pipeline_id, self.id);
                            reach_slider_value(
                                render_object,
                                slider,
                                self.pipeline_id,
                                self.id,
                                *x,
                            );
                            return true;
                        }
                    }
                    crate::event::GesturePhase::Moved | crate::event::GesturePhase::Ended => {
                        if render_object.active_touch_id() == Some(*id) {
                            update_slider_value(
                                render_object,
                                slider,
                                self.pipeline_id,
                                self.id,
                                *x,
                            );
                            if *phase == crate::event::GesturePhase::Ended {
                                render_object.end_touch_drag(*id);
                                sync_slider_dragging(
                                    slider,
                                    render_object,
                                    self.pipeline_id,
                                    self.id,
                                );
                            }
                            return true;
                        }
                    }
                    crate::event::GesturePhase::Cancelled => {
                        if render_object.end_touch_drag(*id) {
                            sync_slider_dragging(slider, render_object, self.pipeline_id, self.id);
                            return true;
                        }
                    }
                }
            }
            if let crate::event::TouchGesture::CancelPress { id }
            | crate::event::TouchGesture::LongPress { id, .. } = gesture
                && let Some(select) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::SelectRenderObject>()
            {
                // It does not end as a tap.
                select.release_touch(*id, false);
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
            }
            if let crate::event::TouchGesture::CancelPress { id } = gesture {
                if let Some(button) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::ButtonRenderObject>()
                {
                    button.set_touch_pressed(*id, false);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                if let Some(item) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::menu::MenuItemRenderObject>()
                {
                    item.set_touch_pressed(*id, false);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                if let Some(toggle) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::ToggleRenderObject>()
                {
                    toggle.set_touch_pressed(*id, false);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                if let Some(link) = self
                    .render_object
                    .as_any_mut()
                    .downcast_mut::<crate::views::LinkRenderObject>()
                {
                    link.drop_touch(*id);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                if let Some(control) = self.shared_control_mut() {
                    control.drop_touch(*id);
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                }
                if let Some(slider) = self.view.as_any().downcast_ref::<crate::views::Slider>()
                    && let Some(render_object) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::SliderRenderObject>()
                {
                    if render_object.release_touch(*id) {
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    }
                    if render_object.end_touch_drag(*id) {
                        sync_slider_dragging(slider, render_object, self.pipeline_id, self.id);
                    }
                }
            }
            if self.render_object.handle_event(_event, _phase) {
                self.show_event_result();
                return true;
            }
            return false;
        }

        if let Event::Touch(change) = _event {
            if _phase == Phase::Target {
                let pressed = match change.phase {
                    crate::event::TouchPhase::Down => Some(true),
                    crate::event::TouchPhase::Up | crate::event::TouchPhase::Cancel => Some(false),
                    crate::event::TouchPhase::Move => None,
                };
                if let Some(pressed) = pressed {
                    if let Some(button) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::ButtonRenderObject>()
                    {
                        button.set_touch_pressed(change.id, pressed);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    if let Some(item) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::menu::MenuItemRenderObject>()
                    {
                        item.set_touch_pressed(change.id, pressed);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    if let Some(toggle) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::ToggleRenderObject>()
                    {
                        toggle.set_touch_pressed(change.id, pressed);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    if let Some(control) = self.shared_control_mut() {
                        let at = Point::new(change.x, change.y);
                        control.set_touch_pressed(change.id, at, pressed);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    // These only show it. The gestures of what is around them go on.
                    if let Some(select) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::SelectRenderObject>()
                    {
                        if pressed {
                            select.press_touch(change.id, Point::new(change.x, change.y));
                        } else {
                            let is_tap = change.phase == crate::event::TouchPhase::Up;
                            select.release_touch(change.id, is_tap);
                        }
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return false;
                    }
                    if let Some(slider) = self
                        .render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::SliderRenderObject>()
                    {
                        if pressed {
                            slider.press_touch(change.id);
                        } else {
                            slider.release_touch(change.id);
                        }
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return false;
                    }
                }
            }
            if _phase == Phase::Target
                && let Some(bar) =
                    self.render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::navigation::NavigationSidebarRenderObject>()
            {
                let holder = crate::views::navigation::Holder::Touch(change.id);
                match change.phase {
                    crate::event::TouchPhase::Down => {
                        if bar.press(Point::new(change.x, change.y), holder) {
                            crate::pipeline::mark_element_needs_self_paint(
                                self.pipeline_id,
                                self.id,
                            );
                        }
                    }
                    crate::event::TouchPhase::Cancel => {
                        bar.release(holder);
                    }
                    // The gesture that this belongs to tells where it goes.
                    crate::event::TouchPhase::Move | crate::event::TouchPhase::Up => {}
                }
                return false;
            }
            let handled = self.render_object.handle_event(_event, _phase);
            // A raw handler does not say that anything changed, see below.
            let is_raw =
                (self.render_object.as_any()).is::<crate::views::modifiers::OnEventRenderObject>();
            if handled && !is_raw {
                self.show_event_result();
            }
            return handled;
        }

        let Event::Mouse(mouse_event) = _event else {
            return false;
        };

        // Raw handlers report event consumption, not a pixel change. Their
        // reactive state or explicit invalidation schedules any needed paint,
        // just as it does for their keyboard and text input handlers.
        if self
            .render_object
            .as_any()
            .is::<crate::views::modifiers::OnEventRenderObject>()
        {
            return self.render_object.handle_event(_event, _phase);
        }

        let is_target_phase = _phase == Phase::Target;
        let is_bubble_phase = _phase == Phase::Bubble;

        if is_target_phase && let Some(text) = self.selectable_text_mut() {
            let handled = text.handle_mouse(mouse_event);
            if handled {
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
            }
            return handled;
        }

        if is_target_phase
            && let Some(text_field) = self.view.as_any().downcast_ref::<crate::views::TextField>()
            && let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::TextFieldRenderObject>()
        {
            match mouse_event {
                MouseEvent::Entered { .. } | MouseEvent::Moved { .. } => {
                    render_object.set_hovered(true)
                }
                MouseEvent::Exited { .. } => render_object.set_hovered(false),
                _ => {}
            }
            let hover_changed = matches!(
                mouse_event,
                MouseEvent::Entered { .. } | MouseEvent::Exited { .. }
            );
            let handled = crate::views::text_field::handle_text_field_mouse(
                text_field,
                render_object,
                mouse_event,
            ) || hover_changed;
            if handled {
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
            }
            return handled;
        }

        if is_target_phase
            && let Some(text_view) = self.view.as_any().downcast_ref::<crate::views::TextView>()
            && let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::TextViewRenderObject>()
        {
            let handled = crate::views::text_view::handle_text_view_mouse(
                text_view,
                render_object,
                mouse_event,
            );
            if handled {
                crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
            }
            return handled;
        }

        if (is_target_phase || is_bubble_phase)
            && self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::modifiers::OnClickRenderObject>()
                .is_some_and(|click| click.is_enabled())
        {
            if let MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } = mouse_event
                && self.render_object.hit_test(Point::new(*x, *y))
            {
                if let Some(render_object) =
                    self.render_object
                        .as_any_mut()
                        .downcast_mut::<crate::views::modifiers::OnClickRenderObject>()
                {
                    render_object.invoke_on_click();
                    crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                    return true;
                }
            }
        }

        if self.render_object.handle_event(_event, _phase) {
            self.show_event_result();
            return true;
        }

        if !is_target_phase {
            return false;
        }

        if let Some(button) = self.view.as_any().downcast_ref::<crate::views::Button>() {
            if let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::ButtonRenderObject>()
            {
                if crate::debug::is_enabled() {
                    crate::logln!(
                        "[RenderElement] Button event id={:?}: {:?}",
                        self.id,
                        mouse_event
                    );
                }
                match mouse_event {
                    MouseEvent::Entered { .. } => {
                        render_object.set_hovered(true);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::Exited { .. } => {
                        render_object.set_hovered(false);
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(true);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonCancelled {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        ..
                    } => {
                        if render_object.is_mouse_pressed() {
                            button.invoke_on_click();
                        }
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        // Preserve the visual transition while allowing a wrapping
                        // click modifier to supply the action for this button.
                        return button.has_click_callback();
                    }
                    _ => {}
                }
            }
        }

        if let Some(menu_item) = self.view.as_any().downcast_ref::<crate::views::MenuItem>() {
            if let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::menu::MenuItemRenderObject>()
            {
                match mouse_event {
                    MouseEvent::Entered { .. } => {
                        render_object.set_hovered(true);
                        menu_item.invoke_on_hover();
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::Exited { .. } => {
                        render_object.set_hovered(false);
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(true);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonCancelled {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        ..
                    } => {
                        if render_object.is_mouse_pressed() {
                            menu_item.invoke_on_click();
                        }
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    _ => {}
                }
            }
        }

        if let Some(_menu) = self.view.as_any().downcast_ref::<crate::views::Menu>() {
            if let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::menu::MenuRenderObject>()
            {
                match mouse_event {
                    MouseEvent::Entered { x, y } | MouseEvent::Moved { x, y } => {
                        let local_x = *x;
                        let local_y = *y;
                        let hovered = render_object.hit_test(local_x, local_y);
                        if hovered != render_object.hovered() {
                            render_object.set_hovered(hovered);
                            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        }
                        return true;
                    }
                    MouseEvent::Exited { .. } => {
                        if render_object.hovered().is_some() {
                            render_object.set_hovered(None);
                            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        }
                        return true;
                    }
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        let local_x = *x;
                        let local_y = *y;
                        if let Some(index) = render_object.hit_test(local_x, local_y) {
                            render_object.invoke_item(index);
                            return true;
                        }
                    }
                    _ => {}
                }
            }
        }

        if let Some(toggle) = self.view.as_any().downcast_ref::<crate::views::Toggle>() {
            if let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::ToggleRenderObject>()
            {
                match mouse_event {
                    MouseEvent::Entered { .. } | MouseEvent::Moved { .. } => {
                        render_object.set_hovered(true);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::Exited { .. } => {
                        render_object.set_hovered(false);
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(true);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonCancelled {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        ..
                    } => {
                        if crate::debug::is_enabled() {
                            crate::logln!("[RenderElement] Toggle click id={:?}", self.id);
                        }
                        let activate = render_object.is_mouse_pressed();
                        render_object.set_pressed(false);
                        if activate {
                            activate_toggle(toggle, render_object, self.pipeline_id, self.id);
                        }
                        return true;
                    }
                    _ => {}
                }
            }
        }

        if let Some(select) = self.view.as_any().downcast_ref::<crate::views::Select>() {
            if let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::SelectRenderObject>()
            {
                match mouse_event {
                    MouseEvent::Entered { x, y } | MouseEvent::Moved { x, y } => {
                        render_object.set_hovered(true);
                        let hovered = render_object.option_index_at_point(Point::new(*x, *y));
                        render_object.set_hovered_index(hovered);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::Wheel { delta_y, .. } if render_object.is_expanded() => {
                        render_object.scroll_by_wheel(*delta_y);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::Exited { .. } => {
                        render_object.set_hovered(false);
                        render_object.set_pressed(false);
                        render_object.set_hovered_index(None);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(true);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        return true;
                    }
                    MouseEvent::ButtonCancelled {
                        button: MouseButton::Left,
                        ..
                    } => {
                        render_object.set_pressed(false);
                        crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        // Preserve cancellation propagation while clearing visual state.
                        return false;
                    }
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        let activate = render_object.is_pressed();
                        render_object.set_pressed(false);
                        if activate {
                            activate_select(
                                select,
                                render_object,
                                Point::new(*x, *y),
                                false,
                                self.pipeline_id,
                                self.id,
                            );
                        } else {
                            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        }
                        return true;
                    }
                    _ => {}
                }
            }
        }

        if let Some(slider) = self.view.as_any().downcast_ref::<crate::views::Slider>() {
            if let Some(render_object) = self
                .render_object
                .as_any_mut()
                .downcast_mut::<crate::views::SliderRenderObject>()
            {
                if crate::debug::is_enabled() {
                    crate::logln!(
                        "[RenderElement] Slider event id={:?}: {:?} dragging={} size=({:.1},{:.1}) pos=({:.1},{:.1})",
                        self.id,
                        mouse_event,
                        render_object.is_dragging(),
                        render_object.size().width,
                        render_object.size().height,
                        self.position.x,
                        self.position.y
                    );
                }
                match mouse_event {
                    MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        x,
                        ..
                    } => {
                        render_object.set_dragging(true);
                        sync_slider_dragging(slider, render_object, self.pipeline_id, self.id);
                        reach_slider_value(render_object, slider, self.pipeline_id, self.id, *x);
                        return true;
                    }
                    MouseEvent::Moved { x, .. } => {
                        if render_object.is_mouse_dragging() {
                            update_slider_value(
                                render_object,
                                slider,
                                self.pipeline_id,
                                self.id,
                                *x,
                            );
                            return true;
                        }
                    }
                    MouseEvent::ButtonCancelled {
                        button: MouseButton::Left,
                        ..
                    } => {
                        if render_object.is_mouse_dragging() {
                            render_object.set_dragging(false);
                            sync_slider_dragging(slider, render_object, self.pipeline_id, self.id);
                            return true;
                        }
                    }
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        x,
                        ..
                    } => {
                        if render_object.is_mouse_dragging() {
                            update_slider_value(
                                render_object,
                                slider,
                                self.pipeline_id,
                                self.id,
                                *x,
                            );
                            render_object.set_dragging(false);
                            sync_slider_dragging(slider, render_object, self.pipeline_id, self.id);
                            return true;
                        }
                    }
                    MouseEvent::Exited { .. } => {}
                    _ => {}
                }
            }
        }

        // Handle CanvasView events
        if let Some(_canvas) = self
            .view
            .as_any()
            .downcast_ref::<crate::views::CanvasView>()
        {
            if let Some(render_object) = self
                .render_object
                .as_any()
                .downcast_ref::<crate::views::CanvasRenderObject>()
            {
                if let Some(handler) = render_object.event_handler() {
                    if let Ok(mut handler) = handler.try_borrow_mut() {
                        let handled = handler(_event);
                        if handled {
                            crate::pipeline::mark_element_needs_paint(self.pipeline_id, self.id);
                        }
                        return handled;
                    }
                }
            }
        }

        // Navigation sidebar is a real hit-test child, so Entered/Exited come
        // from EventDispatcher's hover-path diff at the sidebar/content edge.
        if let Some(render_object) =
            self.render_object
                .as_any_mut()
                .downcast_mut::<crate::views::navigation::NavigationSidebarRenderObject>()
        {
            use crate::views::navigation::Holder;
            match mouse_event {
                MouseEvent::Entered { x, y } | MouseEvent::Moved { x, y } => {
                    let is_lit = render_object.drag(Point::new(*x, *y), Holder::Mouse);
                    let hovered = render_object.index_at_point(*x, *y);
                    if is_lit || render_object.hovered_index() != hovered {
                        render_object.set_hovered_index(hovered);
                        crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                    }
                    return true;
                }
                MouseEvent::Exited { .. } => {
                    if render_object.hovered_index().is_some() {
                        render_object.set_hovered_index(None);
                        crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                    }
                    return true;
                }
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    // Nothing is chosen yet, so others may see it as well.
                    if render_object.press(Point::new(*x, *y), Holder::Mouse) {
                        crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                    }
                }
                MouseEvent::ButtonCancelled {
                    button: MouseButton::Left,
                    ..
                } => {
                    if render_object.release(Holder::Mouse) {
                        // The row below the pointer lights up again.
                        crate::pipeline::mark_element_needs_self_paint(self.pipeline_id, self.id);
                    }
                }
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    let at = Point::new(*x, *y);
                    if let Some(index) = render_object.drop_lens(at, Holder::Mouse) {
                        choose_sidebar_item(render_object, index, self.pipeline_id, self.id);
                        return true;
                    }
                    return activate_sidebar(render_object, *x, *y, self.pipeline_id, self.id);
                }
                _ => {}
            }
        }

        false
    }
}

#[cfg(test)]
mod control_state_tests {
    use super::*;
    use crate::event::{
        Event, FocusEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, Phase,
        TouchGesture,
    };
    use crate::state::{State, generate_state_id};
    use crate::views::{Button, ButtonRenderObject, Select, SelectRenderObject, TextField};
    use alloc::{rc::Rc, string::String, vec};
    use core::cell::Cell;

    fn key(code: KeyCode, pressed: bool) -> Event {
        Event::Keyboard(if pressed {
            KeyEvent::Pressed {
                keycode: code,
                modifiers: KeyModifiers::empty(),
            }
        } else {
            KeyEvent::Released {
                keycode: code,
                modifiers: KeyModifiers::empty(),
            }
        })
    }

    fn send(element: &mut dyn Element, event: Event) -> bool {
        element.handle_event(&event, Phase::Target)
    }

    fn mouse(pressed: bool) -> Event {
        Event::Mouse(if pressed {
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 5.0,
                y: 5.0,
                click_count: 1,
            }
        } else {
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 5.0,
                y: 5.0,
                click_count: 1,
            }
        })
    }

    #[test]
    fn button_keyboard_activation_is_focused_repeat_safe_and_cancelled_by_blur() {
        let count = Rc::new(Cell::new(0));
        let captured = count.clone();
        let mut element = Button::new("Save")
            .on_click(move || captured.set(captured.get() + 1))
            .create_element();
        assert!(element.accepts_keyboard_focus());
        assert!(!send(element.as_mut(), key(KeyCode::Enter, true)));
        send(element.as_mut(), Event::Focus(FocusEvent::Gained));
        assert!(element.wants_keyboard_focus());
        for code in [KeyCode::Enter, KeyCode::Space] {
            let before = count.get();
            assert!(send(element.as_mut(), key(code, true)));
            assert!(send(element.as_mut(), key(code, true)));
            assert_eq!(count.get(), before);
            assert!(
                element
                    .render_object()
                    .unwrap()
                    .as_any()
                    .downcast_ref::<ButtonRenderObject>()
                    .unwrap()
                    .is_keyboard_pressed()
            );
            assert!(send(element.as_mut(), key(code, false)));
            assert_eq!(count.get(), before + 1);
        }
        send(element.as_mut(), key(KeyCode::Space, true));
        send(element.as_mut(), Event::Focus(FocusEvent::Lost));
        assert!(!element.wants_keyboard_focus());
        send(element.as_mut(), key(KeyCode::Space, false));
        assert_eq!(count.get(), 2);
        assert!(
            !element
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<ButtonRenderObject>()
                .unwrap()
                .is_pressed()
        );
    }

    #[test]
    fn button_pointer_cancel_does_not_cancel_keyboard_press_or_activate() {
        let count = Rc::new(Cell::new(0));
        let captured = count.clone();
        let mut element = Button::new("Save")
            .on_click(move || captured.set(captured.get() + 1))
            .create_element();
        send(element.as_mut(), Event::Focus(FocusEvent::Gained));
        send(element.as_mut(), key(KeyCode::Space, true));
        send(element.as_mut(), mouse(true));
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 5.0,
                y: 5.0,
            }),
        );
        send(element.as_mut(), mouse(false));
        assert_eq!(count.get(), 0);
        assert!(
            element
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<ButtonRenderObject>()
                .unwrap()
                .is_keyboard_pressed()
        );
        send(element.as_mut(), key(KeyCode::Space, false));
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn disabled_button_rejects_captured_pointer_keyboard_touch_and_repeat() {
        let count = Rc::new(Cell::new(0));
        let captured = count.clone();
        let button = Button::new("Save").on_click(move || captured.set(captured.get() + 1));
        let mut element = button.create_element();
        element.layout(LayoutConstraints::tight(100.0, 40.0));
        send(element.as_mut(), Event::Focus(FocusEvent::Gained));
        send(element.as_mut(), key(KeyCode::Space, true));
        send(element.as_mut(), mouse(true));
        element.update(&button.enabled(false));
        assert!(!element.accepts_keyboard_focus());
        assert!(!element.wants_keyboard_focus());
        for event in [
            mouse(false),
            key(KeyCode::Space, false),
            Event::TouchGesture(TouchGesture::Tap {
                id: 1,
                x: 5.0,
                y: 5.0,
            }),
            Event::Focus(FocusEvent::Gained),
        ] {
            assert!(!send(element.as_mut(), event));
        }
        assert!(!element.invoke_press_repeat());
        assert_eq!(count.get(), 0);
    }

    #[test]
    fn select_focus_is_separate_from_expansion_and_keyboard_repeat_does_not_commit() {
        let selected = State::new(generate_state_id(), 0);
        let select = Select::new(
            vec![String::from("One"), String::from("Two")],
            selected.clone(),
        );
        let mut element = select.create_element();
        send(element.as_mut(), Event::Focus(FocusEvent::Gained));
        assert!(element.wants_keyboard_focus());
        assert!(!select.expanded().get());
        send(element.as_mut(), key(KeyCode::Enter, true));
        send(element.as_mut(), key(KeyCode::Enter, true));
        assert!(select.expanded().get());
        send(element.as_mut(), key(KeyCode::Enter, false));
        send(element.as_mut(), key(KeyCode::Down, true));
        send(element.as_mut(), key(KeyCode::Enter, true));
        send(element.as_mut(), key(KeyCode::Enter, false));
        assert_eq!(selected.get(), 1);
        assert!(!select.expanded().get());
        assert!(element.wants_keyboard_focus());
        send(element.as_mut(), key(KeyCode::Space, true));
        send(element.as_mut(), key(KeyCode::Space, false));
        assert!(select.expanded().get());
        send(element.as_mut(), Event::Focus(FocusEvent::Lost));
        assert!(!select.expanded().get());
        assert!(!element.wants_keyboard_focus());
        assert!(
            !element
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<SelectRenderObject>()
                .unwrap()
                .is_expanded()
        );
    }

    #[test]
    fn select_menu_pointer_hover_and_selection_use_overlay_bounds() {
        let selected = State::new(generate_state_id(), 0);
        let changes = Rc::new(Cell::new(0));
        let captured = changes.clone();
        let select = Select::new(
            vec![String::from("One"), String::from("Two")],
            selected.clone(),
        )
        .style(crate::views::SelectStyle::Menu)
        .on_change(move |_| captured.set(captured.get() + 1));
        let mut element = select.create_element();
        element.layout(LayoutConstraints::loose(260.0, 100.0));
        send(element.as_mut(), Event::Focus(FocusEvent::Gained));
        send(element.as_mut(), mouse(true));
        send(element.as_mut(), mouse(false));
        let hovered = |element: &dyn Element| {
            element
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<SelectRenderObject>()
                .unwrap()
                .hovered_index()
        };
        assert!(select.expanded().get());
        assert_eq!(hovered(element.as_ref()), None);
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::Moved { x: 250.0, y: 42.0 }),
        );
        assert_eq!(hovered(element.as_ref()), Some(1));
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::Moved { x: 20.0, y: 42.0 }),
        );
        assert_eq!(hovered(element.as_ref()), None);
        assert_eq!(selected.get(), 0);
        // Captured release outside the compact popup must not choose a row.
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 250.0,
                y: 42.0,
                click_count: 1,
            }),
        );
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 20.0,
                y: 42.0,
                click_count: 1,
            }),
        );
        assert_eq!(selected.get(), 0);
        assert_eq!(changes.get(), 0);
        assert!(!select.expanded().get());
        send(element.as_mut(), mouse(true));
        send(element.as_mut(), mouse(false));
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 250.0,
                y: 42.0,
                click_count: 1,
            }),
        );
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 250.0,
                y: 42.0,
                click_count: 1,
            }),
        );
        assert_eq!(selected.get(), 1);
        assert_eq!(changes.get(), 1);
        assert!(!select.expanded().get());
    }

    #[test]
    fn select_pointer_cancel_and_disabled_capture_cannot_open_menu() {
        let select = Select::new(
            vec![String::from("One")],
            State::new(generate_state_id(), 0),
        );
        let mut element = select.create_element();
        send(element.as_mut(), mouse(true));
        assert!(
            element
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<SelectRenderObject>()
                .unwrap()
                .is_pressed()
        );
        send(
            element.as_mut(),
            Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 5.0,
                y: 5.0,
            }),
        );
        send(element.as_mut(), mouse(false));
        assert!(!select.expanded().get());
        send(element.as_mut(), mouse(true));
        send(element.as_mut(), mouse(false));
        assert!(select.expanded().get());
        send(element.as_mut(), mouse(true));
        element.update(&select.clone().enabled(false));
        send(element.as_mut(), mouse(false));
        assert!(!select.expanded().get());
        assert!(!element.wants_keyboard_focus());
    }

    #[test]
    fn disabled_select_and_text_field_reject_focus_and_input() {
        let selected = State::new(generate_state_id(), 0);
        let select = Select::new(
            vec![String::from("One"), String::from("Two")],
            selected.clone(),
        )
        .enabled(false);
        let mut element = select.create_element();
        assert!(!element.accepts_keyboard_focus());
        assert!(!send(element.as_mut(), Event::Focus(FocusEvent::Gained)));
        assert!(!send(element.as_mut(), mouse(false)));
        assert!(!send(element.as_mut(), key(KeyCode::Down, true)));
        assert!(!select.expanded().get());
        let text = State::new(generate_state_id(), String::from("Original"));
        let field = TextField::new(text.clone());
        let mut element = field.create_element();
        send(element.as_mut(), Event::Focus(FocusEvent::Gained));
        element.update(&field.enabled(false));
        assert!(!element.accepts_keyboard_focus());
        assert!(!element.wants_keyboard_focus());
        assert!(element.text_input_state().is_none());
        assert!(!send(
            element.as_mut(),
            Event::Keyboard(KeyEvent::Char { c: 'x' })
        ));
        assert!(!send(element.as_mut(), mouse(true)));
        assert_eq!(text.get(), "Original");
    }
}

#[cfg(test)]
mod viewport_tests {
    use super::*;
    use crate::{
        event::{MouseEvent, ScrollSource, WheelPhase},
        pipeline::RenderingPipeline,
        prelude::*,
    };
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Clone)]
    struct Body {
        visible: Arc<Mutex<Vec<Rect>>>,
        layouts: Arc<AtomicUsize>,
    }
    struct BodyRender {
        view: Body,
        viewport: Option<Rect>,
    }
    impl View for Body {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(RenderElement::with_view_children_and_updater(
                self.clone(),
                |view| BodyRender {
                    view: view.clone(),
                    viewport: None,
                },
                |_, _| UpdateResult::NoChange,
                |_| Vec::new(),
            ))
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    impl ElementRenderObject for BodyRender {
        fn layout(&mut self, _: LayoutConstraints) -> Size {
            self.view.layouts.fetch_add(1, Ordering::Relaxed);
            Size::new(300.0, 3000.0)
        }
        fn size(&self) -> Size {
            Size::new(300.0, 3000.0)
        }
        fn render(&mut self) {}
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn depends_on_viewport(&self) -> bool {
            true
        }
        fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
            if self.viewport == Some(viewport) {
                return false;
            }
            self.viewport = Some(viewport);
            self.view.visible.lock().unwrap().push(viewport);
            true
        }
        fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
            let viewport = self.viewport.unwrap();
            let color = if viewport.origin.y < 100.0 {
                Color::rgb(20, 200, 40)
            } else {
                Color::rgb(220, 30, 50)
            };
            ctx.fill_rect(
                Rect::from_xywh(
                    origin.x,
                    origin.y + viewport.origin.y,
                    300.0,
                    viewport.size.height,
                ),
                color,
            );
            true
        }
    }
    #[test]
    fn viewport_paint_changes_retain_layout_and_refresh_scrolled_content() {
        let visible = Arc::new(Mutex::new(Vec::new()));
        let layouts = Arc::new(AtomicUsize::new(0));
        let body = Body {
            visible: visible.clone(),
            layouts: layouts.clone(),
        };
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Viewport", ScrollView::new(body).frame(300.0, 200.0))
                .decorated(false)
                .size(Size::new(300.0, 200.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let first = pipeline.render().unwrap().as_slice()[100 * 300 + 100] & 0xffffff;
        assert_eq!(first, 0x14c828);
        let before = layouts.load(Ordering::Relaxed);
        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -1000.0,
            x: 100.0,
            y: 100.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad
        })));
        let pixel = pipeline.render().unwrap().as_slice()[100 * 300 + 100] & 0xffffff;
        assert_eq!(
            pixel, 0xdc1e32,
            "must refresh the viewport-dependent child record"
        );
        assert_eq!(
            layouts.load(Ordering::Relaxed),
            before,
            "scrolling must not relayout the document"
        );
        assert!(visible.lock().unwrap().last().unwrap().origin.y >= 100.0);
        pipeline.teardown();
    }
    #[test]
    fn bound_vertical_reveal_moves_retained_content_without_relayout() {
        let visible = Arc::new(Mutex::new(Vec::new()));
        let layouts = Arc::new(AtomicUsize::new(0));
        let range = crate::state::State::new(crate::state::generate_state_id(), None);
        let body = Body {
            visible: visible.clone(),
            layouts: layouts.clone(),
        };
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new(
                "Range",
                ScrollView::new(body)
                    .scroll_to_vertical_range_state(range.clone())
                    .frame(300.0, 200.0),
            )
            .decorated(false)
            .size(Size::new(300.0, 200.0))
            .create_element(),
        );
        pipeline.layout_initial();
        pipeline.render();
        let before = layouts.load(Ordering::Relaxed);
        range.set(Some((500.0, 700.0)));
        assert_eq!(
            pipeline.render().unwrap().as_slice()[100 * 300 + 100] & 0xffffff,
            0xdc1e32
        );
        assert_eq!(visible.lock().unwrap().last().unwrap().origin.y, 500.0);
        assert_eq!(layouts.load(Ordering::Relaxed), before);
        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -100.0,
            x: 100.0,
            y: 100.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad
        })));
        pipeline.render();
        assert!(visible.lock().unwrap().last().unwrap().origin.y > 500.0);
        assert_eq!(layouts.load(Ordering::Relaxed), before);
        for _ in 0..10 {
            assert!(pipeline.render().is_none());
        }
        pipeline.teardown();
    }
}
