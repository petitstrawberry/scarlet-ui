//! How the built-in controls and popups move from one look to the next.
//!
//! Their state changes at once, and so do input and accessibility. Only the
//! picture follows, and only while it does is there anything to animate.

use crate::animation::{Animated, Animation, current_transaction};
use crate::geometry::{EdgeInsets, Rect};
use core::time::Duration;

/// One frame. Motion begins this far in, so that the frame that answers the
/// input shows some of it already.
const HEAD_START: Duration = Duration::from_millis(16);

/// A control gives way under the pointer or a finger, and springs back.
pub(crate) fn press_animation(pressed: bool) -> Animation {
    if pressed {
        Animation::spring(Duration::from_millis(260), 0.8)
    } else {
        Animation::spring(Duration::from_millis(420), 0.6)
    }
}

/// Move a value to a target, unless the change asks for no animation.
pub(crate) fn move_to(value: &mut Animated<f32>, target: f32, animation: Option<Animation>) {
    let animation = animation.filter(|_| !current_transaction().disables_animations);
    if value.retarget(target, animation) {
        value.advance(HEAD_START);
    }
}

/// Advance a value, or finish it without a time.
pub(crate) fn advance(value: &mut Animated<f32>, elapsed: Option<Duration>) -> bool {
    match elapsed {
        Some(elapsed) => value.advance(elapsed),
        None => value.finish(),
    }
}

/// A popup that grows out of what opened it and fades away when it closes.
pub(crate) struct Reveal {
    grown: Animated<f32>,
    shown: Animated<f32>,
}

impl Reveal {
    pub fn new(open: bool) -> Self {
        let amount = if open { 1.0 } else { 0.0 };
        Self {
            grown: Animated::new(amount),
            shown: Animated::new(amount),
        }
    }

    pub fn set_open(&mut self, open: bool, animates: bool) {
        let motion = |animation| animates.then_some(animation);
        if open {
            if !self.is_visible() {
                self.grown = Animated::new(0.0);
            }
            let grow = Animation::spring(Duration::from_millis(320), 0.75);
            let fade = Animation::ease_out(Duration::from_millis(120));
            move_to(&mut self.grown, 1.0, motion(grow));
            move_to(&mut self.shown, 1.0, motion(fade));
        } else {
            // Nobody waits for it, so it goes sooner than it came.
            let fade = Animation::ease_out(Duration::from_millis(100));
            move_to(&mut self.shown, 0.0, motion(fade));
        }
    }

    /// Whether there is still anything to draw.
    pub fn is_visible(&self) -> bool {
        self.shown.is_active() || self.shown.value() > 0.0
    }

    pub fn is_moving(&self) -> bool {
        self.grown.is_active() || self.shown.is_active()
    }

    pub fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        let grown = advance(&mut self.grown, elapsed);
        let shown = advance(&mut self.shown, elapsed);
        if !self.is_visible() {
            // It does not have to finish growing.
            self.grown.finish();
        }
        grown || shown
    }

    pub fn opacity(&self) -> f32 {
        self.shown.value()
    }

    /// The panel as far as it has grown from an `anchor` to its `full` size.
    /// What it shows stays in place and is uncovered.
    pub fn panel(&self, full: Rect, anchor: Rect) -> Rect {
        // Half of the size is there from the start.
        let missing = (1.0 - self.grown.value()) * 0.5;
        if missing == 0.0 {
            return full;
        }
        let edge = |full: f32, anchor: f32| full + (anchor - full) * missing;
        let left = edge(full.left(), anchor.left());
        let top = edge(full.top(), anchor.top());
        let right = edge(full.right(), anchor.right());
        let bottom = edge(full.bottom(), anchor.bottom());
        Rect::from_xywh(left, top, right - left, bottom - top)
    }

    /// How far a moving panel may swing out of its full size.
    pub fn overshoot(&self, full: Rect) -> EdgeInsets {
        if !self.is_moving() {
            return EdgeInsets::ZERO;
        }
        let (x, y) = (full.size.width * 0.02, full.size.height * 0.02);
        EdgeInsets::new(x, y, x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::without_animation;

    #[test]
    fn a_popup_shows_at_once_grows_within_its_bounds_and_leaves_sooner() {
        let full = Rect::from_xywh(10.0, 20.0, 200.0, 300.0);
        let anchor = Rect::from_xywh(10.0, 20.0, 200.0, 0.0);
        let mut reveal = Reveal::new(false);
        assert!(!reveal.is_visible() && !reveal.is_moving());
        reveal.set_open(true, true);
        assert!(reveal.opacity() > 0.0, "in the first frame");
        assert!(reveal.panel(full, anchor).size.height < full.size.height);
        let mut largest = 0.0_f32;
        while reveal.is_moving() {
            let bounds = reveal.overshoot(full);
            let panel = reveal.panel(full, anchor);
            assert_eq!(panel.top(), full.top());
            assert!(panel.bottom() <= full.bottom() + bounds.bottom);
            largest = largest.max(panel.bottom());
            reveal.advance(Some(Duration::from_millis(5)));
        }
        assert!(largest > full.bottom(), "it swings a little");
        assert_eq!(reveal.panel(full, anchor), full);
        assert_eq!(reveal.opacity(), 1.0);
        assert_eq!(reveal.overshoot(full), EdgeInsets::ZERO);
        reveal.set_open(false, true);
        assert!(reveal.opacity() < 1.0);
        assert_eq!(reveal.panel(full, anchor), full);
        reveal.advance(Some(Duration::from_millis(100)));
        assert!(!reveal.is_visible() && !reveal.is_moving());
    }

    #[test]
    fn a_popup_can_open_and_close_without_motion() {
        let mut reveal = Reveal::new(false);
        without_animation(|| reveal.set_open(true, true));
        assert!(!reveal.is_moving() && reveal.opacity() == 1.0);
        without_animation(|| reveal.set_open(false, true));
        assert!(!reveal.is_moving() && !reveal.is_visible());
        reveal.set_open(true, false);
        assert!(!reveal.is_moving() && reveal.opacity() == 1.0);
    }

    #[test]
    fn a_popup_that_is_opened_again_turns_around() {
        let mut reveal = Reveal::new(true);
        reveal.set_open(false, true);
        reveal.advance(Some(Duration::from_millis(30)));
        let faded = reveal.opacity();
        reveal.set_open(true, true);
        assert!(reveal.opacity() > faded);
        reveal.advance(None);
        assert_eq!(reveal.opacity(), 1.0);
        assert!(!reveal.is_moving());
    }
}
