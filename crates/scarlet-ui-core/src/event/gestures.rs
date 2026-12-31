//! Gestures that views ask for, from the press to their end.
//!
//! Like a drag of `drag.rs`, a gesture belongs to the dispatcher. Its view may
//! move, change or go away in the meantime.

use super::EventDispatcher;
use super::drag::{distance, draggable, only_clicks};
use crate::element::{ElementId, ElementRenderObject, ElementTree, Space};
use crate::event::{
    Event, FocusEvent, GesturePhase, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent,
    TouchChange, TouchDragAxis, TouchFrame, TouchPhase,
};
use crate::geometry::{Offset, Point, Size};
use alloc::vec::Vec;
use core::time::Duration;

/// How far the mouse moves with its button down before a click is none.
const CLICK_SLOP: f32 = 5.0;
/// How soon and how close a tap follows another one to count with it.
const TAPS_WITHIN_NS: u64 = 400_000_000;
const TAPS_SLOP: f32 = 24.0;

/// When and how a drag begins. See
/// [`ViewExt::on_drag_gesture`](crate::ViewExt::on_drag_gesture).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragGesture {
    minimum_distance: f32,
    axis: TouchDragAxis,
}

impl DragGesture {
    /// A drag in any direction that begins after 5 logical pixels.
    pub const fn new() -> Self {
        Self {
            minimum_distance: 5.0,
            axis: TouchDragAxis::Both,
        }
    }

    /// How far the pointer moves before the drag begins. With 0 it begins with
    /// the press of a mouse button. It then takes the whole press, so that a
    /// click or a long press in the same place has no effect with a mouse.
    ///
    /// A finger always moves a little first, because the window has to tell a
    /// drag from a tap.
    pub const fn minimum_distance(mut self, distance: f32) -> Self {
        self.minimum_distance = distance;
        self
    }

    /// The direction of the drag. Inside a scroll view, a finger that moves the
    /// other way scrolls. With a mouse, the direction does not matter.
    ///
    /// With `Both`, the default, a finger on this view never scrolls what is
    /// around it. A scroll view *inside* this view keeps the finger with `Both`;
    /// with one axis it gets only the other direction.
    pub const fn axis(mut self, axis: TouchDragAxis) -> Self {
        self.axis = axis;
        self
    }

    pub(crate) const fn touch_axis(self) -> TouchDragAxis {
        self.axis
    }
}

impl Default for DragGesture {
    fn default() -> Self {
        Self::new()
    }
}

/// When a press counts as a long one. See
/// [`ViewExt::on_long_press_gesture`](crate::ViewExt::on_long_press_gesture).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LongPressGesture {
    minimum_duration: Duration,
    maximum_distance: f32,
}

impl LongPressGesture {
    /// Half a second, during which the pointer moves by less than 8 logical
    /// pixels.
    pub const fn new() -> Self {
        Self {
            minimum_duration: Duration::from_millis(500),
            maximum_distance: 8.0,
        }
    }

    /// How long the button or the finger stays down.
    pub const fn minimum_duration(mut self, duration: Duration) -> Self {
        self.minimum_duration = duration;
        self
    }

    /// How far the pointer may move meanwhile. In a scroll view, a finger
    /// scrolls after 8 pixels whatever this is.
    pub const fn maximum_distance(mut self, distance: f32) -> Self {
        self.maximum_distance = distance;
        self
    }
}

impl Default for LongPressGesture {
    fn default() -> Self {
        Self::new()
    }
}

/// What a gesture was made with. A pen counts as a mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerKind {
    Mouse,
    Touch,
}

/// The present state of a drag. Points are in the coordinates that the view had
/// when the button or the finger went down.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DragEvent {
    pub phase: GesturePhase,
    /// Where the button or the finger went down.
    pub start: Point,
    /// Where the pointer is now. It can be outside the view.
    pub location: Point,
    /// From `start` to `location`.
    pub translation: Offset,
    /// The size that the view had at the start.
    pub size: Size,
    /// The modifier keys that are down now. A change of them is a `Moved` as
    /// well.
    pub modifiers: KeyModifiers,
    /// How many clicks in a row this press is, 1 for the first. Always 1 for a
    /// finger.
    pub click_count: u8,
    pub pointer: PointerKind,
}

