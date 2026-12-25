//! Window-bound, asynchronous access to the real platform text clipboard.
use crate::os::Mutex;
use alloc::{string::String, sync::Arc};
use core::{
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

pub const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    Unsupported,
    AccessDenied,
    TooLarge,
    Busy,
    Unavailable(String),
}
impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("Desktop clipboard is unavailable on this backend"),
            Self::AccessDenied => f.write_str("Focus this window to access the clipboard"),
            Self::TooLarge => f.write_str("Clipboard text exceeds 256 KiB"),
            Self::Busy => f.write_str("A clipboard operation is already pending"),
            Self::Unavailable(reason) => write!(f, "Clipboard unavailable: {reason}"),
        }
    }
}

/// Backend implementation. Methods execute on a worker, never the event loop.
/// Each call must have a bounded wait and revalidate owner access where applicable.
pub trait ClipboardProvider: Send + Sync + 'static {
    fn read_text(&self) -> Result<Option<String>, ClipboardError>;
    fn write_text(&self, text: &str) -> Result<(), ClipboardError>;
}

/// Standard editing commands shared by text widgets and their context menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEditAction {
    Copy,
    Cut,
    Paste,
    SelectAll,
}

/// A retained editor snapshot used to reject stale asynchronous edits.
#[derive(Clone)]
pub struct TextEditState {
    pub document: crate::views::TextDocument,
    pub selection: crate::views::TextSelection,
    pub composing: bool,
    /// Explicit TextView callbacks take precedence over the platform clipboard.
    pub custom_copy: bool,
    pub custom_paste: bool,
}

impl TextEditState {
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.document.same_revision(&other.document)
            && self.selection == other.selection
            && !self.composing
            && !other.composing
            && self.custom_copy == other.custom_copy
            && self.custom_paste == other.custom_paste
    }
}

struct Shared {
    provider: Arc<dyn ClipboardProvider>,
    busy: AtomicBool,
}
/// Cloneable service obtained from a live platform window. Clones share one
/// in-flight operation limit. A closed native window loses authorization.
#[derive(Clone)]
pub struct TextClipboard {
    shared: Arc<Shared>,
}
impl TextClipboard {
    pub fn new(provider: impl ClipboardProvider) -> Self {
        Self {
            shared: Arc::new(Shared {
                provider: Arc::new(provider),
                busy: AtomicBool::new(false),
            }),
        }
    }
    pub fn read_text(&self) -> ClipboardHandle<Option<String>> {
        self.start(|provider| {
            let text = provider.read_text()?;
            if text
                .as_ref()
                .is_some_and(|text| text.len() > MAX_TEXT_BYTES)
            {
                return Err(ClipboardError::TooLarge);
            }
            Ok(text)
        })
    }
    pub fn write_text(&self, text: String) -> ClipboardHandle<()> {
        if text.len() > MAX_TEXT_BYTES {
            return ClipboardHandle::ready(Err(ClipboardError::TooLarge));
        }
        self.start(move |provider| provider.write_text(&text))
    }
    fn start<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&dyn ClipboardProvider) -> Result<T, ClipboardError> + Send + 'static,
    ) -> ClipboardHandle<T> {
        if self
            .shared
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return ClipboardHandle::ready(Err(ClipboardError::Busy));
        }
        let shared = self.shared.clone();
        let handle = ClipboardHandle::pending();
        let completion = handle.result.clone();
        let task = move || {
            struct Release(Arc<Shared>);
            impl Drop for Release {
                fn drop(&mut self) {
                    self.0.busy.store(false, Ordering::Release);
                }
            }
            let release = Release(shared);
            #[cfg(feature = "std")]
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                operation(release.0.provider.as_ref())
            }))
            .unwrap_or_else(|_| {
                Err(ClipboardError::Unavailable(
                    "clipboard provider failed".into(),
                ))
            });
            #[cfg(not(feature = "std"))]
            let result = operation(release.0.provider.as_ref());
            // Publish readiness only after the service can accept the next op.
            drop(release);
            complete(&completion, result);
        };
        #[cfg(feature = "std")]
        let started = std::thread::Builder::new()
            .name("text-clipboard".into())
            .spawn(task)
            .map(|thread| drop(thread))
            .map_err(|_| ());
        #[cfg(not(feature = "std"))]
        let started = scarlet_std::thread::Builder::new()
            .spawn(task)
            .map(|thread| drop(thread))
            .map_err(|_| ());
        if started.is_err() {
            self.shared.busy.store(false, Ordering::Release);
            complete(
                &handle.result,
                Err(ClipboardError::Unavailable(
                    "could not start clipboard worker".into(),
                )),
            );
        }
        handle
    }
}

enum Completion<T> {
    Pending,
    Callback(alloc::boxed::Box<dyn FnOnce(Result<T, ClipboardError>) + Send>),
    Ready(Result<T, ClipboardError>),
    Taken,
}

fn complete<T: Send + 'static>(
    completion: &Mutex<Completion<T>>,
    result: Result<T, ClipboardError>,
) {
    let callback = {
        let mut completion = completion.lock();
        match core::mem::replace(&mut *completion, Completion::Taken) {
            Completion::Callback(callback) => callback,
            _ => {
                *completion = Completion::Ready(result);
                drop(completion);
                // Text widgets take the result in the next cycle.
                crate::activity::wake_application();
                return;
            }
        }
    };
    crate::schedule::run_on_ui_thread(move || callback(result));
}

