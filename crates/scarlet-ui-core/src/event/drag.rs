//! Dragging a view onto another one, from the press to the drop.
//!
//! The drag belongs to the dispatcher and not to the view it began on, which
//! may be rebuilt, scrolled away or moved to another place in the meantime.

use super::EventDispatcher;
use crate::element::{Element, ElementId, ElementTree};
use crate::event::{
    Event, FocusEvent, GesturePhase, KeyCode, KeyEvent, MouseButton, MouseEvent, Phase,
    TouchChange, TouchFrame, TouchGesture, TouchPhase,
};
use crate::file_drop::FileDrag;
use crate::geometry::{Point, Rect};
use crate::view::ViewKey;
use crate::views::controls::ControlRenderObject;
use crate::views::drag_drop::{
    Destination, DragItem, DragPreview, DraggableRenderObject, DropDestinationRenderObject,
    ForeignFiles, face_of,
};
use crate::views::modal::Follow;
use crate::views::reaction::Held;
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::any::TypeId;
use core::time::Duration;

/// How far the pointer moves with its button down before a click is a drag.
const SLOP: f32 = 5.0;
/// How long a finger rests on a view to lift it, and how far it may shake.
const LIFT_AFTER: Duration = Duration::from_millis(400);
const LIFT_SLOP: f32 = 8.0;
/// The part of a scroll view that scrolls while a drag is held there, and the
/// speed at its edge in pixels per second.
const SCROLL_EDGE: f32 = 36.0;
const SCROLL_SPEED: f32 = 700.0;
/// How long the preview of a drag that was not dropped takes back to its view.
const RETURN: Duration = Duration::from_millis(180);

#[derive(Default)]
pub(super) struct Drags {
    armed: Option<Armed>,
    /// The view that shows the press.
    pressed: Option<ElementId>,
    session: Option<Session>,
    landed: Option<Landed>,
    serial: u32,
}

/// The press of a preview that is gone, until the views are built that show
/// where its view is now.
struct Landed {
    held: Box<Held>,
    source: ElementId,
    key: Option<ViewKey>,
    kind: TypeId,
}

/// A press that can still become a drag.
#[derive(Clone, Copy)]
struct Armed {
    source: ElementId,
    at: Point,
    /// Where the finger is now.
    last: Point,
    /// Whether the view answers to the press. If a control in it does, or if it
    /// is a row of a list, it does not.
    answers: bool,
    /// The finger, and how long it has been resting. The mouse has none.
    contact: Option<(TouchChange, Duration)>,
}

struct Session {
    item: Rc<dyn DragItem>,
    /// Files from another application have none. That one shows the drag, and
    /// keeps the pointer to itself.
    preview: Option<DragPreview>,
    /// How the preview answers to the press. It took that over from the view.
    held: Option<Box<Held>>,
    /// The key of the view, to know it again in another place.
    key: Option<ViewKey>,
    contact: Option<u64>,
    at: Point,
    target: Option<(ElementId, Rc<dyn Destination>)>,
    /// Whether a scroll view may have to move below the resting pointer.
    at_edge: bool,
    /// The scroll view that does, with the parts of pixels left over.
    scrolling: Option<ElementId>,
    rest: Point,
    /// The drag is over, and its preview on the way back.
    returning: Option<Returning>,
}

struct Returning {
    /// Where the pointer would be if the preview lay on its view.
    to: Point,
    elapsed: Duration,
}

pub(super) fn draggable(element: &dyn Element) -> Option<&DraggableRenderObject> {
    element
        .render_object()?
        .as_any()
        .downcast_ref::<DraggableRenderObject>()
        .filter(|object| object.is_enabled())
}

