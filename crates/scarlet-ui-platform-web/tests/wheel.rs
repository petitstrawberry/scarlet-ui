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

/// Which events of a gesture, with the distance and the turn of each, are notches.
fn notches(events: &[([f64; 2], [f64; 2])]) -> Vec<bool> {
    let mut gestures = WheelGestures::default();
    (events.iter().enumerate())
        .map(|(index, (distance, turned))| {
            gestures.phase(10.0, 10.0, index as f64 * 16.0);
            gestures.is_notched(*distance, *turned)
        })
        .collect()
}

#[test]
fn notches_of_a_wheel_are_found() {
    for (distance, turned) in [
        ([0.0, 120.0], [0.0, -120.0]),
        ([0.0, -100.0], [0.0, 120.0]),
        // Two in one event, a large display scale, and one to the side.
        ([0.0, 200.0], [0.0, -240.0]),
        ([0.0, 66.666], [0.0, -120.0]),
        ([120.0, 0.0], [-120.0, 0.0]),
    ] {
        assert_eq!(notches(&[(distance, turned); 3]), [true; 3], "{distance:?}");
    }
}

#[test]
fn what_can_be_a_touchpad_is_no_notch() {
    for (distance, turned) in [
        // Three times the distance, also if it happens to be that of a notch.
        ([0.0, 4.0], [0.0, -12.0]),
        ([0.0, 40.0], [0.0, -120.0]),
        ([0.0, 1.0], [0.0, -120.0]),
        ([3.0, 120.0], [-9.0, -120.0]),
        // A wheel without notches.
        ([0.0, 15.0], [0.0, -15.0]),
        ([0.0, 120.0], [f64::NAN, f64::NAN]),
        ([0.0, 120.0], [0.0, 0.0]),
    ] {
        assert_eq!(notches(&[(distance, turned)]), [false], "{distance:?}");
    }
}

#[test]
fn a_touchpad_stays_one_until_its_gesture_ends() {
    let notch = ([0.0, 120.0], [0.0, -120.0]);
    let smooth = ([0.0, 31.0], [0.0, -31.0]);
    assert_eq!(
        notches(&[smooth, notch, smooth, notch]),
        [false, false, false, false]
    );
    let mut gestures = WheelGestures::default();
    gestures.phase(10.0, 10.0, 0.0);
    assert!(!gestures.is_notched(smooth.0, smooth.1));
    gestures.phase(10.0, 10.0, 5000.0);
    assert!(gestures.is_notched(notch.0, notch.1));
}
