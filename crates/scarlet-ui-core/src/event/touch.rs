//! Native direct-touch contacts and a surface-local gesture arena.

use crate::element::ElementId;
use crate::geometry::{Point, Rect};
use alloc::vec::Vec;

const MOVE_SLOP_SQUARED: f32 = 8.0 * 8.0;
const LONG_PRESS_NS: u64 = 600_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// One contact in a [`TouchFrame`], at a finite place in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TouchChange {
    pub seat_id: u32,
    pub serial: u64,
    pub time_ns: u64,
    pub id: u64,
    pub phase: TouchPhase,
    pub x: f32,
    pub y: f32,
    pub pressure: Option<i32>,
    pub touch_major: Option<i32>,
}

impl TouchChange {
    /// What happened to one contact. The arguments are the fields in order.
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        seat_id: u32,
        serial: u64,
        time_ns: u64,
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
        pressure: Option<i32>,
        touch_major: Option<i32>,
    ) -> Self {
        Self {
            seat_id,
            serial,
            time_ns,
            id,
            phase,
            x,
            y,
            pressure,
            touch_major,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TouchFrame {
    pub seat_id: u32,
    pub serial: u64,
    pub time_ns: u64,
    pub changes: Vec<TouchChange>,
}

impl TouchFrame {
    /// The contacts that changed at one moment.
    pub const fn new(seat_id: u32, serial: u64, time_ns: u64, changes: Vec<TouchChange>) -> Self {
        Self {
            seat_id,
            serial,
            time_ns,
            changes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

/// Axis on which a control may claim a direct-touch drag ahead of scrolling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchDragAxis {
    Horizontal,
    Vertical,
    /// A two-dimensional editor owns drags in either direction.
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum TouchGesture {
    Tap {
        id: u64,
        x: f32,
        y: f32,
    },
    LongPress {
        id: u64,
        x: f32,
        y: f32,
    },
    Scroll {
        id: u64,
        phase: GesturePhase,
        delta_x: f32,
        delta_y: f32,
    },
    /// UI-owned motion after a direct scroll contact has ended.
    ScrollMomentum {
        id: u64,
        phase: GesturePhase,
        delta_x: f32,
        delta_y: f32,
    },
    Drag {
        id: u64,
        phase: GesturePhase,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
    Pinch {
        first_id: u64,
        second_id: u64,
        phase: GesturePhase,
        center_x: f32,
        center_y: f32,
        scale: f32,
    },
    CancelPress {
        id: u64,
    },
}

impl TouchGesture {
    pub const fn primary_id(self) -> u64 {
        match self {
            Self::Tap { id, .. }
            | Self::LongPress { id, .. }
            | Self::Scroll { id, .. }
            | Self::ScrollMomentum { id, .. }
            | Self::Drag { id, .. }
            | Self::CancelPress { id } => id,
            Self::Pinch { first_id, .. } => first_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Pending,
    Scroll,
    Drag,
    Pinch,
    Suppressed,
}

/// A view that fingers belong to, and which of the fingers it can tell apart.
pub(crate) type Owner = (ElementId, usize);

/// What the views below a contact can make of it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TouchClaim {
    pub scrollable: bool,
    pub drag_axis: Option<TouchDragAxis>,
    pub press_bounds: Option<Rect>,
    /// The innermost view with a use for a finger. Only fingers of one owner
    /// have to do with each other.
    pub owner: Option<Owner>,
    /// Whose the contact becomes if it drags, or scrolls.
    pub drag_owner: Option<Owner>,
    pub scroll_owner: Option<Owner>,
}

#[derive(Clone, Copy, Debug)]
struct Contact {
    id: u64,
    start_x: f32,
    start_y: f32,
    x: f32,
    y: f32,
    start_ns: u64,
    claim: TouchClaim,
    press_cancelled: bool,
    mode: Mode,
}

#[derive(Default)]
pub struct TouchArena {
    contacts: Vec<Contact>,
    /// Two contacts of one owner, their first distance and their last scale.
    pinches: Vec<(u64, u64, f32, f32)>,
}

impl TouchArena {
    pub fn process(&mut self, change: TouchChange, scrollable: bool) -> Vec<TouchGesture> {
        self.process_with_drag_axis(change, scrollable, None)
    }

    /// Resolve a contact with the target control's optional drag direction.
    /// A perpendicular move may still scroll an ancestor.
    pub fn process_with_drag_axis(
        &mut self,
        change: TouchChange,
        scrollable: bool,
        drag_axis: Option<TouchDragAxis>,
    ) -> Vec<TouchGesture> {
        self.process_with_press_bounds(change, scrollable, drag_axis, None)
    }

    /// Standard buttons retain a press inside their original bounds. Gesture
    /// competition still wins: scrolling, dragging and multitouch cancel it.
    pub(crate) fn process_with_press_bounds(
        &mut self,
        change: TouchChange,
        scrollable: bool,
        drag_axis: Option<TouchDragAxis>,
        press_bounds: Option<Rect>,
    ) -> Vec<TouchGesture> {
        let claim = TouchClaim {
            scrollable,
            drag_axis,
            press_bounds,
            ..TouchClaim::default()
        };
        let mut gestures = Vec::new();
        self.resolve(change, claim, true, &mut gestures);
        gestures
    }

    /// Add what a change means to `gestures`. The claim counts when the contact
    /// begins. It does not begin to scroll unless it `may_scroll`.
    pub(crate) fn resolve(
        &mut self,
        change: TouchChange,
        claim: TouchClaim,
        may_scroll: bool,
        gestures: &mut Vec<TouchGesture>,
    ) {
        match change.phase {
            TouchPhase::Down => self.down(change, claim, gestures),
            TouchPhase::Move => self.moved(change, may_scroll, gestures),
            TouchPhase::Up | TouchPhase::Cancel => self.ended(change, gestures),
        }
    }

    fn contact(&self, id: u64) -> Option<&Contact> {
        self.contacts.iter().find(|contact| contact.id == id)
    }

    /// Whether another contact than `id` belongs to `owner`.
    pub(crate) fn is_taken(&self, owner: Option<Owner>, id: u64) -> bool {
        self.contacts
            .iter()
            .any(|contact| contact.id != id && contact.claim.owner == owner)
    }

    pub(crate) fn is_pinching(&self, id: u64) -> bool {
        self.contact(id)
            .is_some_and(|contact| contact.mode == Mode::Pinch)
    }

    pub(crate) fn is_dragging(&self, id: u64) -> bool {
        self.contact(id)
            .is_some_and(|contact| contact.mode == Mode::Drag)
    }

    fn down(&mut self, change: TouchChange, claim: TouchClaim, gestures: &mut Vec<TouchGesture>) {
        self.contacts.retain(|contact| contact.id != change.id);
        self.pinches
            .retain(|(first, second, ..)| *first != change.id && *second != change.id);
        self.contacts.push(Contact {
            id: change.id,
            start_x: change.x,
            start_y: change.y,
            x: change.x,
            y: change.y,
            start_ns: change.time_ns,
            claim,
            press_cancelled: false,
            mode: Mode::Pending,
        });
        self.meet(self.contacts.len() - 1, gestures);
    }

    /// Two contacts with one owner are a pinch, and a third one is nothing.
    /// Returns whether this one has met another.
    fn meet(&mut self, index: usize, gestures: &mut Vec<TouchGesture>) -> bool {
        let this = self.contacts[index];
        let mut others = (0..self.contacts.len())
            .filter(|other| *other != index)
            .filter(|other| self.contacts[*other].claim.owner == this.claim.owner);
        let Some(other) = others.next() else {
            return false;
        };
        if others.next().is_some() {
            self.contacts[index].mode = Mode::Suppressed;
            gestures.push(TouchGesture::CancelPress { id: this.id });
            return true;
        }
        let first = self.contacts[index.min(other)];
        let second = self.contacts[index.max(other)];
        self.pinches
            .push((first.id, second.id, distance(first, second).max(1.0), 1.0));
        gestures.push(TouchGesture::CancelPress { id: first.id });
        gestures.push(TouchGesture::CancelPress { id: second.id });
        let before = core::mem::replace(&mut self.contacts[other].mode, Mode::Pinch);
        self.contacts[index].mode = Mode::Pinch;
        let other = self.contacts[other];
        if before == Mode::Scroll {
            gestures.push(TouchGesture::Scroll {
                id: other.id,
                phase: GesturePhase::Cancelled,
                delta_x: 0.0,
                delta_y: 0.0,
            });
        } else if before == Mode::Drag {
            gestures.push(TouchGesture::Drag {
                id: other.id,
                phase: GesturePhase::Cancelled,
                x: other.x,
                y: other.y,
                delta_x: 0.0,
                delta_y: 0.0,
            });
        }
        true
    }

    fn moved(&mut self, change: TouchChange, may_scroll: bool, gestures: &mut Vec<TouchGesture>) {
        let Some(index) = self
            .contacts
            .iter()
            .position(|contact| contact.id == change.id)
        else {
            return;
        };
        let previous = self.contacts[index];
        self.contacts[index].x = change.x;
        self.contacts[index].y = change.y;
        let pinch = self
            .pinches
            .iter()
            .position(|(first, second, ..)| *first == change.id || *second == change.id);
        if let Some(pinch) = pinch {
            let (first_id, second_id, baseline, _) = self.pinches[pinch];
            if let (Some(first), Some(second)) = (self.contact(first_id), self.contact(second_id)) {
                let scale = distance(*first, *second) / baseline;
                gestures.push(TouchGesture::Pinch {
                    first_id,
                    second_id,
                    phase: GesturePhase::Moved,
                    center_x: (first.x + second.x) / 2.0,
                    center_y: (first.y + second.y) / 2.0,
                    scale,
                });
                self.pinches[pinch].3 = scale;
                return;
            }
        }
        let delta_x = change.x - previous.x;
        let delta_y = change.y - previous.y;
        let claim = previous.claim;
        match previous.mode {
            Mode::Pending => {
                if let Some(bounds) = claim.press_bounds {
                    if !bounds.contains(Point::new(change.x, change.y)) {
                        self.contacts[index].press_cancelled = true;
                        if !claim.scrollable && claim.drag_axis.is_none() {
                            self.contacts[index].mode = Mode::Suppressed;
                            gestures.push(TouchGesture::CancelPress { id: change.id });
                            return;
                        }
                    }
                    if !claim.scrollable && claim.drag_axis.is_none() {
                        return;
                    }
                }
                let total_x = change.x - previous.start_x;
                let total_y = change.y - previous.start_y;
                if total_x * total_x + total_y * total_y < MOVE_SLOP_SQUARED {
                    if self.contacts[index].press_cancelled {
                        gestures.push(TouchGesture::CancelPress { id: change.id });
                    }
                    return;
                }
                let drag_claimed = !claim.scrollable
                    || match claim.drag_axis {
                        Some(TouchDragAxis::Horizontal) => total_x.abs() > total_y.abs(),
                        Some(TouchDragAxis::Vertical) => total_y.abs() > total_x.abs(),
                        Some(TouchDragAxis::Both) => true,
                        None => false,
                    };
                let owner = if drag_claimed {
                    claim.drag_owner
                } else {
                    claim.scroll_owner
                };
                let owner = owner.or(claim.owner);
                // A finger that slips off the way of a control must not end the
                // scrolling of another one.
                let slips = claim.drag_axis.is_some() && self.is_taken(owner, change.id);
                if !drag_claimed && (!may_scroll || slips) {
                    self.contacts[index].mode = Mode::Suppressed;
                    gestures.push(TouchGesture::CancelPress { id: change.id });
                    return;
                }
                self.contacts[index].claim.owner = owner;
                if self.meet(index, gestures) {
                    return;
                }
                gestures.push(TouchGesture::CancelPress { id: change.id });
                if drag_claimed {
                    self.contacts[index].mode = Mode::Drag;
                    gestures.push(TouchGesture::Drag {
                        id: change.id,
                        phase: GesturePhase::Started,
                        x: change.x,
                        y: change.y,
                        delta_x: total_x,
                        delta_y: total_y,
                    });
                } else {
                    self.contacts[index].mode = Mode::Scroll;
                    gestures.push(TouchGesture::Scroll {
                        id: change.id,
                        phase: GesturePhase::Started,
                        delta_x: total_x,
                        delta_y: total_y,
                    });
                }
            }
            Mode::Scroll => gestures.push(TouchGesture::Scroll {
                id: change.id,
                phase: GesturePhase::Moved,
                delta_x,
                delta_y,
            }),
            Mode::Drag => gestures.push(TouchGesture::Drag {
                id: change.id,
                phase: GesturePhase::Moved,
                x: change.x,
                y: change.y,
                delta_x,
                delta_y,
            }),
            Mode::Pinch | Mode::Suppressed => {}
        }
    }

    fn ended(&mut self, change: TouchChange, gestures: &mut Vec<TouchGesture>) {
        let Some(index) = self
            .contacts
            .iter()
            .position(|contact| contact.id == change.id)
        else {
            return;
        };
        let contact = self.contacts.remove(index);
        let terminal_phase = if change.phase == TouchPhase::Cancel {
            GesturePhase::Cancelled
        } else {
            GesturePhase::Ended
        };
        let pinch = self
            .pinches
            .iter()
            .position(|(first, second, ..)| *first == change.id || *second == change.id);
        if let Some(pinch) = pinch {
            let (first_id, second_id, _, scale) = self.pinches.swap_remove(pinch);
            for contact in &mut self.contacts {
                if contact.id == first_id || contact.id == second_id {
                    contact.mode = Mode::Suppressed;
                }
            }
            gestures.push(TouchGesture::Pinch {
                first_id,
                second_id,
                phase: terminal_phase,
                center_x: change.x,
                center_y: change.y,
                scale,
            });
            return;
        }
        let claim = contact.claim;
        match contact.mode {
            Mode::Pending if change.phase == TouchPhase::Cancel => {
                gestures.push(TouchGesture::CancelPress { id: change.id });
            }
            Mode::Pending => {
                let total_x = change.x - contact.start_x;
                let total_y = change.y - contact.start_y;
                let button = claim.press_bounds.is_some();
                if contact.press_cancelled
                    || claim
                        .press_bounds
                        .is_some_and(|bounds| !bounds.contains(Point::new(change.x, change.y)))
                    || ((!button || claim.scrollable || claim.drag_axis.is_some())
                        && total_x * total_x + total_y * total_y >= MOVE_SLOP_SQUARED)
                {
                    gestures.push(TouchGesture::CancelPress { id: change.id });
                } else if !button
                    && change.time_ns.saturating_sub(contact.start_ns) >= LONG_PRESS_NS
                {
                    gestures.push(TouchGesture::LongPress {
                        id: change.id,
                        x: change.x,
                        y: change.y,
                    });
                } else {
                    gestures.push(TouchGesture::Tap {
                        id: change.id,
                        x: change.x,
                        y: change.y,
                    });
                }
            }
            Mode::Scroll => {
                let delta_x = change.x - contact.x;
                let delta_y = change.y - contact.y;
                if change.phase == TouchPhase::Up && (delta_x != 0.0 || delta_y != 0.0) {
                    gestures.push(TouchGesture::Scroll {
                        id: change.id,
                        phase: GesturePhase::Moved,
                        delta_x,
                        delta_y,
                    });
                }
                gestures.push(TouchGesture::Scroll {
                    id: change.id,
                    phase: terminal_phase,
                    delta_x: 0.0,
                    delta_y: 0.0,
                });
            }
            Mode::Drag => gestures.push(TouchGesture::Drag {
                id: change.id,
                phase: terminal_phase,
                x: change.x,
                y: change.y,
                delta_x: 0.0,
                delta_y: 0.0,
            }),
            Mode::Pinch | Mode::Suppressed => {}
        }
    }
}

fn distance(first: Contact, second: Contact) -> f32 {
    let x = first.x - second.x;
    let y = first.y - second.y;
    libm::sqrtf(x * x + y * y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_bounds_keep_release_activation_but_scroll_and_exit_cancel() {
        let bounds = Some(Rect::from_xywh(0.0, 0.0, 100.0, 50.0));
        for (scrollable, moved_x, release_ns, tap) in [
            (false, 45.0, 50_000_000, true),
            (false, 25.0, 650_000_000, true),
            (false, 45.0, 650_000_000, true),
            (true, 25.0, 650_000_000, true),
            (true, 45.0, 50_000_000, false),
            (true, 101.0, 50_000_000, false),
            (false, 101.0, 50_000_000, false),
        ] {
            let mut arena = TouchArena::default();
            arena.process_with_press_bounds(
                change(1, TouchPhase::Down, 25.0, 25.0, 1),
                scrollable,
                None,
                bounds,
            );
            let movement = arena.process(
                change(1, TouchPhase::Move, moved_x, 25.0, 20_000_000),
                false,
            );
            if scrollable && moved_x != 25.0 {
                assert!(movement.iter().any(|event| matches!(
                    event,
                    TouchGesture::Scroll {
                        phase: GesturePhase::Started,
                        ..
                    }
                )));
            }
            // Returning inside after leaving bounds must not revive the press.
            let ended = arena.process(change(1, TouchPhase::Up, 25.0, 25.0, release_ns), false);
            assert_eq!(
                ended
                    .iter()
                    .any(|event| matches!(event, TouchGesture::Tap { .. })),
                tap
            );
        }
    }

    #[test]
    fn button_bounds_do_not_revive_cancelled_or_multitouch_contacts() {
        let bounds = Some(Rect::from_xywh(0.0, 0.0, 100.0, 50.0));
        for multitouch in [false, true] {
            let mut arena = TouchArena::default();
            arena.process_with_press_bounds(
                change(1, TouchPhase::Down, 25.0, 25.0, 1),
                false,
                None,
                bounds,
            );
            if multitouch {
                let events = arena.process_with_press_bounds(
                    change(2, TouchPhase::Down, 50.0, 25.0, 2),
                    false,
                    None,
                    bounds,
                );
                assert!(events.contains(&TouchGesture::CancelPress { id: 1 }));
                arena.process(change(2, TouchPhase::Up, 50.0, 25.0, 3), false);
            } else {
                arena.process(change(1, TouchPhase::Cancel, 25.0, 25.0, 2), false);
            }
            assert!(
                arena
                    .process(change(1, TouchPhase::Up, 25.0, 25.0, 650_000_000), false)
                    .is_empty()
            );
        }
    }

    #[test]
    fn uncoalesced_release_position_obeys_button_bounds_and_scroll_competition() {
        for (scrollable, x, tap) in [
            (false, 45.0, true),
            (false, 100.0, false),
            (true, 45.0, false),
        ] {
            let mut arena = TouchArena::default();
            arena.process_with_press_bounds(
                change(1, TouchPhase::Down, 25.0, 25.0, 1),
                scrollable,
                None,
                Some(Rect::from_xywh(0.0, 0.0, 100.0, 50.0)),
            );
            let ended = arena.process(change(1, TouchPhase::Up, x, 25.0, 650_000_000), false);
            assert_eq!(
                ended
                    .iter()
                    .any(|event| matches!(event, TouchGesture::Tap { .. })),
                tap
            );
        }
    }

    fn change(id: u64, phase: TouchPhase, x: f32, y: f32, time_ns: u64) -> TouchChange {
        TouchChange {
            seat_id: 0,
            serial: 1,
            time_ns,
            id,
            phase,
            x,
            y,
            pressure: None,
            touch_major: None,
        }
    }

    #[test]
    fn a_finger_starts_to_scroll_after_eight_pixels_and_not_a_half_before() {
        for (x, y, scrolls) in [
            (0.0, 7.5, false),
            (0.0, 8.0, true),
            (5.5, 5.5, false),
            (5.75, 5.75, true),
        ] {
            let mut arena = TouchArena::default();
            arena.process(change(1, TouchPhase::Down, 0.25, 0.25, 1), true);
            let moved = change(1, TouchPhase::Move, 0.25 + x, 0.25 + y, 2);
            let events = arena.process(moved, false);
            assert_eq!(!events.is_empty(), scrolls, "{x}, {y}: {events:?}");
        }
    }

    #[test]
    fn tap_cancels_when_scroll_wins() {
        let mut arena = TouchArena::default();
        assert!(
            arena
                .process(change(1, TouchPhase::Down, 0.0, 0.0, 1), true)
                .is_empty()
        );
        assert!(
            arena
                .process(change(1, TouchPhase::Move, 0.0, 3.0, 2), false)
                .is_empty()
        );
        assert_eq!(
            arena.process(change(1, TouchPhase::Move, 0.0, 12.0, 3), false),
            alloc::vec![
                TouchGesture::CancelPress { id: 1 },
                TouchGesture::Scroll {
                    id: 1,
                    phase: GesturePhase::Started,
                    delta_x: 0.0,
                    delta_y: 12.0
                },
            ]
        );
        assert_eq!(
            arena.process(change(1, TouchPhase::Up, 0.0, 12.0, 4), false),
            alloc::vec![TouchGesture::Scroll {
                id: 1,
                phase: GesturePhase::Ended,
                delta_x: 0.0,
                delta_y: 0.0
            },]
        );
    }

    #[test]
    fn second_contact_rejects_taps_and_reports_pinch() {
        let mut arena = TouchArena::default();
        arena.process(change(1, TouchPhase::Down, 0.0, 0.0, 1), false);
        assert_eq!(
            arena.process(change(2, TouchPhase::Down, 10.0, 0.0, 2), false),
            alloc::vec![
                TouchGesture::CancelPress { id: 1 },
                TouchGesture::CancelPress { id: 2 },
            ]
        );
        assert!(
            matches!(arena.process(change(2, TouchPhase::Move, 20.0, 0.0, 3), false).as_slice(),
            [TouchGesture::Pinch { scale, .. }] if (*scale - 2.0).abs() < 0.001)
        );
        assert!(matches!(
            arena.process(change(2, TouchPhase::Up, 20.0, 0.0, 4), false).as_slice(),
            [TouchGesture::Pinch { phase: GesturePhase::Ended, scale, .. }]
                if (*scale - 2.0).abs() < 0.001
        ));
        assert!(
            arena
                .process(change(1, TouchPhase::Up, 0.0, 0.0, 5), false)
                .is_empty()
        );
    }

    #[test]
    fn second_contact_cancels_an_active_scroll() {
        let mut arena = TouchArena::default();
        arena.process(change(1, TouchPhase::Down, 0.0, 0.0, 1), true);
        arena.process(change(1, TouchPhase::Move, 0.0, 20.0, 2), false);
        assert!(
            arena
                .process(change(2, TouchPhase::Down, 20.0, 0.0, 3), false)
                .contains(&TouchGesture::Scroll {
                    id: 1,
                    phase: GesturePhase::Cancelled,
                    delta_x: 0.0,
                    delta_y: 0.0,
                })
        );
        assert!(
            arena
                .process(change(1, TouchPhase::Up, 0.0, 20.0, 4), false)
                .iter()
                .all(|gesture| !matches!(gesture, TouchGesture::Scroll { .. }))
        );
    }

    #[test]
    fn release_includes_final_contact_motion_before_ending_scroll() {
        let mut arena = TouchArena::default();
        arena.process(change(1, TouchPhase::Down, 0.0, 0.0, 1), true);
        arena.process(change(1, TouchPhase::Move, 0.0, 20.0, 2), false);
        assert_eq!(
            arena.process(change(1, TouchPhase::Up, 0.0, 30.0, 3), false),
            alloc::vec![
                TouchGesture::Scroll {
                    id: 1,
                    phase: GesturePhase::Moved,
                    delta_x: 0.0,
                    delta_y: 10.0,
                },
                TouchGesture::Scroll {
                    id: 1,
                    phase: GesturePhase::Ended,
                    delta_x: 0.0,
                    delta_y: 0.0,
                },
            ]
        );
    }

    #[test]
    fn control_drag_direction_competes_with_ancestor_scroll() {
        let mut horizontal = TouchArena::default();
        horizontal.process_with_drag_axis(
            change(1, TouchPhase::Down, 20.0, 20.0, 1),
            true,
            Some(TouchDragAxis::Horizontal),
        );
        assert_eq!(
            horizontal.process(change(1, TouchPhase::Move, 40.0, 22.0, 2), false),
            alloc::vec![
                TouchGesture::CancelPress { id: 1 },
                TouchGesture::Drag {
                    id: 1,
                    phase: GesturePhase::Started,
                    x: 40.0,
                    y: 22.0,
                    delta_x: 20.0,
                    delta_y: 2.0,
                },
            ]
        );

        let mut vertical = TouchArena::default();
        vertical.process_with_drag_axis(
            change(2, TouchPhase::Down, 20.0, 20.0, 1),
            true,
            Some(TouchDragAxis::Horizontal),
        );
        assert_eq!(
            vertical.process(change(2, TouchPhase::Move, 22.0, 40.0, 2), false),
            alloc::vec![
                TouchGesture::CancelPress { id: 2 },
                TouchGesture::Scroll {
                    id: 2,
                    phase: GesturePhase::Started,
                    delta_x: 2.0,
                    delta_y: 20.0,
                },
            ]
        );
    }

    #[test]
    fn second_contact_cancels_an_active_control_drag() {
        let mut arena = TouchArena::default();
        arena.process_with_drag_axis(
            change(1, TouchPhase::Down, 20.0, 20.0, 1),
            true,
            Some(TouchDragAxis::Horizontal),
        );
        arena.process(change(1, TouchPhase::Move, 40.0, 20.0, 2), false);
        assert!(
            arena
                .process(change(2, TouchPhase::Down, 60.0, 20.0, 3), false)
                .contains(&TouchGesture::Drag {
                    id: 1,
                    phase: GesturePhase::Cancelled,
                    x: 40.0,
                    y: 20.0,
                    delta_x: 0.0,
                    delta_y: 0.0,
                })
        );
        assert!(
            arena
                .process(change(1, TouchPhase::Up, 40.0, 20.0, 4), false)
                .iter()
                .all(|gesture| !matches!(gesture, TouchGesture::Drag { .. }))
        );
    }
}
