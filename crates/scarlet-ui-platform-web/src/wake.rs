//! Waking a page that rests because nothing on it changes.
//!
//! A frame is asked for only when there is something to do. So everything that
//! can give the application work has to end up in [`wake`].
use crate::{FrameLoop, canvas_size, scale_milli, schedule_frame, tick_now};
use scarlet_ui_core::ApplicationWaker;
use std::{cell::RefCell, collections::BTreeMap, rc::Weak, time::Duration};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{HtmlCanvasElement, MediaQueryList, ResizeObserver};

pub(crate) type Runner = Weak<RefCell<FrameLoop>>;

/// What is due sooner than this waits for the next frame instead of a timer.
pub(crate) const SHORTEST_REST: Duration = Duration::from_millis(17);

/// Handle what has come up in the next frame.
pub(crate) fn wake(runner: &Runner) {
    if let Some(state) = runner.upgrade() {
        schedule_frame(&state);
    }
}

std::thread_local! {
    /// The applications of this page, by the address of their loop. A handle to
    /// wake one can be sent to other threads, which a loop cannot.
    static RUNNERS: RefCell<BTreeMap<usize, Runner>> = const { RefCell::new(BTreeMap::new()) };
}

/// With threads, a change can come from one that cannot ask the page for a
/// frame. There is no handle then, and the runner looks for changes itself.
pub(crate) fn waker(runner: &Runner) -> Option<ApplicationWaker> {
    if cfg!(target_feature = "atomics") {
        return None;
    }
    let id = runner.as_ptr() as usize;
    RUNNERS.with_borrow_mut(|runners| {
        runners.retain(|_, runner| runner.strong_count() > 0);
        runners.insert(id, runner.clone());
    });
    Some(ApplicationWaker::new(move || {
        let runner = RUNNERS.with_borrow(|runners| runners.get(&id).cloned());
        if let Some(runner) = runner {
            wake(&runner);
        }
    }))
}

/// Wakes the page once, unless it is dropped before.
pub(crate) struct Alarm {
    id: i32,
    _callback: Closure<dyn FnMut()>,
}

impl Alarm {
    /// `None` if the browser refuses, so that the caller can go on with frames.
    pub fn after(wait: Duration, runner: Runner) -> Option<Self> {
        let callback = Closure::wrap(Box::new(move || wake(&runner)) as Box<dyn FnMut()>);
        // Not early, as the runner would find nothing to do.
        let ms = i32::try_from(wait.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX);
        let id = web_sys::window()?
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                ms,
            )
            .ok()?;
        Some(Self {
            id,
            _callback: callback,
        })
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            window.clear_timeout_with_handle(self.id);
        }
    }
}

/// Notices when the canvas gets another size or scale. The page can do that
/// without any event of the window.
#[derive(Default)]
pub(crate) struct CanvasWatch {
    pub runner: Runner,
    size: Option<(ResizeObserver, Closure<dyn FnMut()>)>,
    scale: Option<(MediaQueryList, Closure<dyn FnMut()>)>,
}

impl CanvasWatch {
    pub fn new(canvas: &HtmlCanvasElement, runner: Runner) -> Result<Self, JsValue> {
        let (observed, resized) = (canvas.clone(), runner.clone());
        let callback = Closure::wrap(Box::new(move || {
            let backing = crate::backing_size(canvas_size(&observed), scale_milli());
            if backing != (observed.width(), observed.height())
                && let Some(state) = resized.upgrade()
            {
                // Now, or the browser shows the old picture stretched for a frame.
                tick_now(&state);
            } else {
                wake(&resized);
            }
        }) as Box<dyn FnMut()>);
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref())?;
        observer.observe(canvas);
        let mut watch = Self {
            runner,
            size: Some((observer, callback)),
            scale: None,
        };
        watch.watch_scale();
        Ok(watch)
    }

    /// The query is about one scale, so ask again whenever that has changed.
    pub fn watch_scale(&mut self) {
        self.forget_scale();
        let Some(browser) = web_sys::window() else {
            return;
        };
        let query = format!("(resolution: {}dppx)", browser.device_pixel_ratio());
        if let Ok(Some(list)) = browser.match_media(&query) {
            let runner = self.runner.clone();
            let callback = Closure::wrap(Box::new(move || wake(&runner)) as Box<dyn FnMut()>);
            let _ =
                list.add_event_listener_with_callback("change", callback.as_ref().unchecked_ref());
            self.scale = Some((list, callback));
        }
    }

    fn forget_scale(&mut self) {
        if let Some((list, callback)) = self.scale.take() {
            let _ = list
                .remove_event_listener_with_callback("change", callback.as_ref().unchecked_ref());
        }
    }
}

impl Drop for CanvasWatch {
    fn drop(&mut self) {
        self.forget_scale();
        if let Some((observer, _)) = &self.size {
            observer.disconnect();
        }
    }
}
