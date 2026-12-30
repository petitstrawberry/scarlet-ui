//! Work that runs on the application's UI thread: timers and results handed
//! over from other threads.
//!
//! The runner sleeps until the earliest deadline, so a timer needs no thread
//! and costs nothing while it waits.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use core::time::Duration;

use crate::clock::Instant;
use crate::os::Mutex;

/// Shortest period of a repeating timer, so that none can occupy the runner.
const MIN_INTERVAL: Duration = Duration::from_millis(1);

#[cfg(not(test))]
fn now() -> Instant {
    Instant::now()
}

/// The time on this test thread, which stands still once a test has set it.
#[cfg(test)]
fn now() -> Instant {
    test_clock::NOW.get().unwrap_or_else(Instant::now)
}

/// Lets tests decide how much time passes, whatever the machine is busy with.
#[cfg(test)]
pub(crate) mod test_clock {
    use super::{Duration, Instant};

    std::thread_local! {
        pub(super) static NOW: core::cell::Cell<Option<Instant>> =
            const { core::cell::Cell::new(None) };
    }

    /// Stop the time of the timers on this thread, or move it on.
    pub(crate) fn advance(by: Duration) {
        NOW.set(Some(super::now() + by));
    }
}

type Work = Box<dyn FnOnce() + Send>;

enum Callback {
    Once(Work),
    Every(Duration, Box<dyn FnMut() + Send>),
}

struct Entry {
    id: usize,
    started: Instant,
    /// Time from `started` until the callback is due.
    delay: Duration,
    cancelled: Arc<AtomicBool>,
    callback: Callback,
}

impl Entry {
    fn remaining(&self, now: Instant) -> Duration {
        self.delay.saturating_sub(now.duration_since(self.started))
    }

    fn overdue(&self, now: Instant) -> Duration {
        now.duration_since(self.started).saturating_sub(self.delay)
    }
}

struct Schedule {
    work: Mutex<Vec<Work>>,
    timers: Mutex<Vec<Entry>>,
    next_id: AtomicUsize,
}

impl Schedule {
    const fn new() -> Self {
        Self {
            work: Mutex::new(Vec::new()),
            timers: Mutex::new(Vec::new()),
            next_id: AtomicUsize::new(0),
        }
    }

    fn start(&'static self, delay: Duration, callback: Callback) -> TimerHandle {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.timers.lock().push(Entry {
            id,
            started: now(),
            delay,
            cancelled: Arc::clone(&cancelled),
            callback,
        });
        // The runner may be waiting for a later deadline.
        crate::activity::wake_application();
        TimerHandle {
            registration: Arc::new(Registration {
                schedule: self,
                id,
                cancelled,
                detached: AtomicBool::new(false),
            }),
        }
    }

    fn cancel(&self, id: usize) {
        let entry = {
            let mut timers = self.timers.lock();
            timers
                .iter()
                .position(|entry| entry.id == id)
                .map(|index| timers.swap_remove(index))
        };
        // A callback may own other handles, which take the lock when dropped.
        drop(entry);
    }

    fn run_due(&self) {
        // Work queued from here on belongs to the next cycle, which lets the
        // runner handle events in between.
        let work = core::mem::take(&mut *self.work.lock());
        for work in work {
            work();
        }

        let now = now();
        let mut due = {
            let mut timers = self.timers.lock();
            let (due, waiting) = core::mem::take(&mut *timers)
                .into_iter()
                .partition::<Vec<_>, _>(|entry| entry.remaining(now).is_zero());
            *timers = waiting;
            due
        };
        due.sort_by_key(|entry| (core::cmp::Reverse(entry.overdue(now)), entry.id));
        for mut entry in due {
            // An earlier callback may have cancelled this one.
            if entry.cancelled.load(Ordering::SeqCst) {
                continue;
            }
            let (interval, mut callback) = match entry.callback {
                Callback::Once(callback) => {
                    callback();
                    continue;
                }
                Callback::Every(interval, callback) => (interval, callback),
            };
            // Keep the phase, but do not make up for missed periods.
            let overdue = now
                .duration_since(entry.started)
                .saturating_sub(entry.delay);
            if overdue < interval {
                entry.delay += interval;
            } else {
                entry.started = now;
                entry.delay = interval;
            }
            callback();
            entry.callback = Callback::Every(interval, callback);
            let mut timers = self.timers.lock();
            // `cancel` sets the flag before it takes the lock.
            if !entry.cancelled.load(Ordering::SeqCst) {
                timers.push(entry);
                continue;
            }
            // As in `cancel`, drop the callback without holding the lock.
            drop(timers);
            drop(entry);
        }
    }

    fn next_due(&self) -> Option<Duration> {
        let timers = self.timers.lock();
        if timers.is_empty() {
            return None;
        }
        let now = now();
        timers.iter().map(|entry| entry.remaining(now)).min()
    }
}