/// Whether an element that took a press only waits for its release, so that a
/// drag may take over. Sliders and editors drag for themselves.
pub(super) fn only_clicks(element: &dyn Element) -> bool {
    element.render_object().is_some_and(|object| {
        let object = object.as_any();
        object.is::<crate::views::ButtonRenderObject>()
            || object.is::<crate::views::ToggleRenderObject>()
            || crate::views::is_styled_control(object)
            || object.is::<crate::views::LinkRenderObject>()
            || object
                .downcast_ref::<ControlRenderObject>()
                .is_some_and(|control| !control.needs_press_ticks() && !control.is_dragging())
            || object.is::<crate::views::modifiers::OnClickRenderObject>()
    })
}

/// Whether a control that took a press shows it.
fn answers_itself(element: &dyn Element) -> bool {
    !(element.render_object()).is_some_and(|object| {
        let object = object.as_any();
        object.is::<crate::views::modifiers::OnClickRenderObject>()
    })
}

/// Change how a draggable view is held.
fn change_held(
    element_tree: &mut ElementTree,
    id: ElementId,
    change: impl FnOnce(&mut DraggableRenderObject),
) {
    let owner = element_tree.pipeline_id();
    let Some(element) = element_tree.find_element_mut(id) else {
        return;
    };
    let environment = element.environment().cloned();
    let scope = (environment.as_ref()).map(|environment| environment.enter_for_motion());
    let Some(object) = element
        .render_object_mut()
        .and_then(|object| object.as_any_mut().downcast_mut::<DraggableRenderObject>())
    else {
        return;
    };
    change(object);
    drop(scope);
    // No time passes, but it is noticed that it moves.
    element.advance_visual_animation(Duration::ZERO);
    crate::pipeline::mark_element_needs_composite(owner, id);
}

/// The key of a view, which can be described around modifiers of it.
fn key_around(element_tree: &ElementTree, path: &[ElementId]) -> Option<ViewKey> {
    for id in path.iter().rev().skip(1) {
        let element = element_tree.find_element(*id)?;
        if let Some(key) = element.view_key() {
            return Some(key.clone());
        }
        if element.children().len() != 1 {
            break;
        }
    }
    None
}

/// The draggable view with this key and type of value. In another container, it
/// is another element than before.
fn draggable_with_key(element: &dyn Element, key: &ViewKey, kind: TypeId) -> Option<ElementId> {
    if element.is_leaving() {
        return None;
    }
    if element.view_key() == Some(key) {
        let mut inner = element;
        while let [child] = inner.children() {
            inner = child.as_ref();
            if let Some(object) = draggable(inner) {
                let item = object.item(inner)?;
                return (item.payload().type_id() == kind).then(|| inner.id());
            }
        }
    }
    (element.children().iter()).find_map(|child| draggable_with_key(child.as_ref(), key, kind))
}

pub(super) fn distance(a: Point, b: Point) -> f32 {
    libm::hypotf(a.x - b.x, a.y - b.y)
}

/// Scrolling speed along one axis, for a pointer in a view that ends there.
fn edge_speed(at: f32, start: f32, end: f32) -> f32 {
    // In a small view, the middle half stays calm.
    let edge = SCROLL_EDGE.min((end - start) / 4.0);
    if edge <= 0.0 {
        return 0.0;
    }
    let depth = if at < start + edge {
        (at - start - edge) / edge
    } else {
        ((at - end + edge) / edge).max(0.0)
    };
    depth.clamp(-1.0, 1.0) * SCROLL_SPEED
}

impl EventDispatcher {
    /// What the window should show at the pointer.
    pub(crate) fn drag_preview(&self) -> Option<&DragPreview> {
        self.drags.session.as_ref()?.preview.as_ref()
    }

    pub(super) fn drag_needs_ticks(&self) -> bool {
        self.drags
            .armed
            .is_some_and(|armed| armed.contact.is_some())
            || self.drags.session.as_ref().is_some_and(|session| {
                session.at_edge
                    || session.returning.is_some()
                    || session.held.as_ref().is_some_and(|held| held.is_moving())
            })
    }

    /// Whether something is dragged with the mouse, from here or from another
    /// application.
    pub(super) fn drag_has_pointer(&self) -> bool {
        (self.drags.session.as_ref())
            .is_some_and(|session| session.contact.is_none() && session.returning.is_none())
    }

