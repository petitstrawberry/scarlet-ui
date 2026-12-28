//! Drawing one frame for each refresh of the display.
//!
//! A window that draws as fast as it can fills the queue of frames to show,
//! and then waits for a free one on the thread that handles input. Here it
//! draws when the display has taken a frame instead.
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Draw anyway when the display has not said anything for so long. It says
/// nothing about a window that cannot be seen, whose content still has to
/// follow, if not at full speed.
const PATIENCE: Duration = Duration::from_millis(500);

/// Hands out the refreshes of a display to a window that asks for them.
pub(crate) struct FramePacing {
    asked: Cell<Option<Instant>>,
    granted: Cell<bool>,
    /// A refresh came while nobody had asked. The next frame can follow at
    /// once: the queue has got shorter. The first frame needs none.
    spare: Cell<bool>,
}

impl FramePacing {
    pub(crate) fn new() -> Self {
        Self {
            asked: Cell::new(None),
            granted: Cell::new(false),
            spare: Cell::new(true),
        }
    }

    /// Ask to draw one frame.
    pub(crate) fn ask(&self, now: Instant) {
        if self.spare.take() {
            self.granted.set(true);
        } else {
            self.asked.set(Some(now));
        }
    }

    /// The display was refreshed.
    ///
    /// # Returns
    ///
    /// Whether it is worth telling the next time.
    pub(crate) fn refreshed(&self) -> bool {
        let asked = self.asked.take().is_some();
        if asked {
            self.granted.set(true);
        }
        // One without a request may only mean that drawing took longer.
        !self.spare.replace(!asked) || asked
    }

    /// Whether a frame can be drawn that [`take`](Self::take) was not told of.
    pub(crate) fn is_granted(&self) -> bool {
        self.granted.get()
    }

    /// Take the permission to draw one frame, if there is one.
    pub(crate) fn take(&self, now: Instant) -> bool {
        if self.patience(now).is_some_and(|left| left.is_zero()) {
            self.asked.set(None);
            return true;
        }
        self.granted.take()
    }

    /// How long to wait for the display before asking [`take`](Self::take).
    pub(crate) fn patience(&self, now: Instant) -> Option<Duration> {
        let asked = self.asked.get()?;
        Some(PATIENCE.saturating_sub(now.saturating_duration_since(asked)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH: Duration = Duration::from_micros(16_667);

    /// Draw frames that take `work` for a second. Returns how many were drawn
    /// and how many at most waited to be shown.
    fn draw(work: Duration) -> (u32, i32) {
        let pacing = FramePacing::new();
        let start = Instant::now();
        let end = start + Duration::from_secs(1);
        let (mut now, mut refresh) = (start, start + REFRESH);
        let (mut frames, mut queue, mut longest) = (0, 0, 0);
        pacing.ask(now);
        while now < end {
            if pacing.take(now) {
                now += work;
                while refresh <= now {
                    queue = 0.max(queue - 1);
                    pacing.refreshed();
                    refresh += REFRESH;
                }
                (frames, queue) = (frames + 1, queue + 1);
                longest = longest.max(queue);
                pacing.ask(now);
            } else {
                now = refresh;
                queue = 0.max(queue - 1);
                pacing.refreshed();
                refresh += REFRESH;
            }
        }
        (frames, longest)
    }

    #[test]
    fn frames_follow_the_display_and_do_not_pile_up() {
        let (frames, queue) = draw(Duration::from_millis(4));
        assert!((59..=62).contains(&frames), "{frames}");
        assert!(queue <= 2, "{queue}");
    }

    #[test]
    fn a_slow_frame_does_not_wait_for_another_refresh() {
        let (frames, queue) = draw(Duration::from_millis(20));
        assert!((48..=51).contains(&frames), "not only 30: {frames}");
        assert!(queue <= 2, "{queue}");
    }

    #[test]
    fn the_display_is_left_alone_while_nothing_is_drawn() {
        let (pacing, now) = (FramePacing::new(), Instant::now());
        pacing.ask(now);
        assert!(pacing.take(now), "the first frame waits for nothing");
        pacing.ask(now);
        assert!(!pacing.take(now));
        assert!(pacing.refreshed());
        assert!(pacing.is_granted() && pacing.take(now) && !pacing.take(now));
        assert!(pacing.refreshed(), "it may be late");
        assert!(!pacing.refreshed());
        assert_eq!(pacing.patience(now), None);
    }

    #[test]
    fn a_window_that_is_not_shown_is_drawn_now_and_then() {
        let (pacing, now) = (FramePacing::new(), Instant::now());
        pacing.ask(now);
        pacing.take(now);
        pacing.ask(now);
        assert_eq!(pacing.patience(now), Some(PATIENCE));
        assert!(!pacing.take(now + PATIENCE / 2));
        assert!(pacing.take(now + PATIENCE));
        assert!(!pacing.take(now + PATIENCE * 2), "only once");
    }
}