struct Registration {
    schedule: &'static Schedule,
    id: usize,
    cancelled: Arc<AtomicBool>,
    detached: AtomicBool,
}

impl Registration {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.schedule.cancel(self.id);
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if !self.detached.load(Ordering::SeqCst) {
            self.cancel();
        }
    }
}

/// Keeps a timer started by [`after`] or [`every`] running.
///
/// The timer is cancelled when the last clone is dropped. Keep the handle with
/// the data the callback works on, such as in a [`State`](crate::State), or
/// call [`Self::detach`].
///
/// A callback that owns its own handle keeps itself alive. That does not matter
/// for [`after`], which drops the callback once it has run.
#[derive(Clone)]
#[must_use = "dropping the handle cancels the timer"]
pub struct TimerHandle {
    registration: Arc<Registration>,
}

impl TimerHandle {
    /// Stop the timer. Has no effect once a one-shot timer has run.
    ///
    /// When called on another thread, a callback that is already running
    /// finishes.
    pub fn cancel(&self) {
        self.registration.cancel();
    }

    /// Let the timer run without a handle, for as long as the application does.
    pub fn detach(self) {
        self.registration.detached.store(true, Ordering::SeqCst);
    }
}

impl core::fmt::Debug for TimerHandle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("TimerHandle")
            .field(&self.registration.id)
            .finish()
    }
}

#[cfg(not(test))]
fn current() -> &'static Schedule {
    static SCHEDULE: Schedule = Schedule::new();
    &SCHEDULE
}

/// Unit tests run in parallel, so each test thread observes only itself.
#[cfg(test)]
fn current() -> &'static Schedule {
    std::thread_local! {
        static SCHEDULE: &'static Schedule = Box::leak(Box::new(Schedule::new()));
    }
    SCHEDULE.with(|schedule| *schedule)
}

/// Run everything that is due. Called by the runner once per cycle.
pub(crate) fn run_due() {
    current().run_due();
}

/// Time until the next timer is due.
pub(crate) fn next_due() -> Option<Duration> {
    current().next_due()
}

/// Run `callback` once on the UI thread when `delay` has passed.
///
/// Can be called from any thread, and before the application runs. The callback
/// must not block. It runs late if the UI thread is busy, but never early.
///
/// Replacing a stored handle restarts the wait, which makes a debounce:
///
/// ```no_run
/// # use scarlet_ui_core::{State, TimerHandle, after};
/// # use core::time::Duration;
/// # fn example(search_timer: State<Option<TimerHandle>>, search: impl FnOnce() + Send + 'static) {
/// search_timer.set(Some(after(Duration::from_millis(180), search)));
/// # }
/// ```
pub fn after(delay: Duration, callback: impl FnOnce() + Send + 'static) -> TimerHandle {
    current().start(delay, Callback::Once(Box::new(callback)))
}

/// Run `callback` on the UI thread each time `interval` has passed.
///
/// The first run is one interval from now. Periods that the UI thread was too
/// busy to serve are skipped. Otherwise this behaves like [`after`].
///
/// To draw every frame, change the content from
/// [`Application::on_frame_presented`](crate::Application::on_frame_presented)
/// instead. That follows the display and stops while the window is hidden.
pub fn every(interval: Duration, callback: impl FnMut() + Send + 'static) -> TimerHandle {
    let interval = interval.max(MIN_INTERVAL);
    current().start(interval, Callback::Every(interval, Box::new(callback)))
}

/// Run `work` on the UI thread in the runner's next cycle.
///
/// Use this to hand a result over from another thread. Work runs in the order
/// it was queued, before the windows are updated, and must not block. Work that
/// is still queued when the application exits does not run.
///
/// ```no_run
/// # use scarlet_ui_core::{State, run_on_ui_thread};
/// # fn load() -> String { String::new() }
/// # fn example(text: State<String>, busy: State<bool>) {
/// std::thread::spawn(move || {
///     let loaded = load();
///     run_on_ui_thread(move || {
///         text.set(loaded);
///         busy.set(false);
///     });
/// });
/// # }
/// ```
pub fn run_on_ui_thread(work: impl FnOnce() + Send + 'static) {
    UiThread::current().run(work);
}