    /// A press reached the views of `path`, and `handler` took it.
    pub(super) fn arm_drag(
        &mut self,
        element_tree: &ElementTree,
        path: &[ElementId],
        handler: Option<ElementId>,
        at: Point,
        contact: Option<TouchChange>,
    ) {
        self.drags.armed = None;
        if contact.is_some() && self.drags.session.is_some() {
            // One item at a time, however many fingers there are.
            return;
        }
        let Some(root) = element_tree.root() else {
            return;
        };
        let mut element = Some(root);
        let mut source = None;
        let mut answers = false;
        let mut blocked = false;
        for (depth, id) in path.iter().enumerate() {
            let Some(current) = element.filter(|element| element.id() == *id) else {
                break;
            };
            if let Some(object) = draggable(current) {
                source = Some(*id);
                answers = !object.is_row();
                blocked = false;
            } else if Some(*id) == handler {
                blocked |= !only_clicks(current);
                answers &= !answers_itself(current);
                // One around the draggable view does not matter.
            }
            // A drag gesture closer to the pointer goes first.
            blocked |= current
                .render_object()
                .is_some_and(super::gestures::takes_drags);
            element = path.get(depth + 1).and_then(|next| {
                current
                    .children()
                    .iter()
                    .find(|child| child.id() == *next)
                    .map(|child| child.as_ref())
            });
        }
        if let Some(source) = source.filter(|_| !blocked) {
            self.drags.armed = Some(Armed {
                source,
                at,
                last: at,
                answers,
                contact: contact.map(|contact| (contact, Duration::ZERO)),
            });
        }
    }

    /// A finger came down on the views of `path`, and one of them used that.
    pub(super) fn share_touch(
        &mut self,
        element_tree: &ElementTree,
        path: &[ElementId],
        finger: u64,
        user: Option<ElementId>,
    ) {
        let Some(armed) = (self.drags.armed.as_mut()).filter(|armed| {
            armed
                .contact
                .is_some_and(|(contact, _)| contact.id == finger)
        }) else {
            return;
        };
        let depth = |id| path.iter().position(|other| *other == id);
        let is_inside = user.is_none_or(|user| depth(user) > depth(armed.source));
        if is_inside
            && (user.and_then(|user| element_tree.find_element(user))).is_none_or(answers_itself)
        {
            armed.answers = false;
        }
    }

    /// Have the view look pressed that a press can lift, and no other one.
    pub(super) fn show_drag_press(&mut self, element_tree: &mut ElementTree) {
        let pressed = (self.drags.armed)
            .filter(|armed| armed.answers)
            .map(|armed| armed.source);
        if pressed == self.drags.pressed {
            return;
        }
        if let Some(id) = core::mem::replace(&mut self.drags.pressed, pressed) {
            change_held(element_tree, id, DraggableRenderObject::release);
        }
        if let Some(id) = pressed {
            let face = element_tree.find_element(id).and_then(face_of);
            change_held(element_tree, id, |object| object.press(face));
        }
    }

    /// The press of a finger, or of the mouse, has become something else.
    pub(super) fn disarm_drag(&mut self, finger: Option<u64>) {
        self.drags
            .armed
            .take_if(|armed| armed.contact.map(|(contact, _)| contact.id) == finger);
    }

