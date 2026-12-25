//! Tells a waiting application runner that something it reads has changed.
//!
//! The runner compares a generation counter between cycles. Everything that
//! can change what the next cycle does without a platform event advances it.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::application::ApplicationWaker;
use crate::os::Mutex;

struct Activity {
    generation: AtomicUsize,
    /// Whether `parked` may hold a runner. Lets a change made while every
    /// runner is awake skip the lock.
    any_parked: AtomicBool,
    parked: Mutex<Vec<(usize, ApplicationWaker)>>,
    next_id: AtomicUsize,
}

impl Activity {
    const fn new() -> Self {
        Self {
            generation: AtomicUsize::new(0),
            any_parked: AtomicBool::new(false),
            parked: Mutex::new(Vec::new()),
            next_id: AtomicUsize::new(0),
        }
    }

    fn generation(&self) -> usize {
        self.generation.load(Ordering::SeqCst)
    }

    /// Either this sees the runner that `park` registered, or `park` sees the
    /// new generation.
    fn wake(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if !self.any_parked.load(Ordering::SeqCst) {
            return;
        }
        // Each runner needs one wake per wait. Taking the list also keeps a
        // platform wake from running under this lock.
        let parked = {
            let mut parked = self.parked.lock();
            self.any_parked.store(false, Ordering::SeqCst);
            core::mem::take(&mut *parked)
        };
        for (_, waker) in parked {
            waker.wake();
        }
    }

    fn park(&'static self, waker: ApplicationWaker, seen: usize) -> Option<Parked> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut parked = self.parked.lock();
            parked.push((id, waker));
            self.any_parked.store(true, Ordering::SeqCst);
        }
        let registration = Parked { activity: self, id };
        (self.generation() == seen).then_some(registration)
    }
}

/// Keeps a runner registered for a wake while it waits.
pub(crate) struct Parked {
    activity: &'static Activity,
    id: usize,
}

impl Drop for Parked {
    fn drop(&mut self) {
        let mut parked = self.activity.parked.lock();
        parked.retain(|(id, _)| *id != self.id);
        self.activity
            .any_parked
            .store(!parked.is_empty(), Ordering::SeqCst);
    }
}

#[cfg(not(test))]
fn current() -> &'static Activity {
    static ACTIVITY: Activity = Activity::new();
    &ACTIVITY
}

/// Unit tests run in parallel, so each test thread observes only itself.
#[cfg(test)]
fn current() -> &'static Activity {
    std::thread_local! {
        static ACTIVITY: &'static Activity = std::boxed::Box::leak(std::boxed::Box::new(Activity::new()));
    }
    ACTIVITY.with(|activity| *activity)
}

pub(crate) fn generation() -> usize {
    current().generation()
}

/// Register a runner that is about to wait. Returns `None` if anything has
/// changed since the runner read the generation `seen`.
pub(crate) fn park(waker: ApplicationWaker, seen: usize) -> Option<Parked> {
    current().park(waker, seen)
}

/// Make the application runner run its next cycle promptly, from any thread.
///
/// Call this after changing data that `Application::on_idle` or
/// `Application::on_window_sync` reads, if the application returns `false` from
/// [`Application::needs_idle_ticks`](crate::Application::needs_idle_ticks).
/// Changes to a [`State`](crate::State), window commands, file dialogs and
/// clipboard results do this themselves.
///
/// A call made before the runner starts, or while it is busy, is not lost.
/// Calls may be coalesced, so a cycle must handle everything that is ready.
pub fn wake_application() {
    current().wake();
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::boxed::Box;
    use alloc::sync::Arc;

    fn fixture() -> (&'static Activity, Arc<AtomicUsize>, ApplicationWaker) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&wakes);
        let waker = ApplicationWaker::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        (Box::leak(Box::new(Activity::new())), wakes, waker)
    }

    #[test]
    fn a_change_wakes_a_parked_runner_once() {
        let (activity, wakes, waker) = fixture();
        let parked = activity.park(waker.clone(), activity.generation());
        assert!(parked.is_some());
        activity.wake();
        activity.wake();
        assert_eq!(wakes.load(Ordering::SeqCst), 1);

        drop(parked);
        let parked = activity.park(waker, activity.generation());
        drop(parked);
        activity.wake();
        assert_eq!(wakes.load(Ordering::SeqCst), 1, "no runner is waiting");
    }

    #[test]
    fn a_change_before_parking_refuses_the_wait() {
        let (activity, wakes, waker) = fixture();
        let seen = activity.generation();
        activity.wake();
        assert!(activity.park(waker, seen).is_none());
        activity.wake();
        assert_eq!(wakes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_racing_change_is_never_missed() {
        for _ in 0..2_000 {
            let (activity, wakes, waker) = fixture();
            let seen = activity.generation();
            let writer = std::thread::spawn(move || activity.wake());
            let parked = activity.park(waker, seen);
            writer.join().unwrap();
            assert!(parked.is_none() || wakes.load(Ordering::SeqCst) == 1);
        }
    }
}
