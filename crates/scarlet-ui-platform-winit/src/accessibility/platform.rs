//! The AccessKit adapter of each operating system behind one interface.

use super::Handler;
use accesskit::TreeUpdate;
use winit::event::WindowEvent;
use winit::window::Window;

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
mod imp {
    use super::*;
    use accesskit::Rect;
    use winit::dpi::{PhysicalPosition, PhysicalSize};

    pub struct Adapter(accesskit_unix::Adapter);

    fn rect(position: PhysicalPosition<i32>, size: PhysicalSize<u32>) -> Rect {
        let (x, y) = (f64::from(position.x), f64::from(position.y));
        Rect::new(x, y, x + f64::from(size.width), y + f64::from(size.height))
    }

    impl Adapter {
        pub fn new(_window: &Window, handler: Handler) -> Option<Self> {
            Some(Self(accesskit_unix::Adapter::new(
                handler.clone(),
                handler.clone(),
                handler,
            )))
        }

        pub fn update_if_active(&mut self, update: impl FnOnce() -> TreeUpdate) {
            self.0.update_if_active(update);
        }

        pub fn process_event(&mut self, window: &Window, event: &WindowEvent) {
            match event {
                // Wayland does not tell where a window is.
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                    let outer = window.outer_position().unwrap_or_default();
                    let inner = window.inner_position().unwrap_or_default();
                    self.0.set_root_window_bounds(
                        rect(outer, window.outer_size()),
                        rect(inner, window.inner_size()),
                    );
                }
                WindowEvent::Focused(focused) => self.0.update_window_focus_state(*focused),
                _ => {}
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use accesskit_macos::SubclassingAdapter;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub struct Adapter(SubclassingAdapter);

    impl Adapter {
        pub fn new(window: &Window, handler: Handler) -> Option<Self> {
            let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            // SAFETY: the handle has the view of a live window.
            Some(Self(unsafe {
                SubclassingAdapter::new(handle.ns_view.as_ptr(), handler.clone(), handler)
            }))
        }

        pub fn update_if_active(&mut self, update: impl FnOnce() -> TreeUpdate) {
            if let Some(events) = self.0.update_if_active(update) {
                events.raise();
            }
        }

        pub fn process_event(&mut self, _window: &Window, event: &WindowEvent) {
            if let WindowEvent::Focused(focused) = event
                && let Some(events) = self.0.update_view_focus_state(*focused)
            {
                events.raise();
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use accesskit_windows::{HWND, SubclassingAdapter};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub struct Adapter(SubclassingAdapter);

    impl Adapter {
        pub fn new(window: &Window, handler: Handler) -> Option<Self> {
            let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            Some(Self(SubclassingAdapter::new(
                HWND(handle.hwnd.get() as *mut _),
                handler.clone(),
                handler,
            )))
        }

        pub fn update_if_active(&mut self, update: impl FnOnce() -> TreeUpdate) {
            if let Some(events) = self.0.update_if_active(update) {
                events.raise();
            }
        }

        pub fn process_event(&mut self, _window: &Window, _event: &WindowEvent) {}
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "macos",
    target_os = "windows"
)))]
mod imp {
    use super::*;

    /// There is no adapter for this system.
    pub enum Adapter {}

    impl Adapter {
        pub fn new(_window: &Window, _handler: Handler) -> Option<Self> {
            None
        }

        pub fn update_if_active(&mut self, _update: impl FnOnce() -> TreeUpdate) {
            match *self {}
        }

        pub fn process_event(&mut self, _window: &Window, _event: &WindowEvent) {
            match *self {}
        }
    }
}

pub(super) use imp::Adapter;
