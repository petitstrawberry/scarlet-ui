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

/// A gesture that a render object takes part in.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GestureSpec {
    Drag(DragGesture),
}

/// A gesture that was recognized.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GestureInput {
    Drag(DragEvent),
}

#[derive(Default)]
pub(super) struct Gestures {
    /// What the present press can become. Keeps its allocation.
    armed: Vec<Armed>,
    session: Option<Session>,
    /// The mouse button is still down after its gesture has ended, and what is
    /// left of the press has no effect.
    spent: bool,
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
    clicks: u8,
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
                if Some(*id) == handler && specs.is_empty() && !only_clicks(current) {
                    armed.clear();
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
                        clicks,
                    };
                    // The innermost one of each kind.
                    let kind = core::mem::discriminant(spec);
                    match armed
                        .iter_mut()
                        .find(|outer| core::mem::discriminant(&outer.spec) == kind)
                    {
                        Some(outer) => *outer = new,
                        None => armed.push(new),
                    }
                }
            }
            element = path
                .get(depth + 1)
                .and_then(|next| element_tree.child_on_path(current, depth, *next));
        }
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
                ..
            }) => {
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
            _ => {}
        }
        false
    }

    /// What was pressed must neither act on the release nor look pressed.
    fn release_press(&mut self, element_tree: &mut ElementTree, armed: Armed) {
        self.dispatch_mouse(
            element_tree,
            &MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: armed.at.x,
                y: armed.at.y,
            },
        );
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
        let Some(contact) = self
            .gestures
            .session
            .as_ref()
            .and_then(|session| session.contact)
        else {
            return;
        };
        let at = Point::new(change.x, change.y);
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
