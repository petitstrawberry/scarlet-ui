//! Notifications that the system shows outside of the application's windows.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::os::Mutex;
use crate::schedule::UiThread;

/// A message for the user that the system shows, also while the application is
/// in the background.
///
/// ```no_run
/// use scarlet_ui_core::Notification;
///
/// Notification::new("Export finished")
///     .body("holiday.mp4 is ready")
///     .show()
///     .on_complete(|shown| {
///         if let Err(reason) = shown {
///             println!("not shown: {reason}");
///         }
///     });
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notification {
    /// The first line.
    pub title: String,
    /// The text below it, which can be empty.
    pub body: String,
}

impl Notification {
    /// Create a notification with only a title.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: String::new(),
        }
    }

    /// Set the text below the title. It is shown as it is, without formatting.
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    /// Ask the system to show it.
    ///
    /// A browser asks the user for permission the first time. It does so only
    /// in answer to something the user did, so call this from a button.
    ///
    /// # Returns
    ///
    /// A receipt that tells whether it could be shown. It can be ignored.
    pub fn show(mut self) -> NotificationHandle {
        // No system takes these, and some would end the text there.
        self.title.retain(|c| c != '\0');
        self.body.retain(|c| c != '\0');
        let handle = NotificationHandle::new();
        requests().lock().push((self, handle.clone()));
        crate::activity::wake_application();
        handle
    }
}

/// Why a notification was not shown.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationError {
    /// This system has no notifications, or this build cannot use them.
    Unsupported(String),
    /// The user does not allow them.
    Denied,
    /// The system refused it for another reason.
    Platform(String),
}

impl core::fmt::Display for NotificationError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unsupported(reason) | Self::Platform(reason) => f.write_str(reason),
            Self::Denied => f.write_str("the user does not allow notifications"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for NotificationError {}

/// Whether the system took a notification to show it.
pub type NotificationResult = Result<(), NotificationError>;

type Callback = Box<dyn FnOnce(NotificationResult) + Send>;

enum Progress {
    Waiting(Option<Callback>),
    Finished(Option<NotificationResult>),
}

/// The receipt of a [`Notification`]. Clones share one result.
#[derive(Clone)]
pub struct NotificationHandle {
    progress: Arc<Mutex<Progress>>,
    ui: UiThread,
}

impl NotificationHandle {
    fn new() -> Self {
        Self {
            progress: Arc::new(Mutex::new(Progress::Waiting(None))),
            ui: UiThread::current(),
        }
    }

    /// Run `callback` on the UI thread once it is known whether the system
    /// shows the notification. This can take as long as the user needs to
    /// answer a question for permission.
    ///
    /// The callback runs in a later cycle of the application. It replaces an
    /// earlier one, and does not run if the result was taken already.
    pub fn on_complete(&self, callback: impl FnOnce(NotificationResult) + Send + 'static) {
        let result = match &mut *self.progress.lock() {
            Progress::Waiting(waiting) => {
                *waiting = Some(Box::new(callback));
                return;
            }
            Progress::Finished(result) => result.take(),
        };
        if let Some(result) = result {
            self.ui.run(move || callback(result));
        }
    }

    /// Take the result if it is known.
    pub fn take_result(&self) -> Option<NotificationResult> {
        match &mut *self.progress.lock() {
            Progress::Waiting(_) => None,
            Progress::Finished(result) => result.take(),
        }
    }

    /// Report the result, from any thread. For platform backends. Only the
    /// first report counts.
    pub fn complete(&self, result: NotificationResult) {
        let mut progress = self.progress.lock();
        let Progress::Waiting(callback) = &mut *progress else {
            return;
        };
        if let Some(callback) = callback.take() {
            *progress = Progress::Finished(None);
            drop(progress);
            self.ui.run(move || callback(result));
        } else {
            *progress = Progress::Finished(Some(result));
            drop(progress);
            crate::activity::wake_application();
        }
    }
}

type Requests = Mutex<Vec<(Notification, NotificationHandle)>>;

#[cfg(not(test))]
fn requests() -> &'static Requests {
    static REQUESTS: Requests = Mutex::new(Vec::new());
    &REQUESTS
}

/// Unit tests run in parallel, so each test thread observes only itself.
#[cfg(test)]
fn requests() -> &'static Requests {
    std::thread_local! {
        static REQUESTS: &'static Requests = Box::leak(Box::new(Mutex::new(Vec::new())));
    }
    REQUESTS.with(|requests| *requests)
}

pub(crate) fn take_requests() -> Vec<(Notification, NotificationHandle)> {
    core::mem::take(&mut *requests().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_result_is_given_once() {
        let handle = Notification::new("a\0b").body("c").show();
        let (notification, receipt) = take_requests().pop().unwrap();
        assert_eq!(notification, Notification::new("ab").body("c"));
        assert_eq!(handle.take_result(), None);
        receipt.complete(Err(NotificationError::Denied));
        receipt.complete(Ok(()));
        assert_eq!(handle.take_result(), Some(Err(NotificationError::Denied)));
        assert_eq!(handle.take_result(), None);
    }

    #[test]
    fn a_callback_runs_on_the_ui_thread() {
        for finished_first in [false, true] {
            let handle = Notification::new("a").show();
            let (_, receipt) = take_requests().pop().unwrap();
            let (sender, receiver) = mpsc::channel();
            let callback = move |result| {
                sender.send((std::thread::current().id(), result)).unwrap();
            };
            let finish = move || {
                std::thread::spawn(move || receipt.complete(Ok(())))
                    .join()
                    .unwrap()
            };
            if finished_first {
                finish();
                handle.on_complete(callback);
            } else {
                handle.on_complete(callback);
                finish();
            }
            assert!(receiver.try_recv().is_err());
            crate::schedule::run_due();
            let here = std::thread::current().id();
            assert_eq!(receiver.try_recv(), Ok((here, Ok(()))));
        }
    }
}
