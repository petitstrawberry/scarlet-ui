#[path = "../src/clicks.rs"]
mod clicks;
use clicks::Clicks;

#[test]
fn quick_presses_at_one_place_count_up() {
    let mut clicks = Clicks::default();
    assert_eq!(clicks.press(0, 10.0, 10.0, 1000.0), 1);
    assert_eq!(clicks.release(0), 1);
    assert_eq!(clicks.press(0, 12.0, 8.0, 1200.0), 2);
    assert_eq!(clicks.release(0), 2);
    assert_eq!(clicks.press(0, 12.0, 8.0, 1500.0), 3);
}

#[test]
fn a_pause_a_move_another_button_or_a_cancel_starts_again() {
    let mut clicks = Clicks::default();
    clicks.press(0, 10.0, 10.0, 1000.0);
    assert_eq!(clicks.press(0, 10.0, 10.0, 1501.0), 1);
    assert_eq!(clicks.press(0, 16.0, 10.0, 1510.0), 1);
    assert_eq!(clicks.press(2, 16.0, 10.0, 1520.0), 1);
    assert_eq!(clicks.release(0), 1);
    clicks.cancel();
    assert_eq!(clicks.press(2, 16.0, 10.0, 1530.0), 1);
}
