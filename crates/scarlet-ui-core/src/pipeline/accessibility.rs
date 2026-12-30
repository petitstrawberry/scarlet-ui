//! Accessibility trees and actions of a window.

use super::RenderingPipeline;
use crate::accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityActions, AccessibilityId,
    AccessibilityProperties, AccessibilityRole, AccessibilityTree, Collected, Collector,
};
use crate::element::{ElementId, Space};
use crate::event::Event;
use crate::geometry::{Point, Rect};
use alloc::string::String;
use alloc::vec::Vec;

impl RenderingPipeline {
    /// Describe the window's current content to assistive technology.
    ///
    /// The tree is collected anew on every call, from the last layout.
    pub fn accessibility_tree(&self) -> AccessibilityTree {
        let (window, focus) = self.collect_accessibility();
        AccessibilityTree::flatten(window, focus)
    }

    pub(super) fn collect_accessibility(&self) -> (Collected, AccessibilityId) {
        let root = self.element_tree.root();
        let title = root
            .and_then(crate::application::find_window_info)
            .map_or_else(String::new, |info| info.title);
        let Some(popup) = &self.context_menu else {
            return Collector::window(root, self.window_size, title);
        };
        // An open popup takes all input, so nothing else can be reached.
        let (mut window, _) = Collector::window(None, self.window_size, title);
        let (bounds, items) = popup.accessibility();
        let node = |part: u32, bounds: Rect, properties: AccessibilityProperties| {
            let mut node = Collected::new(ElementId::new(0), part, bounds, properties);
            node.id = AccessibilityId::popup(part);
            node
        };
        let mut menu = node(
            0,
            bounds,
            AccessibilityProperties::new(AccessibilityRole::Menu),
        );
        menu.children = items
            .into_iter()
            .map(|item| node(item.part, item.bounds, item.properties))
            .collect();
        window.children.push(menu);
        let focus = popup.highlighted().map_or(0, |index| index as u32 + 1);
        (window, AccessibilityId::popup(focus))
    }

    /// Carry out an action from assistive technology.
    ///
    /// Requests for nodes that are gone or disabled, or that do not offer the
    /// action, are ignored. Returns whether anything was done.
    pub fn perform_accessibility_action(&mut self, request: &AccessibilityActionRequest) -> bool {
        let action = &request.action;
        let (window, _) = self.collect_accessibility();
        let Some(node) = window.find(request.target) else {
            return false;
        };
        if node.properties.disabled || !node.properties.actions.contains(action.required()) {
            return false;
        }
        if let Some(part) = request.target.popup_part() {
            return self.choose_popup_item(part, action);
        }
        let performers = node.performers;
        let bounds = node.bounds;
        drop(window);

        let (source, part) = performers.source;
        let done = match action {
            AccessibilityAction::ScrollIntoView => self.reveal(source, bounds),
            AccessibilityAction::Focus => {
                let focused = self
                    .event_dispatcher
                    .focus_nearest(&mut self.element_tree, source);
                self.reveal(source, bounds);
                focused
            }
            AccessibilityAction::ShowMenu => {
                let menu = performers
                    .menu
                    .and_then(|id| self.element_tree.find_element(id))
                    .and_then(|element| {
                        let menu = element.render_object()?.context_menu()?;
                        Some((menu, element.environment().cloned().unwrap_or_default()))
                    });
                let Some((menu, environment)) = menu else {
                    return false;
                };
                self.open_context_menu_in(
                    menu,
                    Point::new(
                        bounds.origin.x + bounds.size.width / 2.0,
                        bounds.origin.y + bounds.size.height / 2.0,
                    ),
                    environment,
                );
                true
            }
            AccessibilityAction::Activate if performers.activate.is_some() => {
                self.perform_on(performers.activate.unwrap_or(source), 0, action)
            }
            AccessibilityAction::Increment | AccessibilityAction::Decrement
                if performers.adjust.is_some() =>
            {
                self.perform_on(performers.adjust.unwrap_or(source), 0, action)
            }
            _ => {
                // Using a control focuses it, and text is only edited there.
                let scrolls = action.required() == AccessibilityActions::SCROLL;
                if !scrolls
                    && self
                        .element_tree
                        .find_element(source)
                        .is_some_and(|element| {
                            element.accepts_keyboard_focus() && !element.wants_keyboard_focus()
                        })
                {
                    self.event_dispatcher
                        .focus_nearest(&mut self.element_tree, source);
                }
                self.perform_on(source, part, action)
            }
        };
        self.select_popup_input_synced = false;
        done
    }

