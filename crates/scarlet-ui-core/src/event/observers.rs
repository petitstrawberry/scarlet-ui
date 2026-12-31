//! The views that watch the pointer above them, or the modifier keys while the
//! focus is in them.
//!
//! They take no part in any event. The pipeline looks here once after each event
//! and once after each layout. What was told last is kept, so nothing is told
//! twice, and the views are looked for only where something is different.

use super::EventDispatcher;
use crate::element::{ElementId, ElementTree, Space};
use crate::environment::Values;
use crate::event::{Event, FocusEvent, KeyEvent, KeyModifiers, MouseEvent};
use crate::geometry::Point;
use crate::pipeline::InputObservers;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

/// What [`on_pointer_hover`](crate::ViewExt::on_pointer_hover) tells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoverPhase {
    /// The pointer is over the view. This is how it is now.
    Active(PointerHover),
    /// The pointer is not over the view any more.
    Ended,
}

/// The pointer over a view.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PointerHover {
    /// Where the pointer is, in the view's own coordinates.
    pub position: Point,
    /// The modifier keys that are held.
    pub modifiers: KeyModifiers,
}

/// The action of a view. A new description of the view replaces it, also for
/// whoever is to be told later.
#[doc(hidden)]
pub struct ObserverAction<T>(RefCell<Rc<dyn Fn(T)>>);

impl<T> ObserverAction<T> {
    pub(crate) fn new(action: Rc<dyn Fn(T)>) -> Rc<Self> {
        Rc::new(Self(RefCell::new(action)))
    }

    pub(crate) fn replace(&self, action: &Rc<dyn Fn(T)>) {
        *self.0.borrow_mut() = action.clone();
    }
}

/// What a view watches, with its action.
#[doc(hidden)]
#[derive(Clone)]
pub enum InputObserver {
    Hover(Rc<ObserverAction<HoverPhase>>),
    Modifiers(Rc<ObserverAction<KeyModifiers>>),
}

impl InputObserver {
    fn hover(&self) -> Option<&Rc<ObserverAction<HoverPhase>>> {
        match self {
            Self::Hover(action) => Some(action),
            Self::Modifiers(_) => None,
        }
    }

    fn modifiers(&self) -> Option<&Rc<ObserverAction<KeyModifiers>>> {
        match self {
            Self::Modifiers(action) => Some(action),
            Self::Hover(_) => None,
        }
    }
}

/// A view that was told something other than that it is over.
struct Told<T> {
    id: ElementId,
    action: Rc<ObserverAction<T>>,
    environment: Values,
    /// The pointer in the view's own coordinates.
    at: Point,
}

impl<T> Told<T> {
    fn tell(&self, value: T) {
        let action = self.action.0.borrow().clone();
        let _scope = self.environment.enter_for_motion();
        action(value);
    }

    fn find(list: &[Self], id: ElementId) -> Option<&Self> {
        list.iter().find(|told| told.id == id)
    }
}

#[derive(Default)]
pub(super) struct Observers {
    /// How many there are.
    total: InputObservers,
    /// Where the mouse is, as long as it is in the window.
    pointer: Option<Point>,
    /// Those that are held. Known also while a menu gets the keys.
    modifiers: KeyModifiers,
    /// Whether a menu has the pointer.
    covered: bool,
    /// Whether the views below the pointer were found for the present event.
    pub found: bool,
    /// Whether [`Self::path`] is not where the pointer is now.
    stale: bool,
    /// What the pointer is over, from the root.
    path: Vec<ElementId>,
    hovered: Vec<Told<HoverPhase>>,
    /// Where the pointer was, and what was held, when these were told.
    hover_told: (Option<Point>, KeyModifiers),
    spare_hovered: Vec<Told<HoverPhase>>,
    /// The path to the focus and those in it that know of a held key.
    focus_path: Vec<ElementId>,
    focused: Vec<Told<KeyModifiers>>,
    modifiers_told: KeyModifiers,
}

/// Those that watch something along a path, from the root.
fn watching<T>(
    tree: &ElementTree,
    path: &[ElementId],
    pointer: Point,
    watches: fn(&InputObserver) -> Option<&Rc<ObserverAction<T>>>,
    out: &mut Vec<Told<T>>,
) {
    let mut element = tree.root();
    let mut around = Space::WINDOW;
    for (depth, id) in path.iter().enumerate() {
        let Some(current) = element.filter(|element| element.id() == *id) else {
            break;
        };
        let space = around.enter(current);
        let observer = (current.render_object()).and_then(|object| object.input_observer());
        if let Some(action) = observer.and_then(watches) {
            let (x, y) = EventDispatcher::localize_point(pointer.x, pointer.y, space);
            out.push(Told {
                id: *id,
                action: action.clone(),
                environment: current.environment().cloned().unwrap_or_default(),
                at: Point::new(x, y),
            });
        }
        around = space.children_of(current);
        element = path.get(depth + 1).and_then(|next| {
            let mut children = current.children().iter();
            children
                .find(|child| child.id() == *next)
                .map(|child| child.as_ref())
        });
    }
}

