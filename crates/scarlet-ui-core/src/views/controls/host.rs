//! Controls whose content the application describes. The host takes the input
//! for the content, and what differs between such controls is a [`Behaviour`].

use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
};
use crate::element::{Element, ElementRenderObject, LayoutConstraints};
use crate::event::{
    Event, GestureInput, GesturePhase, GestureSpec, KeyCode, KeyEvent, KeyModifiers, MouseButton,
    MouseEvent, Phase, TouchDragAxis, TouchGesture, TouchPhase,
};
use crate::geometry::{Point, Size};
use crate::views::press::PressSources;
use alloc::boxed::Box;
use core::any::Any;
use core::time::Duration;

/// What the user is doing with a control.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct HostState {
    pub hovered: bool,
    /// Held down by the pointer or a key, and only if that activates it.
    pub pressed: bool,
    pub focused: bool,
    /// Whether the focus has to be seen, because it came from the keyboard.
    pub focus_ring: bool,
    pub enabled: bool,
}

/// What differs between controls with their own content.
pub(crate) trait Behaviour: 'static {
    fn gestures(&self) -> &[GestureSpec] {
        &[]
    }

    fn gesture(&mut self, _gesture: &GestureInput) -> bool {
        false
    }

    /// Whether a click, a tap, Return and Space mean something. If not, the
    /// keys go to [`Self::key`] like all others.
    fn activates(&self) -> bool {
        false
    }

    /// Whether Return and Space act when they go down, as for a toggle, and not
    /// when they come up, as for a button.
    fn activates_on_key_down(&self) -> bool {
        false
    }

    /// A click, a tap, Return or Space. Returns whether it was used.
    fn activate(&mut self) -> bool {
        false
    }

    /// Take a key while this has the focus.
    fn key(&mut self, _event: &KeyEvent) -> bool {
        false
    }

    /// The host adds that it takes the focus and whether it is disabled.
    fn accessibility(&self) -> AccessibilityProperties;

    fn act(&mut self, action: &AccessibilityAction) -> bool;

    /// See [`ElementRenderObject::press_repeat`].
    fn press_repeat(&self) -> Option<(Duration, Duration)> {
        None
    }

    fn repeat(&self) -> bool {
        false
    }

    /// The control was disabled or removed, in the middle of an update.
    /// Callbacks of the application have to wait until that is over.
    fn interrupted(&mut self) {}

    /// Whether a point belongs to the control.
    fn contains(&self, _point: Point, _size: Size) -> bool {
        true
    }
}

pub(crate) struct HostRenderObject<B> {
    pub behaviour: B,
    state: HostState,
    held: PressSources,
    held_key: Option<KeyCode>,
    size: Size,
    /// The content does not show the present state yet.
    is_behind: bool,
}

impl<B: Behaviour> HostRenderObject<B> {
    pub fn new(behaviour: B, enabled: bool) -> Self {
        Self {
            behaviour,
            state: HostState {
                enabled,
                ..HostState::default()
            },
            held: PressSources::default(),
            held_key: None,
            size: Size::ZERO,
            is_behind: false,
        }
    }

    pub fn state(&self) -> &HostState {
        &self.state
    }

    /// Follow a new description. The content is described anew after this.
    /// Returns whether it was enabled or disabled.
    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        let changed = self.state.enabled != enabled;
        if self.state.enabled && !enabled {
            self.held = PressSources::default();
            self.held_key = None;
            self.state = HostState::default();
            self.behaviour.interrupted();
        }
        self.state.enabled = enabled;
        self.is_behind = false;
        changed
    }

    fn change(&mut self, change: impl FnOnce(&mut HostState)) {
        let before = self.state;
        change(&mut self.state);
        self.is_behind |= self.state != before;
    }

    fn show_press(&mut self) {
        let pressed = self.held.is_pressed()
            || (self.held_key.is_some() && !self.behaviour.activates_on_key_down());
        self.change(|state| state.pressed = pressed);
    }

    fn activate(&mut self) -> bool {
        // It may show something that is no state.
        self.is_behind = true;
        self.behaviour.activate()
    }

    fn takes_drags(&self) -> bool {
        (self.gestures().iter()).any(|spec| matches!(spec, GestureSpec::Drag(_)))
    }

    /// The content is what the pointer meets, so the events come from there.
    fn mouse(&mut self, event: &MouseEvent) -> bool {
        match event {
            MouseEvent::Entered { .. } => {
                self.change(|state| state.hovered = true);
                false
            }
            MouseEvent::Moved { x, y } => {
                // It also comes from outside while the pointer is held.
                let at = Point::new(*x, *y);
                if self.hit_test(at) && self.accepts_point(at) {
                    self.change(|state| state.hovered = true);
                }
                false
            }
            MouseEvent::Exited { .. } => {
                self.change(|state| state.hovered = false);
                self.held.set_mouse(false);
                self.show_press();
                false
            }
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                ..
            } => {
                if !self.behaviour.activates() {
                    return self.takes_drags();
                }
                self.held.set_mouse(true);
                self.show_press();
                true
            }
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => self.release_mouse(),
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                ..
            } => self.release_mouse() && self.activate(),
            _ => false,
        }
    }

    /// Returns whether the mouse held it down.
    fn release_mouse(&mut self) -> bool {
        let pressed = self.held.is_mouse_pressed();
        self.held.set_mouse(false);
        self.show_press();
        pressed
    }

    fn touch(&mut self, id: u64, pressed: bool) -> bool {
        if self.behaviour.activates() {
            self.held.set_touch(id, pressed);
            self.show_press();
        }
        self.behaviour.activates()
    }

    fn tap(&mut self, at: Point) -> bool {
        if !self.hit_test(at) {
            return false;
        }
        if self.behaviour.activates() {
            return self.activate();
        }
        // It comes as a gesture as well, and nothing around it is tapped.
        (self.gestures().iter()).any(|spec| matches!(spec, GestureSpec::Tap { .. }))
    }

    fn keyboard(&mut self, event: &KeyEvent) -> bool {
        if !self.behaviour.activates() {
            return self.behaviour.key(event);
        }
        let plain =
            |modifiers: &KeyModifiers| !modifiers.control && !modifiers.alt && !modifiers.super_key;
        match event {
            KeyEvent::Pressed {
                keycode: key @ (KeyCode::Enter | KeyCode::Space),
                modifiers,
            } if plain(modifiers) => {
                if self.held_key.is_none() {
                    self.held_key = Some(*key);
                    self.show_press();
                    if self.behaviour.activates_on_key_down() {
                        self.activate();
                    }
                }
                true
            }
            KeyEvent::Released {
                keycode: key @ (KeyCode::Enter | KeyCode::Space),
                ..
            } => {
                if self.held_key == Some(*key) {
                    self.held_key = None;
                    self.show_press();
                    if !self.behaviour.activates_on_key_down() {
                        self.activate();
                    }
                }
                true
            }
            KeyEvent::Char {
                c: ' ' | '\r' | '\n',
            } => true,
            _ => self.behaviour.key(event),
        }
    }
}

