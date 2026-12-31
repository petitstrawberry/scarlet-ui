//! The views that report the keyboard focus inside them, and move it.
//!
//! [`focused`](crate::ViewExt::focused) makes such a view, called a mark here.
//! Its value is written where the focus moves, before the handlers of the event
//! run, so what these ask for counts as newer. What the application asks for is
//! done when a frame, a key or the end of a touch looks at the focus.

use super::EventDispatcher;
use crate::element::{ElementId, ElementTree};
use crate::event::{Event, FocusEvent, Phase};
use crate::state::Binding;
use crate::views::modifiers::FocusedRenderObject;
use alloc::vec::Vec;

type Mark = (ElementId, Binding<bool>);

pub(super) struct Marks {
    /// How many there are. Not known before the first frame.
    pub total: usize,
    /// Those that the focus is in, outermost first.
    held: Vec<Mark>,
    /// Those that asked for the focus and could not get it, although no modal
    /// covers them.
    waiting: Vec<ElementId>,
    /// Those whose request was dealt with since the last frame.
    settled: Vec<ElementId>,
    /// The control that the application moved the focus to since the platform
    /// last asked.
    requested: Option<ElementId>,
    #[cfg(test)]
    pub walks: usize,
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            total: usize::MAX,
            held: Vec::new(),
            waiting: Vec::new(),
            settled: Vec::new(),
            requested: None,
            #[cfg(test)]
            walks: 0,
        }
    }
}

fn mark_of(tree: &ElementTree, id: ElementId) -> Option<&FocusedRenderObject> {
    FocusedRenderObject::of(tree.find_element(id)?)
}

fn has(marks: &[Mark], id: ElementId) -> bool {
    marks.iter().any(|(mark, _)| *mark == id)
}

impl EventDispatcher {
    /// Move the focus to what was asked for last, and drop it from `claims` if it
    /// was only to be given up. Returns whether it has a new place.
    pub(super) fn answer_requests(
        &mut self,
        tree: &mut ElementTree,
        claims: &mut Vec<ElementId>,
    ) -> bool {
        let granted = self.grant_request(tree, true);
        if !granted {
            self.give_up_request(tree, claims);
        }
        granted
    }

    /// A touch has ended, and a browser opens its keyboard only now. Nothing is
    /// taken away here: the next frame may bring the control that was asked for.
    pub(super) fn grant_within_touch(&mut self, tree: &mut ElementTree) {
        if self.marks.total != 0 {
            self.grant_request(tree, false);
        }
    }

    /// `in_frame` tells whether what cannot be granted has to wait from now on.
    fn grant_request(&mut self, tree: &mut ElementTree, in_frame: bool) -> bool {
        #[cfg(test)]
        {
            self.marks.walks += 1;
        }
        let requests = tree.focus_requests();
        if requests.is_empty() {
            if in_frame {
                self.marks.waiting.clear();
            }
            return false;
        }
        // Who asks for a panel in which something has the focus has it already.
        let current = self
            .focused_id
            .filter(|id| {
                tree.find_element(*id)
                    .is_some_and(|element| element.accepts_keyboard_focus())
            })
            .and_then(|id| Some((id, tree.find_path_ids(id)?)));
        let target = requests
            .iter()
            .rev()
            .filter(|request| request.wanted)
            .find_map(|request| match &current {
                Some((id, path)) if path.contains(&request.id) => Some(*id),
                _ => request.target,
            });
        let path = target.and_then(|target| tree.find_path_ids(target));
        let granted = match (target, path) {
            (Some(target), Some(path)) => {
                if self.focused_id != Some(target) && !self.modifiers.super_key {
                    // Return that is still held is meant for the control before.
                    // With Command, its release may not be reported.
                    self.ignored_choice = self.held_choice;
                }
                self.set_focused_element(tree, target, &path);
                self.tab_stop = Some(target);
                self.marks.requested = Some(target);
                self.report_focus(tree, false);
                true
            }
            _ => false,
        };
        if !granted && !in_frame {
            return false;
        }
        if in_frame {
            self.marks.waiting.clear();
        }
        for request in requests {
            let is_held = has(&self.marks.held, request.id);
            if request.wanted && !is_held {
                if request.target.is_none() {
                    if in_frame {
                        self.marks.waiting.push(request.id);
                    }
                    continue;
                }
                // Another one was asked for as well, and got it.
                if request.binding.get() {
                    request.binding.set(false);
                    // By mistake, two controls can use the same value.
                    for (_, focused) in &self.marks.held {
                        if !focused.get() {
                            focused.set(true);
                        }
                    }
                }
            }
            if request.wanted || !is_held {
                self.settle_mark(tree, request.id);
            }
        }
        granted
    }