impl EventDispatcher {
    /// Tell what is different after an event, which something else may have used
    /// up. `covered` tells whether a menu has the pointer.
    pub(crate) fn observe_event(&mut self, tree: &ElementTree, event: &Event, covered: bool) {
        let observers = &mut self.observers;
        match event {
            Event::Mouse(MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y }) => {
                observers.pointer = Some(Point::new(*x, *y));
            }
            Event::Mouse(MouseEvent::Exited { .. }) => observers.pointer = None,
            Event::ModifiersChanged(modifiers)
            | Event::Keyboard(
                KeyEvent::Pressed { modifiers, .. } | KeyEvent::Released { modifiers, .. },
            ) => observers.modifiers = *modifiers,
            Event::Focus(FocusEvent::Lost) => observers.modifiers = KeyModifiers::empty(),
            _ => {}
        }
        let found = core::mem::take(&mut observers.found);
        observers.covered = covered;
        self.tell_observers(tree, found, false);
    }

    /// Files from another application are over the window, or were. Where the
    /// pointer is, is known again when it moves.
    pub(crate) fn observe_file_drag(&mut self, tree: &ElementTree) {
        self.observers.pointer = None;
        self.tell_observers(tree, false, false);
    }

    /// Tell what is different after a layout. `total` tells how many there are
    /// now, and `moved` whether anything can have another place.
    pub(crate) fn observe_layout(
        &mut self,
        tree: &ElementTree,
        total: InputObservers,
        moved: bool,
        covered: bool,
    ) {
        let observers = &mut self.observers;
        observers.total = total;
        observers.found = false;
        observers.covered = covered;
        self.tell_observers(tree, false, moved);
    }

    fn tell_observers(&mut self, tree: &ElementTree, found: bool, moved: bool) {
        if self.observers.total.hover != 0 || !self.observers.hovered.is_empty() {
            self.tell_hover(tree, found, moved);
        } else {
            self.observers.stale = true;
        }
        if self.observers.total.modifiers != 0 || !self.observers.focused.is_empty() {
            self.tell_modifiers(tree);
        }
    }

    fn tell_hover(&mut self, tree: &ElementTree, found: bool, moved: bool) {
        let covered = self.observers.covered || self.drag_has_pointer();
        let pointer = self.observers.pointer.filter(|_| !covered);
        let mut path = core::mem::take(&mut self.observers.path);
        let mut changed = moved;
        match pointer {
            None => {
                path.clear();
                self.observers.stale = true;
            }
            // The views below keep the hover that they had at its start, as they
            // do for `on_hover`.
            Some(_) if self.gesture_has_mouse() => self.observers.stale = true,
            Some(_) if found => {
                if path != self.hovered_path {
                    path.clear();
                    path.extend_from_slice(&self.hovered_path);
                    changed = true;
                }
                self.observers.stale = false;
            }
            Some(at) if moved || self.observers.stale => {
                if !self.hit_test_with_path_ids_into(tree, at, &mut path) {
                    path.clear();
                }
                self.observers.stale = false;
                changed = true;
            }
            Some(_) => {}
        }
        let observers = &mut self.observers;
        observers.path = path;
        let modifiers = observers.modifiers;
        let before = core::mem::replace(&mut observers.hover_told, (pointer, modifiers));
        if !changed && before == (pointer, modifiers) {
            return;
        }
        let mut now = core::mem::take(&mut observers.spare_hovered);
        let at = pointer.unwrap_or(Point::ZERO);
        watching(tree, &observers.path, at, InputObserver::hover, &mut now);
        let mut old = core::mem::replace(&mut observers.hovered, now);
        // The innermost comes first, as with the events.
        for told in old.iter().rev() {
            if Told::find(&observers.hovered, told.id).is_none() {
                told.tell(HoverPhase::Ended);
            }
        }
        for told in observers.hovered.iter().rev() {
            let same = before.1 == modifiers
                && Told::find(&old, told.id).is_some_and(|old| old.at == told.at);
            if !same {
                told.tell(HoverPhase::Active(PointerHover {
                    position: told.at,
                    modifiers,
                }));
            }
        }
        old.clear();
        observers.spare_hovered = old;
    }

    fn tell_modifiers(&mut self, tree: &ElementTree) {
        let observers = &mut self.observers;
        let modifiers = match self.focused_id {
            Some(_) => observers.modifiers,
            None => KeyModifiers::empty(),
        };
        let none = modifiers == KeyModifiers::empty();
        let before = core::mem::replace(&mut observers.modifiers_told, modifiers);
        if before == modifiers && (none || observers.focus_path == self.focused_path) {
            return;
        }
        // While nothing is held, everybody knows.
        let mut now = Vec::new();
        observers.focus_path.clear();
        if !none {
            observers.focus_path.extend_from_slice(&self.focused_path);
            let path = &observers.focus_path;
            watching(tree, path, Point::ZERO, InputObserver::modifiers, &mut now);
        }
        let old = core::mem::replace(&mut observers.focused, now);
        for told in old.iter().rev() {
            if Told::find(&observers.focused, told.id).is_none() {
                told.tell(KeyModifiers::empty());
            }
        }
        for told in observers.focused.iter().rev() {
            if before != modifiers || Told::find(&old, told.id).is_none() {
                told.tell(modifiers);
            }
        }
    }
}