/// The result of a clipboard operation. Receive it with [`Self::on_complete`].
/// Dropping the handle discards its eventual result; an already sent write is
/// not cancelled or rolled back.
#[must_use = "dropping the handle discards the result"]
pub struct ClipboardHandle<T> {
    result: Arc<Mutex<Completion<T>>>,
}
impl<T> ClipboardHandle<T> {
    fn pending() -> Self {
        Self {
            result: Arc::new(Mutex::new(Completion::Pending)),
        }
    }
    fn ready(result: Result<T, ClipboardError>) -> Self {
        crate::activity::wake_application();
        Self {
            result: Arc::new(Mutex::new(Completion::Ready(result))),
        }
    }
    /// Take the result if the operation has finished.
    pub fn try_take(&self) -> Option<Result<T, ClipboardError>> {
        let mut completion = self.result.lock();
        match core::mem::replace(&mut *completion, Completion::Taken) {
            Completion::Ready(result) => Some(result),
            other => {
                *completion = other;
                None
            }
        }
    }
}
impl<T: Send + 'static> ClipboardHandle<T> {
    /// Run `callback` on the UI thread once the operation has finished.
    ///
    /// The callback always runs in a later runner cycle, even if the result is
    /// ready already. It does not run if the application exits first.
    pub fn on_complete(self, callback: impl FnOnce(Result<T, ClipboardError>) + Send + 'static) {
        let result = {
            let mut completion = self.result.lock();
            match core::mem::replace(&mut *completion, Completion::Taken) {
                Completion::Ready(result) => result,
                Completion::Taken => return,
                _ => {
                    *completion = Completion::Callback(alloc::boxed::Box::new(callback));
                    return;
                }
            }
        };
        crate::schedule::run_on_ui_thread(move || callback(result));
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use std::sync::{Barrier, atomic::AtomicUsize};
    struct Failing;
    impl ClipboardProvider for Failing {
        fn read_text(&self) -> Result<Option<String>, ClipboardError> {
            panic!("provider failure");
        }
        fn write_text(&self, _: &str) -> Result<(), ClipboardError> {
            Ok(())
        }
    }
    #[test]
    fn provider_panic_completes_with_error_and_releases_busy() {
        let clipboard = TextClipboard::new(Failing);
        let task = clipboard.read_text();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(result) = task.try_take() {
                assert!(matches!(result, Err(ClipboardError::Unavailable(_))));
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(!clipboard.shared.busy.load(Ordering::Acquire));
    }
    struct Blocked {
        gate: Arc<Barrier>,
        writes: Arc<AtomicUsize>,
    }
    impl ClipboardProvider for Blocked {
        fn read_text(&self) -> Result<Option<String>, ClipboardError> {
            self.gate.wait();
            Ok(Some("日本 👩‍💻".into()))
        }
        fn write_text(&self, _: &str) -> Result<(), ClipboardError> {
            self.writes.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }
    #[test]
    fn worker_is_nonblocking_busy_is_bounded_and_oversize_never_writes() {
        let gate = Arc::new(Barrier::new(2));
        let writes = Arc::new(AtomicUsize::new(0));
        let clipboard = TextClipboard::new(Blocked {
            gate: gate.clone(),
            writes: writes.clone(),
        });
        let read = clipboard.read_text();
        assert!(read.try_take().is_none());
        assert_eq!(
            clipboard.clone().write_text("x".into()).try_take(),
            Some(Err(ClipboardError::Busy))
        );
        assert_eq!(
            clipboard
                .write_text("x".repeat(MAX_TEXT_BYTES + 1))
                .try_take(),
            Some(Err(ClipboardError::TooLarge))
        );
        assert_eq!(writes.load(Ordering::Relaxed), 0);
        gate.wait();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(result) = read.try_take() {
                assert_eq!(result.unwrap(), Some("日本 👩‍💻".into()));
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(read.try_take().is_none());
    }

    #[test]
    fn a_callback_receives_an_early_and_a_late_result_on_the_ui_thread() {
        let results = Arc::new(std::sync::Mutex::new(std::vec::Vec::new()));
        let record = |name: &'static str| {
            let log = results.clone();
            move |result: Result<(), ClipboardError>| log.lock().unwrap().push((name, result))
        };
        ClipboardHandle::ready(Err(ClipboardError::Busy)).on_complete(record("early"));
        let late = ClipboardHandle::pending();
        let completion = late.result.clone();
        late.on_complete(record("late"));
        assert!(results.lock().unwrap().is_empty(), "not on this stack");
        crate::schedule::run_due();
        assert_eq!(
            *results.lock().unwrap(),
            [("early", Err(ClipboardError::Busy))]
        );
        complete(&completion, Ok(()));
        crate::schedule::run_due();
        assert_eq!(results.lock().unwrap().last(), Some(&("late", Ok(()))));

        let taken = ClipboardHandle::ready(Ok(()));
        assert_eq!(taken.try_take(), Some(Ok(())));
        taken.on_complete(record("taken"));
        crate::schedule::run_due();
        assert_eq!(results.lock().unwrap().len(), 2);
    }
}
