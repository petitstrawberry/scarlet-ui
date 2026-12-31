//! Files dragged from other applications.
//!
//! Winit tells which files are above a window, but not where, and it reports
//! no motion of the pointer meanwhile. The place is asked for while files are
//! there, and only then.
use scarlet_ui_core::file_drop::{DroppedFile, DroppedFiles, FileDrag};
use scarlet_ui_core::geometry::Point;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use winit::window::Window;

/// A drop is reported soon after the button is up.
const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct FileDrops {
    hovered: Vec<PathBuf>,
    known: HashSet<PathBuf>,
    /// What `hovered` holds, once it was reported.
    files: Option<DroppedFiles>,
    dropped: Vec<PathBuf>,
    left: bool,
    at: Option<Point>,
    /// The runner asks until there is nothing more. A pointer that moves faster
    /// than views follow must not keep it there.
    told: bool,
}

impl FileDrops {
    /// Winit reports several files one by one.
    pub(crate) fn hover(&mut self, path: PathBuf) {
        // On X11, Winit asks for the list again if the first one takes a while,
        // and then reports all of it twice.
        if self.known.insert(path.clone()) {
            self.hovered.push(path);
            self.files = None;
        }
    }

    pub(crate) fn drop(&mut self, path: PathBuf) {
        self.dropped.push(path);
    }

    pub(crate) fn leave(&mut self) {
        self.left |= !self.hovered.is_empty();
        self.hovered.clear();
        self.known.clear();
        self.files = None;
        self.at = None;
        self.told = false;
    }

    pub(crate) fn is_hovering(&self) -> bool {
        !self.hovered.is_empty()
    }

    /// Whether [`poll`](Self::poll) can tell more without asking for the place.
    pub(crate) fn has_news(&self) -> bool {
        self.left || !self.dropped.is_empty()
    }

    pub(crate) fn poll(&mut self, pointer: impl FnOnce() -> Option<Point>) -> Option<FileDrag> {
        if core::mem::take(&mut self.left) {
            return Some(FileDrag::Left);
        }
        if !self.dropped.is_empty() {
            let at = pointer().or(self.at).unwrap_or(Point::ZERO);
            let files = core::mem::take(&mut self.dropped);
            *self = Self::default();
            return Some(FileDrag::Dropped {
                files: list(files),
                at,
            });
        }
        if self.hovered.is_empty() || core::mem::take(&mut self.told) {
            return None;
        }
        let at = pointer().or(self.at).unwrap_or(Point::ZERO);
        if self.files.is_some() && self.at == Some(at) {
            return None;
        }
        self.at = Some(at);
        self.told = true;
        let files = self
            .files
            .get_or_insert_with(|| list(self.hovered.iter().cloned()))
            .clone();
        Some(FileDrag::Moved { files, at })
    }
}

fn list(paths: impl IntoIterator<Item = PathBuf>) -> DroppedFiles {
    DroppedFiles::new(paths.into_iter().map(DroppedFile::from_path))
}

/// Asks the system where the pointer is, also while another application has it.
#[derive(Default)]
pub(crate) struct Pointer {
    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    connection: Option<x11rb::rust_connection::RustConnection>,
    /// A button is, or was, held during this drag. Only X11 tells, and not for
    /// a drag that began in a Wayland window.
    held: bool,
    /// Since when it is up again although files are above the window.
    released: Option<Instant>,
}

impl Pointer {
    /// Whether the drag must be over though Winit did not tell. On X11 it can
    /// report files after they left already.
    pub(crate) fn let_go(&mut self) -> bool {
        self.released
            .is_some_and(|since| since.elapsed() >= PATIENCE)
    }

    /// The drag ended.
    pub(crate) fn forget(&mut self) {
        self.held = false;
        self.released = None;
    }