impl<B: Behaviour> ElementRenderObject for HostRenderObject<B> {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn owns_view_state(&self) -> bool {
        true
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
        match children.first_mut() {
            Some(child) => {
                self.size = child.layout(constraints);
                child.set_position(Point::ZERO);
                self.size
            }
            None => self.layout(constraints),
        }
    }

    fn size(&self) -> Size {
        self.size
    }

    fn accepts_point(&self, point: Point) -> bool {
        self.behaviour.contains(point, self.size)
    }

    fn accepts_focus(&self) -> bool {
        self.state.enabled
    }

    fn has_focus(&self) -> bool {
        self.state.focused
    }

    fn focus_changed(&mut self, focused: bool, visible: bool) -> bool {
        let focused = focused && self.state.enabled;
        if !focused {
            self.held_key = None;
            // Like the standard button. A switch keeps a press of the pointer,
            // and both keep that of a finger.
            if self.behaviour.activates() && !self.behaviour.activates_on_key_down() {
                self.held.set_mouse(false);
            }
            self.show_press();
        }
        self.change(|state| {
            state.focused = focused;
            state.focus_ring = focused && visible;
        });
        // The content shows it.
        false
    }

    fn takes_rebuild(&mut self) -> bool {
        core::mem::take(&mut self.is_behind)
    }

    fn gestures(&self) -> &[GestureSpec] {
        if self.state.enabled {
            self.behaviour.gestures()
        } else {
            &[]
        }
    }

    fn handle_gesture(&mut self, gesture: &GestureInput) -> bool {
        if !self.state.enabled {
            return false;
        }
        // What moves is a state of the application, or shown at the end.
        self.is_behind |=
            !matches!(gesture, GestureInput::Drag(drag) if drag.phase == GesturePhase::Moved);
        self.behaviour.gesture(gesture)
    }

    fn touch_drag_axis(&self, _local_point: Point) -> Option<TouchDragAxis> {
        self.gestures().iter().find_map(|spec| match spec {
            GestureSpec::Drag(drag) => Some(drag.touch_axis()),
            _ => None,
        })
    }

    fn keeps_touch_press_within_bounds(&self) -> bool {
        // As the standard button, but not the standard toggle.
        self.state.enabled
            && self.behaviour.activates()
            && !self.behaviour.activates_on_key_down()
            && self.behaviour.press_repeat().is_none()
    }

    fn press_repeat(&self) -> Option<(Duration, Duration)> {
        (self.behaviour.press_repeat()).filter(|_| self.state.enabled)
    }

    fn repeat_press(&self) -> bool {
        self.state.enabled && self.behaviour.repeat()
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !self.state.enabled || phase == Phase::Capture {
            return false;
        }
        match event {
            Event::Mouse(event) => self.mouse(event),
            Event::Touch(change) => match change.phase {
                TouchPhase::Down => self.touch(change.id, true),
                TouchPhase::Up | TouchPhase::Cancel => self.touch(change.id, false),
                TouchPhase::Move => false,
            },
            Event::TouchGesture(TouchGesture::CancelPress { id }) => {
                self.touch(*id, false);
                false
            }
            Event::TouchGesture(TouchGesture::Tap { x, y, .. }) => self.tap(Point::new(*x, *y)),
            Event::Keyboard(event) if phase == Phase::Target => self.keyboard(event),
            _ => false,
        }
    }

    fn event_needs_update(&self) -> bool {
        false
    }

    fn speaks_for_content(&self) -> bool {
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let mut properties = self.behaviour.accessibility();
        properties.disabled = !self.state.enabled;
        properties.actions = properties.actions.union(AccessibilityActions::FOCUS);
        Some(properties.into())
    }

    fn perform_accessibility_action(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        self.state.enabled && self.behaviour.act(action)
    }

    fn unmounted(&mut self) {
        self.behaviour.interrupted();
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
