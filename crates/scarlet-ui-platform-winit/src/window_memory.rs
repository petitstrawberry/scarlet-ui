//! The size and position of a window between runs of an application.
//!
//! Each remembered window has a small file of its own, so that windows and
//! running copies of an application do not overwrite each other's.
use scarlet_ui_core::element::WindowSizeLimits;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::dpi::{LogicalSize, PhysicalPosition, Position};
use winit::window::{Window, WindowAttributes};

/// How long a window rests before its frame is written.
const SETTLE: Duration = Duration::from_secs(1);
const HEADER: &str = "scarlet-ui window 1";
/// The part of a window, from its top, by which it can be grabbed.
const GRIP: Size = Size {
    width: 80.0,
    height: 24.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Size {
    width: f64,
    height: f64,
}

/// In the units in which the system places windows: points on macOS, and
/// physical pixels elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Monitor {
    origin: Place,
    size: Size,
    /// How many units a logical pixel has.
    units: f64,
}

impl Monitor {
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn describe(monitor: &winit::monitor::MonitorHandle) -> Self {
        let (at, size) = (monitor.position(), monitor.size());
        Self {
            origin: Place {
                x: at.x.into(),
                y: at.y.into(),
            },
            size: Size {
                width: size.width.into(),
                height: size.height.into(),
            },
            units: monitor.scale_factor(),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn all() -> Vec<Self> {
        let Some(main_thread) = objc2_foundation::MainThreadMarker::new() else {
            return Vec::new();
        };
        let frames: Vec<_> = objc2_app_kit::NSScreen::screens(main_thread)
            .iter()
            .map(|screen| screen.frame())
            .collect();
        // AppKit counts upwards from the bottom of the first screen, and Winit
        // downwards from its top.
        let top = frames.first().map_or(0.0, |frame| frame.size.height);
        frames
            .iter()
            .map(|frame| Self {
                origin: Place {
                    x: frame.origin.x,
                    y: top - frame.origin.y - frame.size.height,
                },
                size: Size {
                    width: frame.size.width,
                    height: frame.size.height,
                },
                units: 1.0,
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    /// The content in logical pixels, when the window is not maximized.
    size: Size,
    /// Not known on Wayland.
    place: Option<Place>,
    maximized: bool,
}

impl Frame {
    fn write(&self) -> String {
        let mut text = format!("{HEADER}\nsize {} {}\n", self.size.width, self.size.height);
        if let Some(place) = self.place {
            text += &format!("place {} {}\n", place.x, place.y);
        }
        if self.maximized {
            text += "maximized\n";
        }
        text
    }

    /// `None` unless all of it makes sense. The file may have been damaged.
    fn read(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        (lines.next()? == HEADER).then_some(())?;
        let (mut size, mut place, mut maximized) = (None, None, false);
        for line in lines {
            let mut words = line.split(' ');
            let word = words.next()?;
            let mut number = || {
                let number: f64 = words.next()?.parse().ok()?;
                (number.abs() <= 1e6).then_some(number)
            };
            match word {
                "size" => {
                    let (width, height) = (number()?, number()?);
                    (width >= 1.0 && height >= 1.0).then_some(())?;
                    size = Some(Size { width, height });
                }
                "place" => {
                    place = Some(Place {
                        x: number()?,
                        y: number()?,
                    });
                }
                "maximized" => maximized = true,
                _ => return None,
            }
        }
        Some(Self {
            size: size?,
            place,
            maximized,
        })
    }

    /// Make it usable on the monitors that are there now. The window gets no
    /// place if it could not be grabbed, and is no larger than a monitor.
    fn fit(mut self, monitors: &[Monitor], limits: &WindowSizeLimits) -> Self {
        let visible = |monitor: &Monitor| {
            let place = self.place?;
            let units = monitor.units;
            let overlap = |start: f64, length: f64, from: f64, size: f64| {
                (start + length).min(from + size) - start.max(from)
            };
            let width = self.size.width * units;
            let across = overlap(place.x, width, monitor.origin.x, monitor.size.width);
            let grip = GRIP.height * units;
            let down = overlap(place.y, grip, monitor.origin.y, monitor.size.height);
            // The top itself must be there, or the title bar is cut off.
            (across >= width.min(GRIP.width * units) && down >= grip).then_some(across)
        };
        let shown = monitors
            .iter()
            .filter_map(|monitor| Some((monitor, visible(monitor)?)))
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(monitor, _)| monitor);
        // Without a list of monitors nothing can be said about places.
        if shown.is_none() {
            self.place = None;
        }
        if let Some(monitor) = shown.or(monitors.first()) {
            let units = monitor.units;
            self.size.width = self.size.width.min(monitor.size.width / units);
            self.size.height = self.size.height.min(monitor.size.height / units);
        }
        if let Some(max) = limits.max {
            self.size.width = self.size.width.min(max.width.into());
            self.size.height = self.size.height.min(max.height.into());
        }
        if let Some(min) = limits.min {
            self.size.width = self.size.width.max(min.width.into());
            self.size.height = self.size.height.max(min.height.into());
        }
        self
    }
}

/// Remembers one window.
pub(crate) struct WindowMemory {
    path: PathBuf,
    /// What the file holds.
    saved: Option<Frame>,
    /// How the window was opened.
    opened: Option<Frame>,
    /// When the window last moved or changed its size since then.
    changed: Option<Instant>,
}

impl WindowMemory {
    /// `None` if the system has no place for such files.
    pub(crate) fn new(app_id: &str, key: &str) -> Option<Self> {
        Some(Self::in_folder(&state_folder()?, app_id, key))
    }

    fn in_folder(folder: &Path, app_id: &str, key: &str) -> Self {
        let path = folder
            .join(file_name(app_id))
            .join("windows")
            // Some names, such as `con`, are not free on Windows.
            .join(format!("window-{}", file_name(key)));
        let saved = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| Frame::read(&text));
        Self {
            path,
            saved,
            opened: None,
            changed: None,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Open the window as it was, and tell whether that includes its place.
    /// Another window with the same key keeps its
    /// place to itself, or one would cover the other.
    pub(crate) fn apply(
        &self,
        mut attributes: WindowAttributes,
        limits: &WindowSizeLimits,
        monitors: &[Monitor],
        is_first: bool,
    ) -> (WindowAttributes, bool) {
        let Some(saved) = self.saved else {
            return (attributes, false);
        };
        let frame = saved.fit(monitors, limits);
        if limits.resizable {
            attributes = attributes
                .with_inner_size(LogicalSize::new(frame.size.width, frame.size.height))
                .with_maximized(frame.maximized && is_first);
        }
        let place = frame.place.filter(|_| is_first);
        if let Some(place) = place {
            attributes = attributes.with_position(position(place));
        }
        (attributes, place.is_some())
    }

    /// The window is there, of this size in logical pixels.
    pub(crate) fn opened(&mut self, window: &Window, width: f32, height: f32) {
        self.opened = Some(Frame {
            size: Size {
                width: width.into(),
                height: height.into(),
            },
            place: None,
            maximized: false,
        });
        if !window.is_maximized() {
            self.opened = observe(window, None).or(self.opened);
        }
    }

    /// The window was moved or got another size.
    pub(crate) fn touch(&mut self) {
        self.changed = Some(Instant::now());
    }

    /// When [`save_settled`](Self::save_settled) will have something to write.
    pub(crate) fn settles_at(&self) -> Option<Instant> {
        self.changed.map(|changed| changed + SETTLE)
    }

    /// Write the frame once the window has been resting for a while.
    pub(crate) fn save_settled(&mut self, window: &Window) {
        if (self.changed).is_some_and(|changed| changed.elapsed() >= SETTLE) {
            self.save(window);
        }
    }

    /// Write the frame if it may have changed.
    pub(crate) fn save(&mut self, window: &Window) {
        if self.changed.take().is_none() {
            return;
        }
        if let Some(frame) = observe(window, self.saved.or(self.opened))
            && self.saved != Some(frame)
            && write(&self.path, &frame.write()).is_ok()
        {
            self.saved = Some(frame);
        }
    }
}

/// The frame of a window now, given what is known about it from before.
fn observe(window: &Window, before: Option<Frame>) -> Option<Frame> {
    let physical = window.inner_size();
    if window.is_minimized() == Some(true)
        || window.fullscreen().is_some()
        || physical.width == 0
        || physical.height == 0
    {
        return None;
    }
    if window.is_maximized() {
        // It returns to what it was before.
        return before.map(|before| Frame {
            maximized: true,
            ..before
        });
    }
    let size = physical.to_logical(window.scale_factor());
    Some(Frame {
        size: Size {
            width: size.width,
            height: size.height,
        },
        place: window.outer_position().ok().map(|at| place(window, at)),
        maximized: false,
    })
}

fn place(window: &Window, at: PhysicalPosition<i32>) -> Place {
    let units = if cfg!(target_os = "macos") {
        window.scale_factor()
    } else {
        1.0
    };
    Place {
        x: f64::from(at.x) / units,
        y: f64::from(at.y) / units,
    }
}

fn position(place: Place) -> Position {
    if cfg!(target_os = "macos") {
        winit::dpi::LogicalPosition::new(place.x, place.y).into()
    } else {
        PhysicalPosition::new(place.x as i32, place.y as i32).into()
    }
}

/// Where an application keeps what it could do without.
fn state_folder() -> Option<PathBuf> {
    let folder = |name: &str| {
        let folder = PathBuf::from(std::env::var_os(name)?);
        folder.is_absolute().then_some(folder)
    };
    if cfg!(windows) {
        folder("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        Some(folder("HOME")?.join("Library/Application Support"))
    } else {
        folder("XDG_STATE_HOME").or_else(|| Some(folder("HOME")?.join(".local/state")))
    }
}

/// A name that stays in its folder on every system, whatever the application
/// gives. Different texts have different names.
fn file_name(text: &str) -> String {
    let mut name = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => name.push(byte.into()),
            // Not at the start or the end, where it has a meaning.
            b'.' if !name.is_empty() && name.len() + 1 < text.len() => name.push('.'),
            // Capitals too: some file systems do not tell them apart.
            _ => name += &format!("%{byte:02x}"),
        }
    }
    if name.is_empty() {
        name.push('%');
    }
    name
}

/// Replace the file at once, so that nobody ever finds half of it.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let folder = path.parent().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(folder)?;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}~", std::process::id()));
    let draft = path.with_file_name(name);
    let written = std::fs::write(&draft, text).and_then(|()| std::fs::rename(&draft, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: f64, y: f64, width: f64, height: f64, units: f64) -> Monitor {
        Monitor {
            origin: Place { x, y },
            size: Size { width, height },
            units,
        }
    }

    fn frame(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            size: Size { width, height },
            place: Some(Place { x, y }),
            maximized: false,
        }
    }

    const FREE: WindowSizeLimits = WindowSizeLimits {
        min: None,
        max: None,
        resizable: true,
    };

    #[test]
    fn a_frame_survives_the_file_and_damage_is_noticed() {
        for frame in [
            frame(-1200.0, 40.0, 640.5, 480.0),
            Frame {
                place: None,
                maximized: true,
                ..frame(0.0, 0.0, 300.0, 200.0)
            },
        ] {
            assert_eq!(Frame::read(&frame.write()), Some(frame));
        }
        for text in [
            "",
            "scarlet-ui window 1",
            "scarlet-ui window 1\nsize 300",
            "scarlet-ui window 1\nsize 300 0",
            "scarlet-ui window 1\nsize 300 NaN",
            "scarlet-ui window 1\nsize 300 200\nplace 1e9 0",
            "scarlet-ui window 1\nsize 300 200\nsomething",
            "something else\nsize 300 200",
        ] {
            assert_eq!(Frame::read(text), None, "{text}");
        }
    }

    #[test]
    fn a_window_only_returns_to_where_it_can_be_grabbed() {
        let main = monitor(0.0, 0.0, 1920.0, 1080.0, 1.0);
        let left = monitor(-1280.0, 0.0, 1280.0, 1024.0, 1.0);
        let place = |frame: Frame, monitors: &[Monitor]| frame.fit(monitors, &FREE).place;
        let on_left = frame(-1000.0, 100.0, 600.0, 400.0);
        assert_eq!(place(on_left, &[main, left]), on_left.place);
        assert_eq!(place(on_left, &[main]), None, "the monitor is gone");
        assert_eq!(place(on_left, &[]), None);
        // Partly outside is where the user may have put it.
        let partly = frame(1700.0, 1000.0, 600.0, 400.0);
        assert_eq!(place(partly, &[main]), partly.place);
        for (x, y) in [
            (1900.0, 100.0),
            (-590.0, 100.0),
            (100.0, 1070.0),
            (100.0, -30.0),
        ] {
            assert_eq!(place(frame(x, y, 600.0, 400.0), &[main]), None, "{x},{y}");
        }
    }

    #[test]
    fn a_window_is_no_larger_than_its_monitor_and_keeps_its_limits() {
        let main = monitor(0.0, 0.0, 1920.0, 1080.0, 1.0);
        let small = monitor(1920.0, 0.0, 800.0, 600.0, 1.0);
        let size = |frame: Frame, limits| {
            let size = frame.fit(&[main, small], &limits).size;
            (size.width, size.height)
        };
        let large = frame(1930.0, 10.0, 1500.0, 900.0);
        assert_eq!(size(large, FREE), (800.0, 600.0));
        let limits = WindowSizeLimits {
            min: Some(scarlet_ui_core::Size::new(400.0, 300.0)),
            max: Some(scarlet_ui_core::Size::new(700.0, 500.0)),
            resizable: true,
        };
        assert_eq!(size(large, limits), (700.0, 500.0));
        assert_eq!(size(frame(10.0, 10.0, 20.0, 20.0), limits), (400.0, 300.0));
    }

    #[test]
    fn names_cannot_leave_their_folder() {
        assert_eq!(file_name("org.example.notes"), "org.example.notes");
        for (name, expected) in [
            ("..", "%2e%2e"),
            (".hidden", "%2ehidden"),
            ("a/../b\\c", "a%2f..%2fb%5cc"),
            ("Main", "%4dain"),
            ("", "%"),
            ("a.", "a%2e"),
            ("C:x", "%43%3ax"),
        ] {
            assert_eq!(file_name(name), expected);
        }
    }

    #[test]
    fn a_file_is_replaced_and_nothing_else_is_left() {
        let folder = std::env::temp_dir().join(format!("scarlet-memory-{}", std::process::id()));
        let memory = WindowMemory::in_folder(&folder, "org.example", "main");
        assert_eq!(memory.saved, None);
        let first = frame(1.0, 2.0, 300.0, 200.0);
        write(memory.path(), "damaged").unwrap();
        write(memory.path(), &first.write()).unwrap();
        let again = WindowMemory::in_folder(&folder, "org.example", "main");
        assert_eq!(again.saved, Some(first));
        let other = WindowMemory::in_folder(&folder, "org.example", "other");
        assert_eq!(other.saved, None);
        let files = std::fs::read_dir(again.path().parent().unwrap()).unwrap();
        assert_eq!(files.count(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
