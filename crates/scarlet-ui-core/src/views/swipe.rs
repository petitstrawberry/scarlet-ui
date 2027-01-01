//! Commands beside a row, which appear when it is pushed aside.

use super::controls::{draw_label, label_width};
use super::{Menu, MenuItemContent, motion, style};
use crate::animation::{AnimatedValue, Animation};
use crate::color::{Color, ColorPalette};
use crate::element::{
    Element, LayoutConstraints, RenderElement, RenderObject, ScrollOffsetUpdate, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{
    Event, GesturePhase, MouseButton, MouseEvent, Phase, ScrollSource, TouchDragAxis, TouchGesture,
    TouchPhase, WheelPhase,
};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

const MIN_BUTTON_WIDTH: f32 = 72.0;
const PADDING: f32 = 14.0;
const GAP: f32 = 4.0;
/// How much of the row has to be uncovered to run the first action at once.
const FULL: f32 = 0.6;
const SETTLE: Animation = Animation::ease_out(Duration::from_millis(180));

/// A command beside a row. See [`SwipeActions`].
#[derive(Clone)]
pub struct SwipeAction {
    label: String,
    color: Option<Color>,
    destructive: bool,
    action: Rc<dyn Fn()>,
}

impl SwipeAction {
    pub fn new(label: impl Into<String>, action: impl Fn() + 'static) -> Self {
        Self {
            label: label.into(),
            color: None,
            destructive: false,
            action: Rc::new(action),
        }
    }

    /// Show that this removes something, in red.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Set the color of the button.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    fn fill(&self, palette: &ColorPalette) -> Color {
        self.color.unwrap_or_else(|| {
            if self.destructive {
                palette.error()
            } else {
                palette.info()
            }
        })
    }
}

/// The commands that appear when a row is pushed aside. Attach them with
/// [`ViewExt::swipe_actions`](crate::ViewExt::swipe_actions).
///
/// ```no_run
/// use scarlet_ui_core::prelude::*;
///
/// # fn delete(id: u32) {}
/// # fn mark(id: u32) {}
/// # let id = 1;
/// let row = Text::new("Message").swipe_actions(
///     SwipeActions::new()
///         .leading([SwipeAction::new("Read", move || mark(id))])
///         .trailing([SwipeAction::new("Delete", move || delete(id)).destructive()])
///         .full_swipe(true),
/// );
/// ```
#[derive(Clone, Default)]
pub struct SwipeActions {
    leading: Rc<[SwipeAction]>,
    trailing: Rc<[SwipeAction]>,
    full_swipe: bool,
}

impl SwipeActions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Show these when the row is pushed to the right, the first at the edge.
    pub fn leading(mut self, actions: impl Into<Vec<SwipeAction>>) -> Self {
        self.leading = actions.into().into();
        self
    }

    /// Show these when the row is pushed to the left, the first at the edge.
    pub fn trailing(mut self, actions: impl Into<Vec<SwipeAction>>) -> Self {
        self.trailing = actions.into().into();
        self
    }

    /// Whether a finger that goes on across most of the row runs the first
    /// action. It does not unless turned on.
    pub fn full_swipe(mut self, full_swipe: bool) -> Self {
        self.full_swipe = full_swipe;
        self
    }

    fn menu(&self) -> Option<Menu> {
        let actions = self.leading.iter().chain(self.trailing.iter());
        let items: Vec<_> = actions
            .map(|action| {
                let run = action.action.clone();
                MenuItemContent::new(action.label.as_str()).callback(move || run())
            })
            .collect();
        (!items.is_empty()).then(|| Menu::new(items))
    }
}

/// A view with commands beside it.
#[derive(Clone)]
pub struct SwipeActionsView<V: View> {
    inner: V,
    actions: SwipeActions,
}

impl<V: View> SwipeActionsView<V> {
    pub fn new(inner: V, actions: SwipeActions) -> Self {
        Self { inner, actions }
    }
}

impl<V: View + Clone> View for SwipeActionsView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| SwipeRenderObject {
                actions: view.actions.clone(),
                enabled: IsEnabled::current(),
                offset: AnimatedValue::new(0.0),
                gesture: None,
                pressed: None,
                touched: None,
                size: Size::ZERO,
            },
            |object, view| {
                object.actions = view.actions.clone();
                object.enabled = IsEnabled::current();
                if !object.enabled {
                    // Nobody will hear of the release.
                    object.let_go();
                }
                if !object.enabled {
                    object.settle(0.0);
                } else if let Some(open) = object.moved_open_offset() {
                    object.settle(open);
                }
                if object.offset.value() == 0.0 {
                    // Nothing of it is visible.
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| &view.inner,
        ))
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pusher {
    Finger(u64),
    Trackpad,
}

