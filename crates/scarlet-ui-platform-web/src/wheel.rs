//! Finds where scroll gestures begin, shared with host tests. A `WheelEvent`
//! has no phase, but it knows when it happened, also if a frame was late.
use core::time::Duration;
use scarlet_ui_core::event::{WheelPhase, wheel_gesture_begins};

#[derive(Default)]
pub(crate) struct WheelGestures {
    /// The place and the time of the last event.
    last: Option<(f32, f32, f64)>,
}

impl WheelGestures {
    pub(crate) fn phase(&mut self, x: f32, y: f32, time_ms: f64) -> WheelPhase {
        let begins = self.last.is_none_or(|(last_x, last_y, last_time)| {
            let pause = Duration::from_millis((time_ms - last_time).max(0.0) as u64);
            wheel_gesture_begins(pause, [x - last_x, y - last_y])
        });
        self.last = Some((x, y, time_ms));
        if begins {
            WheelPhase::Started
        } else {
            WheelPhase::Moved
        }
    }
}