    /// Give a drag, or a press that can become one, the event before anything
    /// else. Returns whether that is all there is to do with it.
    pub(super) fn dispatch_drag(&mut self, element_tree: &mut ElementTree, event: &Event) -> bool {
        if self.drags.session.is_none() {
            if self.drags.armed.is_some() {
                return self.follow_armed(element_tree, event);
            }
            return false;
        }
        let session = self.drags.session.as_mut().expect("checked above");
        if session.returning.is_some() {
            // Whatever comes next does not wait for the preview.
            let begins = matches!(event, Event::Mouse(MouseEvent::ButtonPressed { .. }))
                || matches!(event, Event::TouchFrame(frame) if frame
                    .changes
                    .iter()
                    .any(|change| change.phase == TouchPhase::Down));
            if begins {
                self.drags.session = None;
            }
            return false;
        }
        if session.preview.is_none() {
            // The buttons are up again, though nothing told how it ended.
            if matches!(event, Event::Mouse(MouseEvent::ButtonPressed { .. })) {
                self.cancel_drag(element_tree);
            }
            return false;
        }
        let contact = session.contact;
        match event {
            Event::Mouse(MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y })
                if contact.is_none() =>
            {
                self.move_drag(element_tree, Point::new(*x, *y));
            }
            Event::Mouse(MouseEvent::Exited { .. }) if contact.is_none() => {
                self.set_drag_target(None);
                self.stop_drag_scrolling(element_tree);
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) if contact.is_none() => {
                self.move_drag(element_tree, Point::new(*x, *y));
                self.drop_drag(element_tree);
            }
            Event::Mouse(
                MouseEvent::ButtonCancelled {
                    button: MouseButton::Left,
                    ..
                }
                | MouseEvent::ButtonPressed { .. },
            ) if contact.is_none() => self.cancel_drag(element_tree),
            Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Escape,
                ..
            }) => self.cancel_drag(element_tree),
            Event::Focus(FocusEvent::Lost) => {
                self.cancel_drag(element_tree);
                return false;
            }
            Event::TouchFrame(frame) => {
                for change in &frame.changes {
                    if Some(change.id) != contact {
                        continue;
                    }
                    let at = Point::new(change.x, change.y);
                    match change.phase {
                        TouchPhase::Move => self.move_drag(element_tree, at),
                        TouchPhase::Up => {
                            self.move_drag(element_tree, at);
                            self.drop_drag(element_tree);
                            break;
                        }
                        TouchPhase::Cancel => {
                            self.cancel_drag(element_tree);
                            break;
                        }
                        TouchPhase::Down => {}
                    }
                }
                // Other fingers are not concerned. This one has no route.
                return false;
            }
            _ => return false,
        }
        true
    }

    fn follow_armed(&mut self, element_tree: &mut ElementTree, event: &Event) -> bool {
        let Some(armed) = self.drags.armed else {
            return false;
        };
        match event {
            Event::Mouse(MouseEvent::Moved { x, y }) if armed.contact.is_none() => {
                let at = Point::new(*x, *y);
                if distance(at, armed.at) < SLOP {
                    return false;
                }
                // The view was where it is until now, so begin there. Only what
                // the pointer went too far is made up for at once.
                let part = SLOP / distance(at, armed.at);
                let last = Point::new(
                    armed.at.x + (at.x - armed.at.x) * part,
                    armed.at.y + (at.y - armed.at.y) * part,
                );
                self.begin_drag(element_tree, Armed { last, ..armed });
                self.move_drag(element_tree, at);
                self.drags.session.is_some()
            }
            Event::Mouse(
                MouseEvent::ButtonPressed { .. }
                | MouseEvent::ButtonReleased { .. }
                | MouseEvent::ButtonCancelled { .. },
            )
            | Event::Focus(FocusEvent::Lost) => {
                self.drags.armed = None;
                false
            }
            Event::TouchFrame(frame) => {
                if let Some((contact, _)) = armed.contact
                    && frame.changes.iter().any(|change| {
                        // A second finger means something else.
                        change.id != contact.id && change.phase == TouchPhase::Down
                            || change.id == contact.id
                                && (change.phase != TouchPhase::Move
                                    || distance(Point::new(change.x, change.y), armed.at)
                                        >= LIFT_SLOP)
                    })
                {
                    self.drags.armed = None;
                } else if let (Some(armed), Some((contact, _))) =
                    (&mut self.drags.armed, armed.contact)
                {
                    for change in frame.changes.iter().filter(|it| it.id == contact.id) {
                        armed.last = Point::new(change.x, change.y);
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn begin_drag(&mut self, element_tree: &mut ElementTree, armed: Armed) {
        self.drags.armed = None;
        let Some(path) = element_tree.find_path_ids(armed.source) else {
            return;
        };
        let space = Self::path_spaces(element_tree, &path)
            .last()
            .copied()
            .unwrap_or(crate::element::Space::WINDOW);
        let Some(element) = element_tree.find_element(armed.source) else {
            return;
        };
        let size = element.bounds().size;
        let Some((item, environment, is_row)) = draggable(element).and_then(|object| {
            Some((object.item(element)?, object.environment(), object.is_row()))
        }) else {
            return;
        };
        // The preview takes the press over as it is, and the view is at rest.
        let mut held = None;
        change_held(element_tree, armed.source, |object| {
            held = object.held_mut().take();
        });
        self.drags.pressed = None;
        let held = held.unwrap_or_else(|| {
            let face = (element_tree.find_element(armed.source))
                .filter(|_| !is_row)
                .and_then(face_of);
            let _scope = environment.enter_for_motion();
            Box::new(if is_row { Held::row() } else { Held::new(face) })
        });
        self.disarm_gestures(armed.contact.map(|(contact, _)| contact.id));
        // What was pressed must neither act on the release nor look pressed.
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
                self.update_hover_path(element_tree, None, armed.at.x, armed.at.y);
            }
            Some((contact, _)) => {
                let cancel = TouchChange {
                    phase: TouchPhase::Cancel,
                    ..contact
                };
                self.dispatch_touch_frame(
                    element_tree,
                    &TouchFrame {
                        seat_id: contact.seat_id,
                        serial: contact.serial,
                        time_ns: contact.time_ns,
                        changes: alloc::vec![cancel],
                    },
                );
            }
        }
        self.hide_tooltip(element_tree);
        self.drags.serial = self.drags.serial.wrapping_add(1);
        let origin = space.to_window(Rect::new(space.origin, size)).origin;
        let grab = item
            .looks_like_source()
            .then(|| Point::new(armed.last.x - origin.x, armed.last.y - origin.y));
        let home = if grab.is_some() { origin } else { Point::ZERO };
        self.drags.session = Some(Session {
            item: item.clone(),
            preview: Some(DragPreview {
                serial: self.drags.serial,
                source: armed.source,
                is_row,
                item: item.clone(),
                environment,
                size,
                follow: Follow {
                    at: armed.last,
                    grab,
                    home,
                },
                swell: DragPreview::swell(&*item, &held),
            }),
            held: Some(held),
            key: key_around(element_tree, &path),
            contact: armed.contact.map(|(contact, _)| contact.id),
            at: armed.last,
            target: None,
            at_edge: false,
            scrolling: None,
            rest: Point::ZERO,
            returning: None,
        });
        item.set_active(true);
    }

    /// Follow files that another application drags over the window. Returns
    /// whether a view would take or took them.
    pub(crate) fn drag_files(&mut self, element_tree: &mut ElementTree, drag: FileDrag) -> bool {
        let foreign = |drags: &Drags| {
            drags
                .session
                .as_ref()
                .is_some_and(|session| session.preview.is_none())
        };
        let (files, at, dropped) = match drag {
            FileDrag::Moved { files, at } => (files, at, false),
            // A browser may announce files for a picture of a page and then
            // have none. Views are promised something to take.
            FileDrag::Dropped { files, at } if !files.files().is_empty() => (files, at, true),
            FileDrag::Dropped { .. } | FileDrag::Left => {
                if foreign(&self.drags) {
                    self.cancel_drag(element_tree);
                }
                return false;
            }
        };
        let item: Rc<dyn DragItem> = Rc::new(ForeignFiles(files));
        if foreign(&self.drags) {
            if let Some(session) = &mut self.drags.session {
                // After the drop more may be known about them.
                session.item = item;
            }
        } else {
            self.cancel_drag(element_tree);
            self.hide_tooltip(element_tree);
            self.drags.session = Some(Session {
                item,
                preview: None,
                held: None,
                key: None,
                contact: None,
                at,
                target: None,
                at_edge: false,
                scrolling: None,
                rest: Point::ZERO,
                returning: None,
            });
        }
        self.move_drag(element_tree, at);
        let taken = self
            .drags
            .session
            .as_ref()
            .is_some_and(|session| session.target.is_some());
        if dropped {
            self.drop_drag(element_tree);
        }
        taken
    }

    fn move_drag(&mut self, element_tree: &mut ElementTree, at: Point) {
        let Some(session) = &mut self.drags.session else {
            return;
        };
        session.at = at;
        if let Some(preview) = &mut session.preview {
            preview.follow.at = at;
        }
        self.retarget_drag(element_tree);
        let at_edge = self
            .drag_scrollers(element_tree)
            .iter()
            .any(|(_, speed)| *speed != Point::ZERO);
        if at_edge {
            if let Some(session) = &mut self.drags.session {
                session.at_edge = true;
            }
        } else {
            self.stop_drag_scrolling(element_tree);
        }
    }

    /// Find the innermost view below the pointer that takes what is dragged.
    pub(crate) fn retarget_drag(&mut self, element_tree: &mut ElementTree) {
        let Some(session) = self
            .drags
            .session
            .as_ref()
            .filter(|session| session.returning.is_none())
        else {
            return;
        };
        let item = session.item.clone();
        let target = self
            .hit_test_with_path_ids(element_tree, session.at)
            .and_then(|path| {
                path.iter().rev().find_map(|id| {
                    let element = element_tree.find_element(*id)?;
                    let destination = element
                        .render_object()?
                        .as_any()
                        .downcast_ref::<DropDestinationRenderObject>()?
                        .destination(element)?;
                    destination
                        .accepts(item.payload())
                        .then_some((*id, destination))
                })
            });
        self.set_drag_target(target);
    }

    fn set_drag_target(&mut self, target: Option<(ElementId, Rc<dyn Destination>)>) {
        let Some(session) = &mut self.drags.session else {
            return;
        };
        let item = session.item.clone();
        // Also when it is the same one, which may have been described anew.
        let previous = core::mem::replace(&mut session.target, target.clone());
        if previous.as_ref().map(|(id, _)| *id) == target.as_ref().map(|(id, _)| *id) {
            return;
        }
        if let Some((_, previous)) = previous {
            previous.set_targeted(false);
        }
        if let Some((_, target)) = target {
            target.set_targeted(true);
            target.enter(item.payload());
        }
    }

    fn drop_drag(&mut self, element_tree: &mut ElementTree) {
        let Some((id, destination)) = self
            .drags
            .session
            .as_mut()
            .and_then(|session| session.target.take())
        else {
            self.cancel_drag(element_tree);
            return;
        };
        self.stop_drag_scrolling(element_tree);
        let Some(session) = self.drags.session.take() else {
            return;
        };
        let at = element_tree
            .find_path_ids(id)
            .and_then(|path| Self::path_spaces(element_tree, &path).last().copied())
            .map_or(Point::ZERO, |space| {
                let flat = space.flat_point(session.at);
                Point::new(flat.x - space.origin.x, flat.y - space.origin.y)
            });
        destination.set_targeted(false);
        destination.take(session.item.payload(), at);
        session.item.set_active(false);
        self.hand_back(session);
    }

    /// The preview is gone. What is left of the press goes on in its view.
    fn hand_back(&mut self, session: Session) {
        let (Some(mut held), Some(preview)) = (session.held, session.preview) else {
            return;
        };
        {
            let _scope = preview.environment.enter_for_motion();
            held.set(false);
        }
        // What a row shows can be another item by now.
        if held.is_over() || held.is_row() {
            return;
        }
        self.drags.landed = Some(Landed {
            held,
            source: preview.source,
            key: session.key,
            kind: session.item.payload().type_id(),
        });
    }

    /// The views have been built since the last event.
    pub(crate) fn land_drag(&mut self, element_tree: &mut ElementTree) {
        let Some(landed) = self.drags.landed.take() else {
            return;
        };
        let is_there = element_tree
            .find_path_ids(landed.source)
            .is_some_and(|path| {
                (path.iter()).all(|id| {
                    (element_tree.find_element(*id)).is_some_and(|element| !element.is_leaving())
                })
            });
        let id = if is_there {
            Some(landed.source)
        } else {
            (landed.key.as_ref().zip(element_tree.root()))
                .and_then(|(key, root)| draggable_with_key(root, key, landed.kind))
        };
        if let Some(id) = id {
            change_held(element_tree, id, |object| {
                // It can be pressed again by now.
                object.held_mut().get_or_insert(landed.held);
            });
        }
    }

    /// End the drag without a drop.
    pub(crate) fn cancel_drag(&mut self, element_tree: &mut ElementTree) {
        self.drags.armed = None;
        self.show_drag_press(element_tree);
        if self
            .drags
            .session
            .as_ref()
            .is_none_or(|session| session.returning.is_some())
        {
            return;
        }
        self.set_drag_target(None);
        self.stop_drag_scrolling(element_tree);
        let Some(session) = &mut self.drags.session else {
            return;
        };
        if let (Some(held), Some(preview)) = (&mut session.held, &session.preview) {
            let _scope = preview.environment.enter_for_motion();
            held.set(false);
        }
        let item = session.item.clone();
        // Without the view there is no way back.
        let to = (session.preview.as_ref()).and_then(|preview| Self::home(element_tree, preview));
        match to {
            Some((to, _)) => {
                session.returning = Some(Returning {
                    to,
                    elapsed: Duration::ZERO,
                });
            }
            None => {
                if let Some(session) = self.drags.session.take() {
                    self.hand_back(session);
                }
            }
        }
        item.set_active(false);
    }

    /// Where the pointer has to be for the preview to lie on its view, and where
    /// that is.
    fn home(element_tree: &mut ElementTree, preview: &DragPreview) -> Option<(Point, Point)> {
        let path = element_tree.find_path_ids(preview.source)?;
        let space = Self::path_spaces(element_tree, &path).last().copied()?;
        let size = element_tree.find_element(preview.source)?.bounds().size;
        let home = space.to_window(Rect::new(space.origin, size));
        let at = preview.follow.grab.map_or(home.center(), |grab| {
            Point::new(home.left() + grab.x, home.top() + grab.y)
        });
        Some((at, home.origin))
    }

    /// The scroll views below the pointer from the inside out, and how fast
    /// the drag asks each to scroll.
    fn drag_scrollers(
        &self,
        element_tree: &mut ElementTree,
    ) -> alloc::vec::Vec<(ElementId, Point)> {
        let mut scrollers = alloc::vec::Vec::new();
        let Some(at) = self
            .drags
            .session
            .as_ref()
            .filter(|session| session.returning.is_none())
            .map(|session| session.at)
        else {
            return scrollers;
        };
        let Some(path) = self.hit_test_with_path_ids(element_tree, at) else {
            return scrollers;
        };
        let spaces = Self::path_spaces(element_tree, &path);
        for (id, space) in path.iter().zip(&spaces).rev() {
            let Some(viewport) = element_tree
                .find_element(*id)
                .and_then(|element| element.render_object())
                .filter(|object| object.accepts_touch_scroll())
                .and_then(|object| object.clip_bounds(space.origin))
                .map(|(viewport, _)| viewport)
            else {
                continue;
            };
            let at = space.flat_point(at);
            scrollers.push((
                *id,
                Point::new(
                    edge_speed(at.x, viewport.left(), viewport.right()),
                    edge_speed(at.y, viewport.top(), viewport.bottom()),
                ),
            ));
        }
        scrollers
    }

    fn scroll_for_drag(
        element_tree: &mut ElementTree,
        id: ElementId,
        phase: GesturePhase,
        by: Point,
    ) -> bool {
        element_tree.find_element_mut(id).is_some_and(|element| {
            element.handle_event(
                &Event::TouchGesture(TouchGesture::ScrollMomentum {
                    id: 0,
                    phase,
                    delta_x: -by.x,
                    delta_y: -by.y,
                }),
                Phase::Target,
            )
        })
    }

    fn stop_drag_scrolling(&mut self, element_tree: &mut ElementTree) {
        let Some(session) = &mut self.drags.session else {
            return;
        };
        session.at_edge = false;
        session.rest = Point::ZERO;
        if let Some(scroller) = session.scrolling.take() {
            Self::scroll_for_drag(element_tree, scroller, GesturePhase::Ended, Point::ZERO);
        }
    }

    pub(super) fn advance_drag(
        &mut self,
        element_tree: &mut ElementTree,
        elapsed: Duration,
    ) -> bool {
        if let Some(Armed {
            contact: Some((_, rested)),
            ..
        }) = &mut self.drags.armed
        {
            *rested = rested.saturating_add(elapsed);
            if *rested >= LIFT_AFTER
                && let Some(armed) = self.drags.armed
            {
                self.begin_drag(element_tree, armed);
                self.move_drag(element_tree, armed.last);
                return true;
            }
        }
        let Some(session) = &mut self.drags.session else {
            return false;
        };
        let mut advanced = false;
        if let (Some(held), Some(preview)) = (&mut session.held, &mut session.preview) {
            advanced = held.advance(elapsed);
            if advanced {
                preview.swell = DragPreview::swell(&*preview.item, held);
            }
        }
        if let Some(returning) = &mut session.returning {
            let rest = |elapsed: Duration| {
                let left = 1.0 - elapsed.as_secs_f32() / RETURN.as_secs_f32();
                left * left * left
            };
            let before = rest(returning.elapsed);
            returning.elapsed = returning.elapsed.saturating_add(elapsed);
            if returning.elapsed >= RETURN {
                if let Some(session) = self.drags.session.take() {
                    self.hand_back(session);
                }
                return true;
            }
            if let Some(preview) = &mut session.preview {
                // The view may be moving. Hearing that the drag is over can
                // have sent it somewhere else.
                if let Some((to, home)) = Self::home(element_tree, preview) {
                    returning.to = to;
                    if preview.follow.grab.is_some() {
                        preview.follow.home = home;
                    }
                }
                let (to, left) = (returning.to, rest(returning.elapsed) / before);
                let at = &mut preview.follow.at;
                *at = Point::new(to.x + (at.x - to.x) * left, to.y + (at.y - to.y) * left);
            }
            return true;
        }
        if !session.at_edge {
            return advanced;
        }
        // After a long pause, do not jump.
        let seconds = elapsed.min(Duration::from_millis(50)).as_secs_f32();
        let rest = session.rest;
        let scrollers = self.drag_scrollers(element_tree);
        let mut waiting = false;
        for (id, speed) in scrollers {
            if speed == Point::ZERO {
                continue;
            }
            let by = Point::new(rest.x + speed.x * seconds, rest.y + speed.y * seconds);
            let whole = Point::new(libm::truncf(by.x), libm::truncf(by.y));
            if whole == Point::ZERO {
                waiting = true;
                if let Some(session) = &mut self.drags.session {
                    session.rest = by;
                }
                break;
            }
            if Self::scroll_for_drag(element_tree, id, GesturePhase::Moved, whole) {
                let session = self.drags.session.as_mut().expect("nothing ended it");
                session.rest = Point::new(by.x - whole.x, by.y - whole.y);
                let before = session.scrolling.replace(id).filter(|before| *before != id);
                if let Some(before) = before {
                    Self::scroll_for_drag(element_tree, before, GesturePhase::Ended, Point::ZERO);
                }
                self.retarget_drag(element_tree);
                return true;
            }
        }
        if !waiting {
            // Everything is at its end.
            self.stop_drag_scrolling(element_tree);
        }
        advanced
    }
}