/// Someone who is pushing the row.
#[derive(Clone, Copy)]
struct Gesture {
    by: Pusher,
    /// Where the row would be if it followed without resistance.
    offset: f32,
    /// The direction of the last movement.
    last: f32,
    /// The only side that can be uncovered: 1 for the leading one.
    side: Option<f32>,
}

pub(crate) struct SwipeRenderObject {
    actions: SwipeActions,
    enabled: bool,
    /// How far the row is to the right of its place.
    offset: AnimatedValue<f32>,
    gesture: Option<Gesture>,
    /// The button under a mouse button that is held.
    pressed: Option<usize>,
    /// The button under a finger.
    touched: Option<(u64, usize)>,
    size: Size,
}

fn button_width(action: &SwipeAction) -> f32 {
    (label_width(&action.label) + 2.0 * PADDING).max(MIN_BUTTON_WIDTH)
}

impl SwipeRenderObject {
    fn side(&self, offset: f32) -> &Rc<[SwipeAction]> {
        if offset > 0.0 {
            &self.actions.leading
        } else {
            &self.actions.trailing
        }
    }

    /// Where the row rests with the buttons of a side visible.
    fn open_offset(&self, side: f32) -> f32 {
        let widths = self.side(side).iter().map(button_width).sum::<f32>();
        // Something of the row has to remain, to push it back.
        widths.min(self.size.width * 0.8) * side.signum()
    }

    /// Where an open row belongs now, if its width or the buttons are not what
    /// they were when it was opened.
    fn moved_open_offset(&self) -> Option<f32> {
        let target = *self.offset.target();
        if target == 0.0 || self.gesture.is_some() {
            return None;
        }
        let open = self.open_offset(target);
        (open != target).then_some(open)
    }

    fn is_open(&self) -> bool {
        *self.offset.target() != 0.0
    }

    fn is_shut(&self) -> bool {
        self.offset.value() == 0.0 && !self.is_open()
    }

    fn let_go(&mut self) {
        self.pressed = None;
        self.touched = None;
    }

    fn settle(&mut self, target: f32) {
        self.gesture = None;
        self.let_go();
        motion::move_to(&mut self.offset, target, Some(SETTLE));
    }

    fn begin(&mut self, by: Pusher) {
        let offset = self.offset.value();
        self.let_go();
        self.gesture = Some(Gesture {
            by,
            offset,
            last: 0.0,
            side: (offset != 0.0).then(|| offset.signum()),
        });
    }

    fn push(&mut self, by: Pusher, distance: f32) {
        let Some(mut gesture) = self.gesture.filter(|gesture| gesture.by == by) else {
            return;
        };
        if distance == 0.0 {
            return;
        }
        gesture.offset += distance;
        gesture.last = distance;
        let side = *gesture.side.get_or_insert(distance.signum());
        let mut uncovered = (gesture.offset * side).max(0.0);
        let open = self.open_offset(side).abs();
        if open == 0.0 || by == Pusher::Trackpad {
            // Its movement goes on after the fingers have left it.
            uncovered = uncovered.min(open);
            gesture.offset = uncovered * side;
        } else if !self.actions.full_swipe && uncovered > open {
            uncovered = open + (uncovered - open) * 0.2;
        }
        let shown = (uncovered * side).clamp(-self.size.width, self.size.width);
        self.gesture = Some(gesture);
        self.offset = AnimatedValue::new(shown);
    }

    fn is_full(&self) -> bool {
        self.actions.full_swipe
            && matches!(self.gesture, Some(gesture) if matches!(gesture.by, Pusher::Finger(_)))
            && self.offset.value().abs()
                > (self.size.width * FULL).max(self.open_offset(self.offset.value()).abs())
    }

    fn end(&mut self, by: Pusher, cancelled: bool) {
        let Some(gesture) = self.gesture.filter(|gesture| gesture.by == by) else {
            return;
        };
        let offset = self.offset.value();
        if cancelled || offset == 0.0 {
            self.settle(0.0);
        } else if self.is_full() {
            self.run(offset, 0);
        } else {
            let opens = gesture.last * offset > 0.0;
            let target = if opens { self.open_offset(offset) } else { 0.0 };
            self.settle(target);
        }
    }