/// Where work for the UI thread goes, found on a thread that belongs to it.
///
/// There is only one place, except that each unit test has its own.
#[derive(Clone, Copy)]
pub(crate) struct UiThread(&'static Schedule);

impl UiThread {
    pub(crate) fn current() -> Self {
        Self(current())
    }

    /// See [`run_on_ui_thread`].
    pub(crate) fn run(self, work: impl FnOnce() + Send + 'static) {
        self.0.work.lock().push(Box::new(work));
        crate::activity::wake_application();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use std::thread::sleep;

    const STEP: Duration = Duration::from_millis(20);

    fn log() -> (
        Arc<std::sync::Mutex<Vec<u32>>>,
        impl Fn(u32) -> Work + Clone,
    ) {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let writer = Arc::clone(&log);
        (log, move |value| {
            let log = Arc::clone(&writer);
            Box::new(move || log.lock().unwrap().push(value))
        })
    }

    #[test]
    fn after_runs_once_and_not_early() {
        let (log, push) = log();
        let timer = after(STEP, push(1));
        run_due();
        assert!(log.lock().unwrap().is_empty());
        assert!(next_due().unwrap() <= STEP);
        sleep(STEP);
        assert_eq!(next_due(), Some(Duration::ZERO));
        run_due();
        run_due();
        assert_eq!(*log.lock().unwrap(), [1]);
        assert_eq!(next_due(), None);
        timer.cancel();
    }

    #[test]
    fn dropping_the_last_handle_cancels_unless_detached() {
        let (log, push) = log();
        let first = after(Duration::ZERO, push(1));
        let clone = first.clone();
        drop(first);
        drop(after(Duration::ZERO, push(2)));
        after(Duration::ZERO, push(3)).detach();
        let cancelled = after(Duration::ZERO, push(4));
        cancelled.cancel();
        run_due();
        assert_eq!(*log.lock().unwrap(), [1, 3]);
        drop(clone);
    }

    #[test]
    fn every_repeats_without_catching_up() {
        let (log, push) = log();
        let timer = every(STEP, move || push(1)());
        sleep(STEP * 4);
        run_due();
        run_due();
        assert_eq!(log.lock().unwrap().len(), 1, "missed periods are skipped");
        let next = next_due().unwrap();
        assert!(next > Duration::ZERO && next <= STEP);
        sleep(STEP);
        run_due();
        assert_eq!(log.lock().unwrap().len(), 2);
        drop(timer);
        assert_eq!(next_due(), None);
    }

    #[test]
    fn a_zero_interval_does_not_occupy_the_runner() {
        every(Duration::ZERO, || {}).detach();
        assert!(next_due().unwrap() > Duration::ZERO);
    }

    #[test]
    fn a_callback_can_replace_and_cancel_timers() {
        let (log, push) = log();
        // The first due callback cancels the second one.
        let second = Arc::new(std::sync::Mutex::new(None::<TimerHandle>));
        let cancel = Arc::clone(&second);
        let run = push(1);
        let first = after(Duration::ZERO, move || {
            run();
            cancel.lock().unwrap().take();
        });
        *second.lock().unwrap() = Some(after(Duration::ZERO, push(2)));
        run_due();
        assert_eq!(*log.lock().unwrap(), [1]);
        drop(first);

        // A repeating timer stops itself, and one started here runs later.
        let own = Arc::new(std::sync::Mutex::new(None::<TimerHandle>));
        let stop = Arc::clone(&own);
        let next = push(4);
        let run = push(3);
        let mut next = Some(next);
        let mut run = Some(run);
        *own.lock().unwrap() = Some(every(MIN_INTERVAL, move || {
            run.take().expect("runs only once")();
            stop.lock().unwrap().take();
            after(Duration::ZERO, next.take().unwrap()).detach();
        }));
        sleep(MIN_INTERVAL);
        run_due();
        assert_eq!(*log.lock().unwrap(), [1, 3]);
        run_due();
        assert_eq!(*log.lock().unwrap(), [1, 3, 4]);
        assert_eq!(next_due(), None);
    }

    #[test]
    fn dropping_a_callback_may_drop_other_handles() {
        let inner = after(Duration::from_secs(60), || {});
        let outer = after(Duration::from_secs(60), move || drop(inner));
        drop(outer);
        assert_eq!(next_due(), None);
    }

    #[test]
    fn work_runs_in_order_and_requeued_work_waits_a_cycle() {
        let (log, push) = log();
        let again = push(3);
        run_on_ui_thread(push(1));
        run_on_ui_thread(move || run_on_ui_thread(again));
        run_on_ui_thread(push(2));
        run_due();
        assert_eq!(*log.lock().unwrap(), [1, 2]);
        run_due();
        assert_eq!(*log.lock().unwrap(), [1, 2, 3]);
    }

    #[test]
    fn overdue_timers_run_in_deadline_order() {
        let (log, push) = log();
        let handles = vec![
            after(STEP * 3, push(3)),
            after(STEP, push(1)),
            after(STEP * 2, push(2)),
        ];
        sleep(STEP * 3);
        run_due();
        assert_eq!(*log.lock().unwrap(), [1, 2, 3]);
        drop(handles);
    }
}