    /// Give the focus up if a view that it is in was asked to.
    fn give_up_request(&mut self, tree: &mut ElementTree, claims: &mut Vec<ElementId>) {
        let Some(target) = self.focused_id else {
            return;
        };
        let given_up = self.focused_path.iter().position(|id| {
            mark_of(tree, *id).is_some_and(|object| object.request() == Some(false))
        });
        let Some(depth) = given_up else {
            return;
        };
        if let Some(element) = tree.find_event_target(target) {
            element.handle_event(&Event::Focus(FocusEvent::Lost), Phase::Target);
        }
        claims.retain(|id| *id != target);
        self.focused_id = None;
        // It goes to what is around this view, not back into it.
        self.focused_path.truncate(depth + 1);
    }

    /// Tell the views around the focus that they have it, and others that they
    /// lost it. Called where the focus has moved, or may have. `by_person` tells
    /// that it is where someone wants it, whatever was asked for before.
    pub(crate) fn report_focus(&mut self, tree: &mut ElementTree, by_person: bool) {
        if self.marks.total == 0 && self.marks.held.is_empty() {
            return;
        }
        let path = self.focused_id.map_or(&[][..], |_| &self.focused_path);
        let now: Vec<Mark> = (path.iter())
            .filter_map(|id| Some((*id, mark_of(tree, *id)?.binding().clone())))
            .collect();
        let held = core::mem::take(&mut self.marks.held);
        // Gains come first, so that moving within one value never shows none.
        for (id, focused) in &now {
            let entered = !has(&held, *id);
            let given_up = || {
                by_person
                    && mark_of(tree, *id).is_some_and(|object| object.request() == Some(false))
            };
            if !focused.get() && (entered || given_up()) {
                focused.set(true);
            }
        }
        let mut lost = false;
        for (id, focused) in held.iter().filter(|(id, _)| !has(&now, *id)) {
            // It can show another field by now.
            let focused = mark_of(tree, *id).map_or(focused, |object| object.binding());
            if focused.get() {
                focused.set(false);
                lost = true;
            }
        }
        if lost {
            // One that has gone and one that took its place can share a value.
            for (_, focused) in &now {
                if !focused.get() {
                    focused.set(true);
                }
            }
        }
        if by_person {
            for id in core::mem::take(&mut self.marks.waiting) {
                if !has(&now, id)
                    && let Some(object) = mark_of(tree, id)
                    && object.request() == Some(true)
                {
                    object.withdraw();
                    self.marks.settled.push(id);
                }
            }
        }
        for (id, _) in now.iter().chain(&held) {
            self.settle_mark(tree, *id);
        }
        self.marks.held = now;
    }

    fn settle_mark(&mut self, tree: &ElementTree, id: ElementId) {
        if let Some(object) = mark_of(tree, id)
            && object.settle()
        {
            self.marks.settled.push(id);
        }
    }

    /// The views whose request was dealt with since the last call.
    pub(crate) fn take_settled_marks(&mut self) -> Vec<ElementId> {
        core::mem::take(&mut self.marks.settled)
    }

    /// The control that the application moved the focus to since the last call.
    pub(crate) fn take_requested_focus(&mut self) -> Option<ElementId> {
        self.marks.requested.take()
    }

    #[cfg(test)]
    pub(crate) fn mark_walks(&self) -> usize {
        self.marks.walks
    }
}
