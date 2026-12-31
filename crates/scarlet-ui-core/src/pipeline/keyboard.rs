//! What a window does with keys besides handing them to the focused view.

use super::RenderingPipeline;
use crate::accessibility::{AccessibilityAction, AccessibilityActions, Collected};
use crate::element::{Element, ElementId, Space};
use crate::event::{Event, FocusEvent, KeyEvent, shortcut_is_registered};
use crate::geometry::{Point, Rect, Size};
use crate::views::modifiers::for_each_shortcut;
use alloc::rc::Rc;
use alloc::vec::Vec;

/// Room to leave around a control that Tab brings into view.
const REVEAL_MARGIN: f32 = 8.0;

enum Target {
    Action(Rc<dyn Fn()>),
    /// The element with the control, and those inside.
    Control(Vec<ElementId>),
}

impl RenderingPipeline {
    /// Remember which key is down. Returns whether `event` only repeats it.
    pub(super) fn track_held_key(&mut self, event: &Event) -> bool {
        match event {
            Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }) => {
                // Releases of keys are not reported while Command is held.
                self.held_key.replace(*keycode) == Some(*keycode) && !modifiers.super_key
            }
            Event::Keyboard(KeyEvent::Released { .. }) | Event::Focus(FocusEvent::Lost) => {
                self.held_key = None;
                false
            }
            _ => false,
        }
    }

    /// Use the first enabled view that has a shortcut for a key press which
    /// the focused view and those around it did not want.
    pub(super) fn use_shortcut(&mut self, event: &Event) -> bool {
        let Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }) = event else {
            return false;
        };
        if self.context_menu.is_some() || !shortcut_is_registered(*keycode, *modifiers, false) {
            return false;
        }
        let mut targets = Vec::new();
        if let Some(root) = self.element_tree.root() {
            let editing = self.focused_text_input_state().is_some();
            for_each_shortcut(
                root,
                *keycode,
                *modifiers,
                editing,
                &mut |element, object| {
                    targets.push(match object.action() {
                        Some(action) => Target::Action(action.clone()),
                        None => {
                            let mut ids = Vec::new();
                            collect_ids(element, &mut ids);
                            Target::Control(ids)
                        }
                    });
                },
            );
        }
        let mut window = None;
        for target in targets {
            match target {
                Target::Action(action) => {
                    action();
                    return true;
                }
                Target::Control(ids) => {
                    let window = window.get_or_insert_with(|| self.collect_accessibility().0);
                    let Some((id, part, actions)) = find_control(window, &ids) else {
                        continue;
                    };
                    let activates = actions.contains(AccessibilityActions::ACTIVATE);
                    // What opens goes on with the keyboard.
                    if !activates || actions.contains(AccessibilityActions::EXPAND) {
                        self.event_dispatcher
                            .focus_nearest(&mut self.element_tree, id);
                        self.reveal_control(id);
                    }
                    if activates {
                        self.perform_on(id, part, &AccessibilityAction::Activate);
                    }
                    return true;
                }
            }
        }
        false
    }

    /// Whether the application has moved the focus since the last call.
    pub(crate) fn take_requested_focus(&mut self) -> bool {
        self.event_dispatcher.take_requested_focus().is_some()
    }

    /// Scroll to the control that Tab or the application has moved the focus to.
    pub(crate) fn reveal_tab_stop(&mut self) {
        if let Some(id) = self.event_dispatcher.take_tab_stop() {
            self.reveal_control(id);
        }
    }

    fn reveal_control(&mut self, id: ElementId) {
        let Some(path) = self.element_tree.find_path_ids(id) else {
            return;
        };
        let mut around = Space::WINDOW;
        let mut bounds = None;
        for id in path {
            let Some(element) = self.element_tree.find_element(id) else {
                return;
            };
            let space = around.enter(element);
            let size = element.bounds().size;
            bounds = Some(space.to_window(Rect::new(
                Point::new(
                    space.origin.x - REVEAL_MARGIN,
                    space.origin.y - REVEAL_MARGIN,
                ),
                Size::new(
                    size.width + 2.0 * REVEAL_MARGIN,
                    size.height + 2.0 * REVEAL_MARGIN,
                ),
            )));
            around = space.children_of(element);
        }
        if let Some(bounds) = bounds {
            self.reveal(id, bounds);
        }
    }
}

fn collect_ids(element: &dyn Element, ids: &mut Vec<ElementId>) {
    ids.push(element.id());
    for child in element.children() {
        collect_ids(child.as_ref(), ids);
    }
}

/// The first enabled control among `ids`, and what it can do.
fn find_control(
    node: &Collected,
    ids: &[ElementId],
) -> Option<(ElementId, u32, AccessibilityActions)> {
    let properties = &node.properties;
    let actions = properties.actions;
    if !properties.disabled
        && (actions.contains(AccessibilityActions::ACTIVATE)
            || actions.contains(AccessibilityActions::FOCUS))
    {
        let (id, part) = match node.performers.activate {
            Some(id) => (id, 0),
            None => node.performers.source,
        };
        if ids.contains(&id) {
            return Some((id, part, actions));
        }
    }
    node.children
        .iter()
        .find_map(|child| find_control(child, ids))
}

#[cfg(test)]
#[path = "keyboard_tests.rs"]
mod tests;
