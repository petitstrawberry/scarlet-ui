//! Finds where scroll gestures begin and which are notches of a wheel, shared with
//! host tests. A `WheelEvent` has no phase, but it knows when it happened, also if
//! a frame was late.
use core::time::Duration;
use scarlet_ui_core::event::{WheelPhase, wheel_gesture_begins};

/// What `wheelDelta` is for one notch of a wheel.
const NOTCH: f64 = 120.0;
/// The fewest pixels that a notch scrolls by. A touchpad begins with less.
const NOTCH_DISTANCE: f64 = 20.0;
/// How many times the distance `wheelDelta` is for devices that say exactly how
/// far to scroll. Some systems also ease the notches of a wheel that way.
const PRECISE_RATIO: f64 = 3.0;

#[derive(Default)]
pub(crate) struct WheelGestures {
    /// The place and the time of the last event.
    last: Option<(f32, f32, f64)>,
    /// Whether an event of this gesture was no notch.
    precise: bool,
}

impl WheelGestures {
    pub(crate) fn phase(&mut self, x: f32, y: f32, time_ms: f64) -> WheelPhase {
        let begins = self.last.is_none_or(|(last_x, last_y, last_time)| {
            let pause = Duration::from_millis((time_ms - last_time).max(0.0) as u64);
            wheel_gesture_begins(pause, [x - last_x, y - last_y])
        });
        self.last = Some((x, y, time_ms));
        if begins {
            self.precise = false;
            WheelPhase::Started
        } else {
            WheelPhase::Moved
        }
    }

    /// Whether an event in pixels, which comes after its phase, is whole notches of
    /// a wheel. No event says so. It has to look like it in all ways, as a notch
    /// that jumps is better than a touchpad that lags behind the hand.
    ///
    /// `turned` is its `wheelDelta` on both axes, which not all browsers have.
    pub(crate) fn is_notched(&mut self, distance: [f64; 2], turned: [f64; 2]) -> bool {
        let axis = usize::from(distance[0] == 0.0);
        let (moved, turned) = (distance[axis].abs(), turned.map(f64::abs));
        let is_notch = distance[1 - axis] == 0.0
            && turned[1 - axis] == 0.0
            && turned[axis] >= NOTCH
            && turned[axis] % NOTCH == 0.0
            && moved >= NOTCH_DISTANCE
            && (turned[axis] - moved * PRECISE_RATIO).abs() > 0.5;
        // One in the middle of a gesture of other events is there by chance.
        self.precise |= !is_notch;
        !self.precise
    }
}