/// One click or tap, or several in a row.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TapEvent {
    /// Where it was, in the coordinates of the view.
    pub location: Point,
    pub size: Size,
    /// How many there were in a row, this one included.
    pub count: u8,
    pub modifiers: KeyModifiers,
    pub pointer: PointerKind,
}

/// A press that has lasted long enough, and still goes on.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LongPressEvent {
    /// Where the button or the finger went down, in the coordinates of the view.
    pub location: Point,
    pub size: Size,
    pub modifiers: KeyModifiers,
    pub pointer: PointerKind,
}

/// A gesture that a render object takes part in.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GestureSpec {
    Drag(DragGesture),
    /// `count` is at least 1.
    Tap {
        count: u8,
    },
    LongPress(LongPressGesture),
}

/// A gesture that was recognized.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GestureInput {
    Drag(DragEvent),
    Tap(TapEvent),
    LongPress(LongPressEvent),
}

#[derive(Default)]
pub(super) struct Gestures {
    /// What the present press can become. Keeps its allocation.
    armed: Vec<Armed>,
    session: Option<Session>,
    /// The mouse button is still down after its gesture has ended, and what is
    /// left of the press has no effect.
    spent: bool,
    /// Who used the last release of the left button.
    pub(super) release_handler: Option<ElementId>,
    last_tap: Option<LastTap>,
}

/// The last tap of a finger. The platform counts clicks, but not taps.
struct LastTap {
    target: ElementId,
    at: Point,
    time_ns: u64,
    count: u8,
}

/// A press that can still become a gesture.
#[derive(Clone, Copy)]
struct Armed {
    target: ElementId,
    spec: GestureSpec,
    /// Where the view was at the press.
    space: Space,
    size: Size,
    at: Point,
    /// The finger. The mouse has none.
    contact: Option<TouchChange>,
    /// How long the press has lasted.
    held: Duration,
    clicks: u8,
}

impl Armed {
    fn local(&self, at: Point) -> Point {
        let (x, y) = EventDispatcher::localize_point(at.x, at.y, self.space);
        Point::new(x, y)
    }

    fn pointer(&self) -> PointerKind {
        match self.contact {
            None => PointerKind::Mouse,
            Some(_) => PointerKind::Touch,
        }
    }

    fn is_long_press(&self) -> bool {
        matches!(self.spec, GestureSpec::LongPress(_))
    }
}

/// A drag that has begun.
struct Session {
    target: ElementId,
    space: Space,
    size: Size,
    start: Point,
    last: Point,
    modifiers: KeyModifiers,
    contact: Option<u64>,
    clicks: u8,
}

/// The text in `path` that a finger edits or selects.
pub(super) fn touched_text(element_tree: &ElementTree, path: &[ElementId]) -> Option<ElementId> {
    path.iter().rev().copied().find(|id| {
        element_tree.find_element(*id).is_some_and(|element| {
            element.text_is_read_only() || element.text_input_state().is_some()
        })
    })
}

/// Taps of different counts do not exclude each other.
fn same_kind(a: &GestureSpec, b: &GestureSpec) -> bool {
    match (a, b) {
        (GestureSpec::Tap { count: a }, GestureSpec::Tap { count: b }) => a == b,
        _ => core::mem::discriminant(a) == core::mem::discriminant(b),
    }
}

/// Whether this object asks for drags, and for nothing less.
pub(super) fn takes_drags(object: &dyn ElementRenderObject) -> bool {
    object
        .gestures()
        .iter()
        .any(|spec| matches!(spec, GestureSpec::Drag(_)))
}

