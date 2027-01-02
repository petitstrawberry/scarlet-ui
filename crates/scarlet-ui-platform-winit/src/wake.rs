//! Waking an event loop that waits because nothing is due.
//!
//! The loop waits for the system without a limit. So everything that can give
//! the application work has to be an event of a window, to be due at a time
//! that `WinitEventState::due_at` tells, or to end up in [`Wake::wake`].
use scarlet_ui_core::ApplicationWaker;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The longest wait that is asked of the system. Not each of them can count
/// further, and looking once a day costs nothing.
const LONGEST_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// Wakes the event loop from any thread, before it runs and after it is gone.
#[derive(Clone)]
pub(crate) struct Wake {
    send: Arc<dyn Fn() + Send + Sync>,
    /// The loop has not taken the last wake yet, so another one adds nothing.
    /// Windows drops messages, also those of the user, if too many pile up.
    is_sent: Arc<AtomicBool>,
}

impl Wake {
    /// `send` hands an event to the loop, which has to call
    /// [`received`](Self::received) when it gets it.
    pub(crate) fn new(send: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            send: Arc::new(send),
            is_sent: Arc::default(),
        }
    }

    pub(crate) fn wake(&self) {
        if !self.is_sent.swap(true, Ordering::SeqCst) {
            (self.send)();
        }
    }

    /// The loop got a wake, or begins a cycle that sees what led to one. What
    /// comes up from now on sends another one, also if the system lost the last.
    pub(crate) fn received(&self) {
        self.is_sent.store(false, Ordering::SeqCst);
    }

    pub(crate) fn waker(&self) -> ApplicationWaker {
        let wake = self.clone();
        ApplicationWaker::new(move || wake.wake())
    }
}

/// How long the loop waits if nothing is due for `delay` but something of the
/// windows at `due`. `None` waits for as long as it takes.
pub(crate) fn limit(delay: Duration, due: Option<Instant>, now: Instant) -> Option<Duration> {
    let due = due.map_or(Duration::MAX, |due| due.saturating_duration_since(now));
    let wait = delay.min(due);
    (wait != Duration::MAX).then(|| wait.min(LONGEST_WAIT))
}

/// When to look for events on X11 although the connection tells of none.
///
/// Until a frame is shown, a thread of the graphics driver can wait for that on
/// the connection of the window. It reads whatever comes, and leaves the events
/// of the window in a queue where only a look finds them. Usually that is over
/// after a refresh of the display, and later for a window that cannot be seen.
/// The looks get rarer with time and end after [`PRESENTING`].
pub(crate) fn next_look(presented: Instant, now: Instant) -> Option<Instant> {
    const PRESENTING: Duration = Duration::from_secs(1);
    const SOON: Duration = Duration::from_millis(16);
    let age = now.saturating_duration_since(presented);
    (age < PRESENTING).then(|| now + SOON.max(age / 2))
}

/// When the loop goes round once more, after a cycle that had something to do.
///
/// `look` is what the last cycle was told, `has_news` whether an event came since
/// then, and `delay` how long this cycle can wait. The system can send the loop
/// round for no reason at all. Such a cycle must not ask for another one, or the
/// two keep each other going and the loop never rests.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn look_again(
    look: Option<Instant>,
    has_news: bool,
    delay: Duration,
    now: Instant,
) -> Option<Instant> {
    const SOON: Duration = Duration::from_millis(16);
    if has_news || delay <= SOON {
        Some(now + SOON)
    } else {
        look.filter(|look| *look > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn a_flood_of_wakes_sends_one_event_for_each_that_is_received() {
        let sent = Arc::new(AtomicUsize::new(0));
        let count = sent.clone();
        let wake = Wake::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let waker = wake.waker();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| (0..1000).for_each(|_| waker.wake()));
            }
        });
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        wake.received();
        waker.wake();
        assert_eq!(sent.load(Ordering::SeqCst), 2, "a later change is told");
    }

    #[test]
    fn the_loop_waits_exactly_as_long_as_nothing_is_due() {
        let now = Instant::now();
        let second = Duration::from_secs(1);
        assert_eq!(limit(Duration::MAX, None, now), None);
        assert_eq!(limit(second, None, now), Some(second));
        assert_eq!(limit(Duration::MAX, Some(now + second), now), Some(second));
        assert_eq!(limit(second, Some(now + second * 2), now), Some(second));
        // Due in the past.
        let later = now + second;
        assert_eq!(limit(second, Some(now), later), Some(Duration::ZERO));
        assert_eq!(limit(Duration::ZERO, None, now), Some(Duration::ZERO));
        // A timer that is due in centuries.
        let ages = Duration::from_secs(u64::MAX / 2);
        assert_eq!(limit(ages, None, now), Some(LONGEST_WAIT));
    }

    #[test]
    fn only_a_cycle_with_something_to_do_looks_again() {
        let (now, rest) = (Instant::now(), Duration::from_secs(30));
        let look = look_again(None, true, rest, now);
        assert!(look.is_some_and(|look| look > now), "after an event");
        assert!(look_again(None, false, Duration::ZERO, now).is_some());

        // A cycle before that time does not put it off.
        let early = now + Duration::from_millis(5);
        assert_eq!(look_again(look, false, rest, early), look);

        // Once it is over, rounds without a reason leave the loop at rest.
        let late = now + Duration::from_millis(20);
        let mut look = look_again(look, false, rest, late);
        for round in 0..3 {
            assert_eq!(look, None, "round {round}");
            look = look_again(look, false, rest, late);
        }
        assert!(look_again(None, true, rest, late).is_some());
    }

    #[test]
    fn looks_for_events_end_after_a_frame() {
        let presented = Instant::now();
        let (mut now, mut looks) = (presented, 0);
        while let Some(next) = next_look(presented, now) {
            let age = now - presented;
            assert!(next - now <= Duration::from_millis(16).max(age / 2));
            assert!(next > now);
            (now, looks) = (next, looks + 1);
        }
        assert!(looks <= 12, "{looks}");
    }
}