    /// The place in logical pixels of the content of `window`.
    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    pub(crate) fn position(&mut self, window: &Window) -> Option<Point> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
        let id = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(handle) => handle.window as u32,
            RawWindowHandle::Xcb(handle) => handle.window.get(),
            _ => return None,
        };
        if self.connection.is_none() {
            self.connection = x11rb::connect(None).ok().map(|(connection, _)| connection);
        }
        let pointer = self
            .connection
            .as_ref()?
            .query_pointer(id)
            .ok()
            .and_then(|request| request.reply().ok());
        if pointer.is_none() {
            self.connection = None;
        }
        let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
        if (pointer.as_ref()).is_some_and(|pointer| pointer.mask.intersects(buttons)) {
            self.held = true;
            self.released = None;
        } else if self.held {
            self.released.get_or_insert_with(Instant::now);
        }
        let pointer = pointer.filter(|pointer| pointer.same_screen)?;
        Some(logical(
            window,
            f64::from(pointer.win_x),
            f64::from(pointer.win_y),
        ))
    }

    /// The place in logical pixels of the content of `window`.
    #[cfg(windows)]
    pub(crate) fn position(&mut self, window: &Window) -> Option<Point> {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `point` is valid for writing, and the handle belongs to a
        // window that is alive.
        let found = unsafe {
            GetCursorPos(&mut point) != 0
                && ScreenToClient(handle.hwnd.get() as *mut _, &mut point) != 0
        };
        found.then(|| logical(window, f64::from(point.x), f64::from(point.y)))
    }

    /// The place in logical pixels of the content of `window`.
    #[cfg(target_os = "macos")]
    pub(crate) fn position(&mut self, window: &Window) -> Option<Point> {
        use objc2_app_kit::{NSEvent, NSView};
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: Winit owns this view for at least as long as the window, and
        // this runs on the main thread.
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
        let at = view
            .window()?
            .convertPointFromScreen(unsafe { NSEvent::mouseLocation() });
        // The view of Winit has its origin at the top.
        let at = view.convertPoint_fromView(at, None);
        Some(Point::new(at.x as f32, at.y as f32))
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        windows,
        target_os = "macos"
    )))]
    pub(crate) fn position(&mut self, _: &Window) -> Option<Point> {
        None
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    windows
))]
fn logical(window: &Window, x: f64, y: f64) -> Point {
    let scale = window.scale_factor();
    Point::new((x / scale) as f32, (y / scale) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(drag: Option<FileDrag>) -> String {
        let names = |files: DroppedFiles| {
            let names: Vec<_> = files.files().iter().filter_map(DroppedFile::name).collect();
            names.join("+")
        };
        match drag {
            None => "nothing".into(),
            Some(FileDrag::Moved { files, at }) => format!("{} at {},{}", names(files), at.x, at.y),
            Some(FileDrag::Dropped { files, at }) => {
                format!("dropped {} at {},{}", names(files), at.x, at.y)
            }
            Some(FileDrag::Left) => "left".into(),
            Some(_) => "something else".into(),
        }
    }

    fn at(x: f32, y: f32) -> impl FnOnce() -> Option<Point> {
        move || Some(Point::new(x, y))
    }

    #[test]
    fn several_files_are_one_drag_that_follows_the_pointer() {
        let mut drops = FileDrops::default();
        assert_eq!(seen(drops.poll(|| panic!("nobody drags"))), "nothing");
        drops.hover("/a.png".into());
        drops.hover("/b.png".into());
        assert_eq!(seen(drops.poll(at(1.0, 2.0))), "a.png+b.png at 1,2");
        // The next cycle asks for the next place.
        assert_eq!(seen(drops.poll(at(3.0, 2.0))), "nothing");
        assert_eq!(seen(drops.poll(at(1.0, 2.0))), "nothing");
        assert_eq!(seen(drops.poll(at(3.0, 2.0))), "a.png+b.png at 3,2");
        drops.drop("/a.png".into());
        drops.drop("/b.png".into());
        // The system may no longer tell the place.
        assert_eq!(seen(drops.poll(|| None)), "dropped a.png+b.png at 3,2");
        assert_eq!(seen(drops.poll(|| panic!("it is over"))), "nothing");
    }

    #[test]
    fn a_drag_that_left_can_come_back() {
        let mut drops = FileDrops::default();
        drops.leave();
        assert_eq!(seen(drops.poll(|| None)), "nothing");
        drops.hover("/a".into());
        assert_eq!(seen(drops.poll(at(1.0, 1.0))), "a at 1,1");
        drops.leave();
        drops.hover("/c".into());
        // Reported twice.
        drops.hover("/c".into());
        assert_eq!(seen(drops.poll(at(1.0, 1.0))), "left");
        assert_eq!(seen(drops.poll(at(1.0, 1.0))), "c at 1,1");
    }
}