    fn choose_popup_item(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        if *action != AccessibilityAction::Activate || part == 0 {
            return false;
        }
        // Closed first: the item may open another popup.
        let Some(mut popup) = self.context_menu.take() else {
            return false;
        };
        let chosen = popup.choose(part as usize - 1);
        if chosen {
            popup.close();
            self.leaving_context_menu = popup.is_visible().then_some(popup);
        } else {
            self.context_menu = Some(popup);
        }
        self.request_redraw();
        chosen
    }

    pub(super) fn perform_on(
        &mut self,
        id: ElementId,
        part: u32,
        action: &AccessibilityAction,
    ) -> bool {
        let Some(element) = self.element_tree.find_element_mut(id) else {
            return false;
        };
        let done = element.perform_accessibility_action(part, action);
        if let Some(action) = element.take_window_action() {
            self.event_dispatcher.emit(Event::Window(action));
        }
        done
    }

    /// Scroll the ancestors of an element, innermost first, until `bounds` is
    /// in view. Returns whether anything moved.
    pub(super) fn reveal(&mut self, id: ElementId, mut bounds: Rect) -> bool {
        let Some(path) = self.element_tree.find_path_ids(id) else {
            return false;
        };
        let mut scrollers = Vec::new();
        let mut around = Space::WINDOW;
        for (ancestor, inside) in path.iter().zip(path.iter().skip(1)) {
            let Some(element) = self.element_tree.find_element(*ancestor) else {
                return false;
            };
            let space = around.enter(element);
            if let Some(scroll) = element
                .accessibility()
                .and_then(|info| info.properties.scroll)
            {
                let covered = element
                    .render_object()
                    .filter(|_| (element.children().first()).is_some_and(|it| it.id() == *inside))
                    .map_or(0.0, |object| object.covered_top());
                let size = element.bounds().size;
                scrollers.push((*ancestor, space, size, covered, scroll.offset));
            }
            around = space.children_of(element);
        }
        let mut moved = false;
        for (scroller, space, viewport, covered, offset) in scrollers.into_iter().rev() {
            let target = space.local_rect(bounds);
            // Prefer the start of something larger than the viewport.
            let distance = |start: f32, end: f32, length: f32| {
                if start <= 0.0 && end >= length {
                    // It fills the viewport already.
                    0.0
                } else if start < 0.0 || end - start > length {
                    start
                } else {
                    (end - length).max(0.0)
                }
            };
            let wanted = Point::new(
                offset.x + distance(target.left(), target.right(), viewport.width),
                offset.y
                    + distance(
                        target.top() - covered,
                        target.bottom() - covered,
                        viewport.height - covered,
                    ),
            );
            // Others can only show what this one does.
            let shown = |bounds: Rect| {
                let window = space.to_window(Rect::new(space.origin, viewport));
                if !bounds.overlaps(&window) {
                    return bounds;
                }
                let left = bounds.left().max(window.left());
                let top = bounds.top().max(window.top());
                Rect::from_xywh(
                    left,
                    top,
                    bounds.right().min(window.right()) - left,
                    bounds.bottom().min(window.bottom()) - top,
                )
            };
            if !self.perform_on(scroller, 0, &AccessibilityAction::ScrollTo(wanted)) {
                bounds = shown(bounds);
                continue;
            }
            moved = true;
            let reached = self
                .element_tree
                .find_element(scroller)
                .and_then(|element| element.accessibility())
                .and_then(|info| info.properties.scroll)
                .map_or(offset, |scroll| scroll.offset);
            bounds = shown(space.to_window(Rect::new(
                Point::new(
                    space.origin.x + target.left() - (reached.x - offset.x),
                    space.origin.y + target.top() - (reached.y - offset.y),
                ),
                target.size,
            )));
        }
        moved
    }
}
