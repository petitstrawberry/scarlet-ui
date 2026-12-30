//! How the built-in controls and popups move from one look to the next.
//!
//! Their state changes at once, and so do input and accessibility. Only the
//! picture follows, and only while it does is there anything to animate.

use crate::animation::{Animatable, Animated, Animation, current_transaction};
use crate::environment::EnvironmentKey;
use crate::system_preferences::ReduceMotion;
use core::time::Duration;

/// One frame. Motion begins this far in, so that the frame that answers the
/// input shows some of it already.
const HEAD_START: Duration = Duration::from_millis(16);

/// A control gives way under the pointer or a finger, and springs back.
pub(crate) fn press_animation(pressed: bool) -> Animation {
    if pressed {
        Animation::spring(Duration::from_millis(180), 0.85)
    } else {
        Animation::spring(Duration::from_millis(300), 0.65)
    }
}

/// The animation of what moves, turns or changes its size, which happens at
/// once where motion is reduced.
pub(crate) fn movement(animation: Option<Animation>) -> Option<Animation> {
    animation.filter(|_| !ReduceMotion::current())
}

/// End movement that began before motion was reduced. Return whether anything
/// looks different.
pub(crate) fn arrive<T: Animatable>(value: &mut Animated<T>) -> bool {
    value.is_active() && ReduceMotion::current() && value.finish()
}

/// Move a value to a target, unless the change asks for no animation or motion
/// is reduced.
pub(crate) fn move_to(value: &mut Animated<f32>, target: f32, animation: Option<Animation>) {
    fade_to(value, target, movement(animation));
}

/// The same for what does not move, such as an opacity.
pub(crate) fn fade_to(value: &mut Animated<f32>, target: f32, animation: Option<Animation>) {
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

/// A popup that fades in and out where it is. It is about to be read and used,
/// so it does not move.
pub(crate) struct Reveal {
    shown: Animated<f32>,
}

impl Reveal {
    pub fn new(open: bool) -> Self {
        Self {
            shown: Animated::new(if open { 1.0 } else { 0.0 }),
        }
    }

    pub fn set_open(&mut self, open: bool, animates: bool) {
        let fade = Animation::ease_out(Duration::from_millis(if open { 80 } else { 100 }));
        let end = if open { 1.0 } else { 0.0 };
        fade_to(&mut self.shown, end, animates.then_some(fade));
    }

    /// Whether there is still anything to draw.
    pub fn is_visible(&self) -> bool {
        self.is_moving() || self.shown.value() > 0.0
    }

    pub fn is_moving(&self) -> bool {
        self.shown.is_active()
    }

    pub fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        advance(&mut self.shown, elapsed)
    }

    pub fn opacity(&self) -> f32 {
        self.shown.value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::without_animation;

    #[test]
    fn a_popup_shows_at_once_and_is_soon_there() {
        let mut reveal = Reveal::new(false);
        assert!(!reveal.is_visible() && !reveal.is_moving());
        reveal.set_open(true, true);
        assert!(reveal.opacity() > 0.0, "in the first frame");
        reveal.advance(Some(Duration::from_millis(80)));
        assert_eq!(reveal.opacity(), 1.0);
        reveal.set_open(false, true);
        assert!(reveal.opacity() < 1.0);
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