impl EventDispatcher {
    /// A press reached the views of `path`, and `handler` took it. `dragged` is
    /// the view that a finger would drag.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn arm_gestures(
        &mut self,
        element_tree: &mut ElementTree,
        path: &[ElementId],
        spaces: &[Space],
        handler: Option<ElementId>,
        dragged: Option<ElementId>,
        at: Point,
        contact: Option<TouchChange>,
        clicks: u8,
    ) {
        let armed = &mut self.gestures.armed;
        armed.clear();
        let mut element = element_tree.root();
        for (depth, (id, space)) in path.iter().zip(spaces).enumerate() {
            let Some(current) = element.filter(|element| element.id() == *id) else {
                break;
            };
            if let Some(object) = current.render_object() {
                let specs = object.gestures();
                // With a finger, the view lifts after a rest instead.
                if contact.is_none() && draggable(current).is_some() {
                    armed.retain(|armed| !matches!(armed.spec, GestureSpec::Drag(_)));
                }
                // The views around one that uses the press for itself only have
                // what a press on a button leaves them.
                if Some(*id) == handler && specs.is_empty() {
                    if only_clicks(current) {
                        armed.retain(|armed| !matches!(armed.spec, GestureSpec::Tap { .. }));
                    } else {
                        armed.clear();
                    }
                }
                for spec in specs {
                    if matches!(spec, GestureSpec::Drag(_))
                        && contact.is_some()
                        && dragged != Some(*id)
                    {
                        continue;
                    }
                    let new = Armed {
                        target: *id,
                        spec: *spec,
                        space: *space,
                        size: current.bounds().size,
                        at,
                        contact,
                        held: Duration::ZERO,
                        clicks,
                    };
                    // The innermost one of each kind.
                    match armed.iter_mut().find(|outer| same_kind(&outer.spec, spec)) {
                        Some(outer) => *outer = new,
                        None => armed.push(new),
                    }
                }
            }
            element = path
                .get(depth + 1)
                .and_then(|next| element_tree.child_on_path(current, depth, *next));
        }
        // One click acts before two of them do.
        armed.sort_unstable_by_key(|armed| match armed.spec {
            GestureSpec::Tap { count } => count,
            _ => 0,
        });
        // Nothing else has used the press, so there is nothing to wait for.
        let at_once = armed.iter().copied().find(|armed| {
            contact.is_none()
                && handler == Some(armed.target)
                && matches!(armed.spec, GestureSpec::Drag(drag) if drag.minimum_distance <= 0.0)
        });
        if let Some(armed) = at_once {
            // The release will not come here, so nothing may wait for it.
            self.left_button_down = false;
            self.captured_id = None;
            self.captured_path.clear();
            self.captured_point = None;
            self.begin_gesture(element_tree, armed);
        }
    }

    /// The view `by` has a use of its own for the touch that has just begun, so
    /// that holding it means nothing to those around it.
    pub(super) fn keep_touch(&mut self, element_tree: &ElementTree, by: ElementId) {
        if self.gestures.armed.iter().any(Armed::is_long_press)
            && let Some(path) = element_tree.find_path_ids(by)
        {
            self.gestures.armed.retain(|armed| {
                !armed.is_long_press() || armed.target == by || !path.contains(&armed.target)
            });
        }
    }

    /// The press has become something else.
    pub(super) fn disarm_gestures(&mut self) {
        self.gestures.armed.clear();
    }

    /// Give a running gesture, or a press that can become one, the event before
    /// anything else. Returns whether that is all there is to do with it.
    pub(super) fn dispatch_gesture(
        &mut self,
        element_tree: &mut ElementTree,
        event: &Event,
    ) -> bool {
        let gestures = &self.gestures;
        if gestures.armed.is_empty() && gestures.session.is_none() && !gestures.spent {
            return false;
        }
        match event {
            Event::Mouse(event) if gestures.spent => self.use_up_press(element_tree, event),
            Event::Mouse(event) => {
                if gestures
                    .session
                    .as_ref()
                    .is_some_and(|session| session.contact.is_none())
                {
                    self.drag_with_mouse(element_tree, event)
                } else {
                    self.follow_press(element_tree, event)
                }
            }
            Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Escape,
                ..
            }) if gestures.session.is_some() => {
                self.end_gesture(element_tree, GesturePhase::Cancelled);
                // While the key is held down, it must not mean anything else.
                self.held_choice = Some(KeyCode::Escape);
                self.ignored_choice = self.held_choice;
                true
            }
            Event::Focus(FocusEvent::Lost) => {
                self.cancel_gestures(element_tree);
                false
            }
            _ => false,
        }
    }

    /// What is left to do after everything else has seen the event.
    pub(super) fn finish_gesture(&mut self, element_tree: &mut ElementTree, event: &Event) {
        if self.gestures.armed.is_empty() && self.gestures.session.is_none() {
            return;
        }
        match event {
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                let handler = self.gestures.release_handler;
                self.finish_tap(element_tree, Point::new(*x, *y), None, handler);
                self.gestures.armed.retain(|armed| armed.contact.is_some());
            }
            Event::TouchFrame(frame) => {
                for change in &frame.changes {
                    if matches!(change.phase, TouchPhase::Up | TouchPhase::Cancel) {
                        self.disarm_contact(change.id);
                    }
                }
            }
            _ => {}
        }
        if let Some(session) = &mut self.gestures.session
            && session.modifiers != self.modifiers
        {
            session.modifiers = self.modifiers;
            self.send_drag(element_tree, GesturePhase::Moved);
        }
    }

    fn disarm_contact(&mut self, id: u64) {
        self.gestures
            .armed
            .retain(|armed| armed.contact.is_none_or(|contact| contact.id != id));
    }

    /// A finger has tapped. `handler` is the view that has used the tap.
    pub(super) fn finish_touch_tap(
        &mut self,
        element_tree: &mut ElementTree,
        change: TouchChange,
        handler: Option<ElementId>,
    ) {
        let first = self
            .gestures
            .armed
            .iter()
            .find(|armed| matches!(armed.spec, GestureSpec::Tap { .. }));
        let Some(target) = first.map(|armed| armed.target) else {
            return;
        };
        let at = Point::new(change.x, change.y);
        let count = self
            .gestures
            .last_tap
            .as_ref()
            .filter(|last| {
                last.target == target
                    && change.time_ns.saturating_sub(last.time_ns) <= TAPS_WITHIN_NS
                    && distance(at, last.at) <= TAPS_SLOP
            })
            .map_or(1, |last| last.count.saturating_add(1));
        self.gestures.last_tap = Some(LastTap {
            target,
            at,
            time_ns: change.time_ns,
            count,
        });
        self.finish_tap(element_tree, at, Some((change.id, count)), handler);
    }

    /// Run the taps that are complete with a release at `at`. `touch` is the
    /// finger with the number of its taps.
    fn finish_tap(
        &mut self,
        element_tree: &mut ElementTree,
        at: Point,
        touch: Option<(u64, u8)>,
        handler: Option<ElementId>,
    ) {
        let id = touch.map(|(id, _)| id);
        let complete = |armed: &Armed| {
            let clicks = touch.map_or(armed.clicks, |(_, count)| count);
            armed.contact.map(|contact| contact.id) == id
                && (id.is_some() || distance(at, armed.at) < CLICK_SLOP)
                && matches!(armed.spec, GestureSpec::Tap { count } if clicks % count == 0)
        };
        if !self.gestures.armed.iter().any(complete) {
            return;
        }
        let Some(under) = self.hit_test_with_path_ids(element_tree, at) else {
            return;
        };
        // What is inside a view goes first.
        let around = handler
            .and_then(|handler| element_tree.find_path_ids(handler))
            .unwrap_or_default();
        for index in 0..self.gestures.armed.len() {
            let armed = self.gestures.armed[index];
            if !complete(&armed)
                || !under.contains(&armed.target)
                || (around.contains(&armed.target) && handler != Some(armed.target))
            {
                continue;
            }
            let event = TapEvent {
                location: armed.local(at),
                size: armed.size,
                count: touch.map_or(armed.clicks, |(_, count)| count),
                modifiers: self.modifiers,
                pointer: armed.pointer(),
            };
            if let Some(element) = element_tree.find_event_target(armed.target) {
                element.handle_gesture(&GestureInput::Tap(event));
            }
        }
    }

    /// Whether a press may become a long one, which only time can tell.
    pub(super) fn gesture_needs_ticks(&self) -> bool {
        self.gestures.armed.iter().any(Armed::is_long_press)
    }

    pub(super) fn advance_long_press(
        &mut self,
        element_tree: &mut ElementTree,
        elapsed: Duration,
    ) -> bool {
        let Some(armed) = self
            .gestures
            .armed
            .iter_mut()
            .find(|armed| armed.is_long_press())
        else {
            return false;
        };
        armed.held = armed.held.saturating_add(elapsed);
        if !matches!(armed.spec, GestureSpec::LongPress(press) if armed.held >= press.minimum_duration)
        {
            return false;
        }
        let armed = *armed;
        let asks = element_tree
            .find_element(armed.target)
            .and_then(|element| element.render_object())
            .is_some_and(|object| object.gestures().contains(&armed.spec));
        if !asks {
            self.gestures.armed.retain(|armed| !armed.is_long_press());
            return false;
        }
        self.gestures.armed.clear();
        self.disarm_drag();
        self.release_press(element_tree, armed);
        self.gestures.spent |= armed.contact.is_none();
        self.hide_tooltip(element_tree);
        let event = LongPressEvent {
            location: armed.local(armed.at),
            size: armed.size,
            modifiers: self.modifiers,
            pointer: armed.pointer(),
        };
        if let Some(element) = element_tree.find_event_target(armed.target) {
            element.handle_gesture(&GestureInput::LongPress(event));
        }
        true
    }

    fn use_up_press(&mut self, element_tree: &mut ElementTree, event: &MouseEvent) -> bool {
        match event {
            MouseEvent::Moved { .. } | MouseEvent::Entered { .. } | MouseEvent::Exited { .. } => {
                true
            }
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                self.gestures.spent = false;
                self.hover_at(element_tree, Point::new(*x, *y));
                true
            }
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => {
                self.gestures.spent = false;
                true
            }
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                ..
            } => {
                // Nothing told of the release.
                self.gestures.spent = false;
                false
            }
            _ => false,
        }
    }

    /// The mouse with its left button down, before any gesture has begun.
    fn follow_press(&mut self, element_tree: &mut ElementTree, event: &MouseEvent) -> bool {
        match event {
            MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y } => {
                let at = Point::new(*x, *y);
                let drag = self.gestures.armed.iter().copied().find(|armed| {
                    armed.contact.is_none()
                        && matches!(armed.spec, GestureSpec::Drag(drag)
                            if distance(at, armed.at) >= drag.minimum_distance.max(1.0))
                });
                let Some(armed) = drag else {
                    self.gestures.armed.retain(|armed| {
                        armed.contact.is_some() || stays_a_press(armed, at, CLICK_SLOP)
                    });
                    return false;
                };
                self.release_press(element_tree, armed);
                self.begin_gesture(element_tree, armed);
                self.move_gesture(element_tree, at);
                return true;
            }
            MouseEvent::ButtonPressed { .. }
            | MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => self.gestures.armed.retain(|armed| armed.contact.is_some()),
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                ..
            } => self.gestures.release_handler = None,
            // What is below the pointer is no longer what was pressed.
            MouseEvent::Wheel { .. } | MouseEvent::Exited { .. } => {
                self.gestures.armed.retain(|armed| !armed.is_long_press())
            }
            _ => {}
        }
        false
    }

    /// What was pressed must neither act on the release nor look pressed.
    fn release_press(&mut self, element_tree: &mut ElementTree, armed: Armed) {
        match armed.contact {
            None => {
                self.dispatch_mouse(
                    element_tree,
                    &MouseEvent::ButtonCancelled {
                        button: MouseButton::Left,
                        x: armed.at.x,
                        y: armed.at.y,
                    },
                );
            }
            // What the finger does from here on has no route.
            Some(contact) => {
                let cancel = TouchChange {
                    phase: TouchPhase::Cancel,
                    ..contact
                };
                let changes = alloc::vec![cancel];
                let frame =
                    TouchFrame::new(contact.seat_id, contact.serial, contact.time_ns, changes);
                self.dispatch_touch_frame(element_tree, &frame);
            }
        }
    }

    fn drag_with_mouse(&mut self, element_tree: &mut ElementTree, event: &MouseEvent) -> bool {
        match event {
            MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y } => {
                self.move_gesture(element_tree, Point::new(*x, *y));
                true
            }
            MouseEvent::Exited { .. } => true,
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let at = Point::new(*x, *y);
                self.move_gesture(element_tree, at);
                self.end_gesture(element_tree, GesturePhase::Ended);
                self.gestures.spent = false;
                self.hover_at(element_tree, at);
                true
            }
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => {
                self.end_gesture(element_tree, GesturePhase::Cancelled);
                self.gestures.spent = false;
                true
            }
            MouseEvent::ButtonPressed { button, .. } => {
                self.end_gesture(element_tree, GesturePhase::Cancelled);
                self.gestures.spent = *button != MouseButton::Left;
                false
            }
            _ => false,
        }
    }

    fn hover_at(&mut self, element_tree: &mut ElementTree, at: Point) {
        let path = self.hit_test_with_path_ids(element_tree, at);
        self.update_hover_path(element_tree, path.as_deref(), at.x, at.y);
    }

    /// What a finger does, before the views below it hear of it.
    pub(super) fn follow_touch(&mut self, element_tree: &mut ElementTree, change: TouchChange) {
        if change.phase == TouchPhase::Down {
            // Several fingers mean something else.
            self.gestures.armed.retain(|armed| armed.contact.is_none());
        }
        let at = Point::new(change.x, change.y);
        if change.phase == TouchPhase::Move {
            // Whether it is still a tap is for the touch arena to say.
            self.gestures.armed.retain(|armed| {
                armed.contact.is_none_or(|contact| contact.id != change.id)
                    || stays_a_press(armed, at, f32::INFINITY)
            });
        }
        let Some(contact) = self
            .gestures
            .session
            .as_ref()
            .and_then(|session| session.contact)
        else {
            return;
        };
        match change.phase {
            TouchPhase::Down => self.end_gesture(element_tree, GesturePhase::Cancelled),
            _ if change.id != contact => {}
            TouchPhase::Move => self.move_gesture(element_tree, at),
            TouchPhase::Up => {
                self.move_gesture(element_tree, at);
                self.end_gesture(element_tree, GesturePhase::Ended);
            }
            TouchPhase::Cancel => self.end_gesture(element_tree, GesturePhase::Cancelled),
        }
    }

    /// The touch arena has decided that a finger on a view with a drag gesture
    /// drags. A drag that has begun already hears of the finger itself.
    pub(super) fn drag_with_touch(
        &mut self,
        element_tree: &mut ElementTree,
        id: u64,
        phase: GesturePhase,
        at: Point,
    ) {
        if !matches!(phase, GesturePhase::Started | GesturePhase::Moved) {
            return;
        }
        let drag = self.gestures.armed.iter().copied().find(|armed| {
            armed.contact.is_some_and(|contact| contact.id == id)
                && matches!(armed.spec, GestureSpec::Drag(drag)
                    if distance(at, armed.at) >= drag.minimum_distance)
        });
        if let Some(armed) = drag {
            self.begin_gesture(element_tree, armed);
            self.move_gesture(element_tree, at);
        }
    }

    fn begin_gesture(&mut self, element_tree: &mut ElementTree, armed: Armed) {
        self.end_gesture(element_tree, GesturePhase::Cancelled);
        self.gestures.armed.clear();
        self.disarm_drag();
        self.hide_tooltip(element_tree);
        self.gestures.session = Some(Session {
            target: armed.target,
            space: armed.space,
            size: armed.size,
            start: armed.at,
            last: armed.at,
            modifiers: self.modifiers,
            contact: armed.contact.map(|contact| contact.id),
            clicks: armed.clicks,
        });
        self.send_drag(element_tree, GesturePhase::Started);
    }

    fn move_gesture(&mut self, element_tree: &mut ElementTree, at: Point) {
        if let Some(session) = &mut self.gestures.session
            && session.last != at
        {
            session.last = at;
            self.send_drag(element_tree, GesturePhase::Moved);
        }
    }

    /// End the drag that runs, if there is one.
    fn end_gesture(&mut self, element_tree: &mut ElementTree, phase: GesturePhase) {
        if self.gestures.session.is_some() {
            self.send_drag(element_tree, phase);
        }
        self.stop_session();
    }

    /// Forget the drag. If it was one of the mouse, its button is still down.
    fn stop_session(&mut self) {
        if let Some(session) = self.gestures.session.take() {
            self.gestures.spent |= session.contact.is_none();
        }
    }

    /// End all gestures without an effect, and do not wait for a release.
    pub(crate) fn cancel_gestures(&mut self, element_tree: &mut ElementTree) {
        self.end_gesture(element_tree, GesturePhase::Cancelled);
        self.gestures.armed.clear();
        self.gestures.spent = false;
    }

    fn send_drag(&mut self, element_tree: &mut ElementTree, phase: GesturePhase) {
        let Some(session) = &self.gestures.session else {
            return;
        };
        let local = |at: Point| {
            let (x, y) = Self::localize_point(at.x, at.y, session.space);
            Point::new(x, y)
        };
        let (start, location) = (local(session.start), local(session.last));
        let event = DragEvent {
            phase,
            start,
            location,
            translation: Offset::new(location.x - start.x, location.y - start.y),
            size: session.size,
            modifiers: session.modifiers,
            click_count: session.clicks,
            pointer: match session.contact {
                None => PointerKind::Mouse,
                Some(_) => PointerKind::Touch,
            },
        };
        let used = element_tree
            .find_event_target(session.target)
            .is_some_and(|element| element.handle_gesture(&GestureInput::Drag(event)));
        if !used {
            // The view is gone or was disabled, and has told so itself.
            self.stop_session();
        }
    }

    /// End the gestures of views that the last update has put out of reach: a
    /// view that is gone, that is on its way out, or that a modal now covers.
    pub(crate) fn forget_missing_gestures(&mut self, element_tree: &mut ElementTree) {
        if self.gestures.armed.is_empty() && self.gestures.session.is_none() {
            return;
        }
        let modal = self.modals.last().map(|(modal, _)| *modal);
        let mut path = core::mem::take(&mut self.hit_path_scratch);
        let mut armed = core::mem::take(&mut self.gestures.armed);
        armed.retain(|armed| is_in_reach(element_tree, armed.target, modal, &mut path));
        self.gestures.armed = armed;
        let missing =
            self.gestures.session.as_ref().is_some_and(|session| {
                !is_in_reach(element_tree, session.target, modal, &mut path)
            });
        self.hit_path_scratch = path;
        if missing {
            self.end_gesture(element_tree, GesturePhase::Cancelled);
        }
    }
}

/// Whether a pointer that is now at `at` can still tap, or press for long.
fn stays_a_press(armed: &Armed, at: Point, slop: f32) -> bool {
    let moved = distance(at, armed.at);
    match armed.spec {
        GestureSpec::Drag(_) => true,
        GestureSpec::Tap { .. } => moved < slop,
        GestureSpec::LongPress(press) => moved < press.maximum_distance,
    }
}

fn is_in_reach(
    element_tree: &ElementTree,
    target: ElementId,
    modal: Option<ElementId>,
    path: &mut Vec<ElementId>,
) -> bool {
    if !element_tree.find_path_ids_into(target, path)
        || modal.is_some_and(|modal| !path.contains(&modal))
    {
        return false;
    }
    let mut element = element_tree.root();
    for depth in 0..path.len() {
        let Some(current) = element.filter(|element| !element.is_leaving()) else {
            return false;
        };
        element = path
            .get(depth + 1)
            .and_then(|next| element_tree.child_on_path(current, depth, *next));
    }
    true
}

#[cfg(test)]
#[path = "gestures_tests.rs"]
mod tests;