    fn run(&mut self, side: f32, index: usize) {
        let Some(action) = self.side(side).get(index).cloned() else {
            return;
        };
        if action.destructive {
            // Another item is probably going to take this place.
            self.gesture = None;
            self.let_go();
            self.offset = AnimatedValue::new(0.0);
        } else {
            self.settle(0.0);
        }
        (action.action)();
    }

    /// The buttons as they are now, the first at the edge.
    fn buttons(&self) -> Vec<Rect> {
        let offset = self.offset.value();
        let actions = self.side(offset);
        let all: f32 = actions.iter().map(button_width).sum();
        let full = self.is_full();
        let mut from_edge = 0.0;
        (actions.iter().enumerate())
            .map(|(index, action)| {
                let width = match (full, index) {
                    (true, 0) => offset.abs(),
                    (true, _) => 0.0,
                    _ => button_width(action) / all * offset.abs(),
                };
                let left = if offset > 0.0 {
                    from_edge
                } else {
                    self.size.width - from_edge - width
                };
                from_edge += width;
                Rect::from_xywh(left, 0.0, width, self.size.height)
            })
            .collect()
    }

    fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        let point = Point::new(x, y);
        self.buttons().iter().position(|rect| rect.contains(point))
    }

    /// Take a click or tap while the buttons are visible.
    fn click(&mut self, button: Option<usize>) {
        match button {
            Some(index) => self.run(self.offset.value(), index),
            None => self.settle(0.0),
        }
    }

    fn handle_wheel(&mut self, event: &MouseEvent) -> bool {
        let MouseEvent::Wheel {
            delta_x,
            phase,
            source: ScrollSource::Trackpad,
            ..
        } = event
        else {
            return false;
        };
        match phase {
            WheelPhase::Started | WheelPhase::Moved => {
                if self.gesture.is_none() {
                    if !self.captures_wheel_event(event) {
                        return false;
                    }
                    self.begin(Pusher::Trackpad);
                }
                self.push(Pusher::Trackpad, *delta_x);
            }
            WheelPhase::Ended => self.end(Pusher::Trackpad, false),
            WheelPhase::Cancelled => self.end(Pusher::Trackpad, true),
        }
        true
    }

    fn place(&self, children: &mut [Box<dyn Element>]) -> bool {
        let place = Point::new(libm::roundf(self.offset.value()), 0.0);
        (children.first_mut()).is_some_and(|child| {
            let moves = child.position() != place;
            child.set_position(place);
            moves
        })
    }
}

