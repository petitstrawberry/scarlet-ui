#[path = "../src/wheel.rs"]
mod wheel;
use scarlet_ui_core::event::WheelPhase::{Moved, Started};
use wheel::WheelGestures;

#[test]
fn a_gesture_begins_after_a_pause_or_at_another_place() {
    let mut gestures = WheelGestures::default();
    for (x, time, phase) in [
        (10.0, 1000.0, Started),
        (10.0, 1016.0, Moved),
        // Slow notches of a wheel.
        (10.0, 1400.0, Moved),
        (12.0, 1700.0, Moved),
        (40.0, 1800.0, Moved),
        (80.0, 2050.0, Started),
        (80.0, 2600.0, Started),
        (80.0, 2616.0, Moved),
    ] {
        assert_eq!(gestures.phase(x, 5.0, time), phase, "{x} {time}");
    }
}
