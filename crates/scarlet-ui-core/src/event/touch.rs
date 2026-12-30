//! Native direct-touch contacts and a surface-local gesture arena.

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

#[derive(Clone, Copy, Debug)]
struct Contact {
    id: u64,
    start_x: f32,
    start_y: f32,
    x: f32,
    y: f32,
    start_ns: u64,
    scrollable: bool,
    drag_axis: Option<TouchDragAxis>,
    press_bounds: Option<Rect>,
    press_cancelled: bool,
    mode: Mode,
}

#[derive(Default)]
pub struct TouchArena {
    contacts: Vec<Contact>,
    pinch: Option<(u64, u64, f32, f32)>,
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
        match change.phase {
            TouchPhase::Down => self.down(change, scrollable, drag_axis, press_bounds),
            TouchPhase::Move => self.moved(change),
            TouchPhase::Up | TouchPhase::Cancel => self.ended(change),
        }
    }

    fn down(
        &mut self,
        change: TouchChange,
        scrollable: bool,
        drag_axis: Option<TouchDragAxis>,
        press_bounds: Option<Rect>,
    ) -> Vec<TouchGesture> {
        self.contacts.retain(|contact| contact.id != change.id);
        self.contacts.push(Contact {
            id: change.id,
            start_x: change.x,
            start_y: change.y,
            x: change.x,
            y: change.y,
            start_ns: change.time_ns,
            scrollable,
            drag_axis,
            press_bounds,
            press_cancelled: false,
            mode: Mode::Pending,
        });
        if self.contacts.len() == 2 {
            let first = self.contacts[0];
            let second = self.contacts[1];
            self.pinch = Some((first.id, second.id, distance(first, second).max(1.0), 1.0));
            self.contacts
                .iter_mut()
                .for_each(|contact| contact.mode = Mode::Pinch);
            let mut gestures = alloc::vec![
                TouchGesture::CancelPress { id: first.id },
                TouchGesture::CancelPress { id: second.id },
            ];
            if first.mode == Mode::Scroll {
                gestures.push(TouchGesture::Scroll {
                    id: first.id,
                    phase: GesturePhase::Cancelled,
                    delta_x: 0.0,
                    delta_y: 0.0,
                });
            } else if first.mode == Mode::Drag {
                gestures.push(TouchGesture::Drag {
                    id: first.id,
                    phase: GesturePhase::Cancelled,
                    x: first.x,
                    y: first.y,
                    delta_x: 0.0,
                    delta_y: 0.0,
                });
            }
            return gestures;
        }
        if self.contacts.len() > 2 {
            self.contacts.last_mut().unwrap().mode = Mode::Suppressed;
            return alloc::vec![TouchGesture::CancelPress { id: change.id }];
        }
        Vec::new()
    }

    fn moved(&mut self, change: TouchChange) -> Vec<TouchGesture> {
        let Some(index) = self
            .contacts
            .iter()
            .position(|contact| contact.id == change.id)
        else {
            return Vec::new();
        };
        let previous = self.contacts[index];
        self.contacts[index].x = change.x;
        self.contacts[index].y = change.y;
        if let Some((first_id, second_id, baseline, _)) = self.pinch
            && (change.id == first_id || change.id == second_id)
            && let (Some(first), Some(second)) = (
                self.contacts.iter().find(|contact| contact.id == first_id),
                self.contacts.iter().find(|contact| contact.id == second_id),
            )
        {
            let scale = distance(*first, *second) / baseline;
            if let Some((_, _, _, last_scale)) = self.pinch.as_mut() {
                *last_scale = scale;
            }
            return alloc::vec![TouchGesture::Pinch {
                first_id,
                second_id,
                phase: GesturePhase::Moved,
                center_x: (first.x + second.x) / 2.0,
                center_y: (first.y + second.y) / 2.0,
                scale,
            }];
        }
        let delta_x = change.x - previous.x;
        let delta_y = change.y - previous.y;
        match previous.mode {
            Mode::Pending => {
                if let Some(bounds) = previous.press_bounds {
                    if !bounds.contains(Point::new(change.x, change.y)) {
                        self.contacts[index].press_cancelled = true;
                        if !previous.scrollable && previous.drag_axis.is_none() {
                            self.contacts[index].mode = Mode::Suppressed;
                            return alloc::vec![TouchGesture::CancelPress { id: change.id }];
                        }
                    }
                    if !previous.scrollable && previous.drag_axis.is_none() {
                        return Vec::new();
                    }
                }
                let total_x = change.x - previous.start_x;
                let total_y = change.y - previous.start_y;
                if total_x * total_x + total_y * total_y < MOVE_SLOP_SQUARED {
                    return if self.contacts[index].press_cancelled {
                        alloc::vec![TouchGesture::CancelPress { id: change.id }]
                    } else {
                        Vec::new()
                    };
                }
                let drag_claimed = !previous.scrollable
                    || match previous.drag_axis {
                        Some(TouchDragAxis::Horizontal) => total_x.abs() > total_y.abs(),
                        Some(TouchDragAxis::Vertical) => total_y.abs() > total_x.abs(),
                        Some(TouchDragAxis::Both) => true,
                        None => false,
                    };
                self.contacts[index].mode = if drag_claimed {
                    Mode::Drag
                } else {
                    Mode::Scroll
                };
                let gesture = if !drag_claimed {
                    TouchGesture::Scroll {
                        id: change.id,
                        phase: GesturePhase::Started,
                        delta_x: change.x - previous.start_x,
                        delta_y: change.y - previous.start_y,
                    }
                } else {
                    TouchGesture::Drag {
                        id: change.id,
                        phase: GesturePhase::Started,
                        x: change.x,
                        y: change.y,
                        delta_x: change.x - previous.start_x,
                        delta_y: change.y - previous.start_y,
                    }
                };
                alloc::vec![TouchGesture::CancelPress { id: change.id }, gesture]
            }
            Mode::Scroll => alloc::vec![TouchGesture::Scroll {
                id: change.id,
                phase: GesturePhase::Moved,
                delta_x,
                delta_y,
            }],
            Mode::Drag => alloc::vec![TouchGesture::Drag {
                id: change.id,
                phase: GesturePhase::Moved,
                x: change.x,
                y: change.y,
                delta_x,
                delta_y,
            }],
            Mode::Pinch | Mode::Suppressed => Vec::new(),
        }
    }

    fn ended(&mut self, change: TouchChange) -> Vec<TouchGesture> {
        let Some(index) = self
            .contacts
            .iter()
            .position(|contact| contact.id == change.id)
        else {
            return Vec::new();
        };
        let contact = self.contacts.remove(index);
        if let Some((first_id, second_id, _, last_scale)) = self.pinch
            && (change.id == first_id || change.id == second_id)
        {
            self.pinch = None;
            self.contacts
                .iter_mut()
                .for_each(|contact| contact.mode = Mode::Suppressed);
            return alloc::vec![TouchGesture::Pinch {
                first_id,
                second_id,
                phase: if change.phase == TouchPhase::Cancel {
                    GesturePhase::Cancelled
                } else {
                    GesturePhase::Ended
                },
                center_x: change.x,
                center_y: change.y,
                scale: last_scale,
            }];
        }
        let terminal_phase = if change.phase == TouchPhase::Cancel {
            GesturePhase::Cancelled
        } else {
            GesturePhase::Ended
        };
        match contact.mode {
            Mode::Pending if change.phase == TouchPhase::Cancel => {
                alloc::vec![TouchGesture::CancelPress { id: change.id }]
            }
            Mode::Pending => {
                let total_x = change.x - contact.start_x;
                let total_y = change.y - contact.start_y;
                let button = contact.press_bounds.is_some();
                if contact.press_cancelled
                    || contact
                        .press_bounds
                        .is_some_and(|bounds| !bounds.contains(Point::new(change.x, change.y)))
                    || ((!button || contact.scrollable || contact.drag_axis.is_some())
                        && total_x * total_x + total_y * total_y >= MOVE_SLOP_SQUARED)
                {
                    return alloc::vec![TouchGesture::CancelPress { id: change.id }];
                }
                if !button && change.time_ns.saturating_sub(contact.start_ns) >= LONG_PRESS_NS {
                    alloc::vec![TouchGesture::LongPress {
                        id: change.id,
                        x: change.x,
                        y: change.y
                    }]
                } else {
                    alloc::vec![TouchGesture::Tap {
                        id: change.id,
                        x: change.x,
                        y: change.y
                    }]
                }
            }
            Mode::Scroll => {
                let mut gestures = Vec::new();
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
                gestures
            }
            Mode::Drag => alloc::vec![TouchGesture::Drag {
                id: change.id,
                phase: terminal_phase,
                x: change.x,
                y: change.y,
                delta_x: 0.0,
                delta_y: 0.0,
            }],
            Mode::Pinch | Mode::Suppressed => Vec::new(),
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