impl RenderObject for SwipeRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = (children.first_mut()).map_or(Size::ZERO, |child| child.layout(constraints));
        if let Some(open) = self.moved_open_offset() {
            self.offset = AnimatedValue::new(open);
        }
        self.place(children);
        self.size
    }

    fn apply_scroll_offset(&mut self, children: &mut [Box<dyn Element>]) -> ScrollOffsetUpdate {
        self.place(children);
        ScrollOffsetUpdate::NeedsPaint
    }

    fn apply_view_scroll_offset(
        &mut self,
        children: &mut [Box<dyn Element>],
    ) -> ScrollOffsetUpdate {
        if self.place(children) {
            ScrollOffsetUpdate::NeedsPaint
        } else {
            ScrollOffsetUpdate::None
        }
    }

    fn update_needs_layout(&self) -> bool {
        false
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn clip_bounds(&self, origin: Point) -> Option<(Rect, f32)> {
        (!self.is_shut()).then(|| (Rect::new(origin, self.size), 0.0))
    }

    fn touch_drag_axis(&self, _: Point) -> Option<TouchDragAxis> {
        (self.enabled && self.actions.menu().is_some()).then_some(TouchDragAxis::Horizontal)
    }

    fn can_be_swiped(&self) -> bool {
        true
    }

    fn captures_wheel_event(&self, event: &MouseEvent) -> bool {
        let MouseEvent::Wheel {
            delta_x,
            delta_y,
            source: ScrollSource::Trackpad,
            ..
        } = *event
        else {
            return false;
        };
        let (x, y) = (delta_x, delta_y);
        let direction = if self.is_shut() {
            x
        } else {
            self.offset.value()
        };
        self.enabled && x.abs() > 1.5 * y.abs() && !self.side(direction).is_empty()
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !self.enabled {
            return false;
        }
        let is_open = self.is_open();
        match event {
            Event::TouchGesture(TouchGesture::Drag {
                id,
                phase: step,
                delta_x,
                ..
            }) if phase != Phase::Capture
                && self.gesture.is_none_or(|by| by.by == Pusher::Finger(*id)) =>
            {
                let by = Pusher::Finger(*id);
                match step {
                    GesturePhase::Started | GesturePhase::Moved => {
                        if self.gesture.is_none() {
                            self.begin(by);
                        }
                        self.push(by, *delta_x);
                    }
                    GesturePhase::Ended => self.end(by, false),
                    GesturePhase::Cancelled => self.end(by, true),
                }
                true
            }
            // Sent when something else is pressed.
            Event::TouchGesture(TouchGesture::CancelPress { id: u64::MAX }) => {
                self.settle(0.0);
                true
            }
            Event::Mouse(wheel @ MouseEvent::Wheel { .. }) if phase != Phase::Capture => {
                self.handle_wheel(wheel)
            }
            // The row has nothing to do with the rest while it is aside.
            _ if !is_open || phase == Phase::Bubble => false,
            Event::Touch(change) => {
                match change.phase {
                    TouchPhase::Down if self.touched.is_none() => {
                        let button = self.button_at(change.x, change.y);
                        self.touched = button.map(|button| (change.id, button));
                    }
                    TouchPhase::Up | TouchPhase::Cancel => {
                        self.touched.take_if(|(id, _)| *id == change.id);
                    }
                    _ => {}
                }
                true
            }
            Event::TouchGesture(TouchGesture::CancelPress { id }) => {
                self.touched.take_if(|(by, _)| by == id).is_some()
            }
            Event::TouchGesture(TouchGesture::Tap { x, y, .. }) => {
                self.click(self.button_at(*x, *y));
                true
            }
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                self.pressed = self.button_at(*x, *y);
                if self.pressed.is_none() {
                    self.settle(0.0);
                }
                true
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                let button = self.button_at(*x, *y);
                if let Some(pressed) = self.pressed.take()
                    && button == Some(pressed)
                {
                    self.click(button);
                }
                true
            }
            Event::Mouse(MouseEvent::ButtonCancelled { .. }) => self.pressed.take().is_some(),
            _ => false,
        }
    }

    fn context_menu(&self) -> Option<Menu> {
        self.actions.menu().filter(|_| self.enabled)
    }

    fn has_visual_animation(&self) -> bool {
        self.offset.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        motion::advance(&mut self.offset, Some(elapsed))
    }

    fn finish_visual_animation(&mut self) -> bool {
        motion::advance(&mut self.offset, None)
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
        let offset = self.offset.value();
        if offset == 0.0 {
            return;
        }
        let palette = ColorPalette::current();
        let actions = self.side(offset);
        for (index, (action, rect)) in actions.iter().zip(self.buttons()).enumerate() {
            let rect = Rect::from_xywh(
                origin.x + rect.left() + GAP / 2.0,
                origin.y + 1.0,
                rect.size.width - GAP,
                rect.size.height - 2.0,
            );
            if rect.size.width < 1.0 {
                continue;
            }
            let fill = action.fill(&palette);
            let radius = style::radius_for(rect, style::metrics().control_radius);
            ctx.fill_rounded_rect(rect, radius, fill);
            let label = legible_on(fill);
            let is_touched = self.touched.is_some_and(|(_, button)| button == index);
            if is_touched || self.pressed == Some(index) {
                ctx.fill_rounded_rect(rect, radius, label.with_opacity(0.18));
            }
            // It is uncovered with its button.
            let width = label_width(&action.label);
            ctx.push_clip(rect);
            draw_label(
                ctx,
                libm::roundf(rect.left() + (rect.size.width - width) / 2.0),
                rect.top(),
                rect.size.height,
                &action.label,
                label,
            );
            ctx.pop_clip();
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Black or white, whichever can be read on a color.
fn legible_on(color: Color) -> Color {
    let linear = |value: f32| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            libm::powf((value + 0.055) / 1.055, 2.4)
        }
    };
    let luminance = 0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b);
    // White has at least the contrast of large text here.
    if luminance < 0.3 {
        Color::WHITE
    } else {
        Color::rgb(28, 28, 30)
    }
}

#[cfg(test)]
#[path = "swipe_tests.rs"]
mod tests;
