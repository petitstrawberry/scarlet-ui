//! What the operating system tells about the settings of the user.
//!
//! Everything is read once at the start. After that the system tells about
//! changes, or a window that gets the focus is a reason to ask again. Nothing
//! is asked while idle.

use ::winit::window::Theme;
use scarlet_ui_core::{ColorScheme, update_system_preferences};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "unix.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(not(any(unix, target_os = "windows")))]
mod platform {
    pub(super) struct Watch;
    impl Watch {
        pub(super) fn new() -> Self {
            Self
        }
        pub(super) fn window_focused(&self) {}
    }
}

/// Follows the settings while it exists.
pub(crate) struct SystemWatch(platform::Watch);

impl SystemWatch {
    pub(crate) fn new() -> Self {
        Self(platform::Watch::new())
    }

    /// The user comes back, perhaps from the settings of the system.
    pub(crate) fn window_focused(&self) {
        self.0.window_focused();
    }
}

/// A window was created in this theme or changed to it. It is unknown on X11
/// and Wayland, where the desktop portal tells it instead.
pub(crate) fn window_theme(theme: Option<Theme>) {
    let Some(theme) = theme else {
        return;
    };
    let scheme = match theme {
        Theme::Light => ColorScheme::Light,
        Theme::Dark => ColorScheme::Dark,
    };
    update_system_preferences(|preferences| preferences.color_scheme = Some(scheme));
}

/// Whether a format for times, as Windows, macOS and Unicode write it, has 24
/// hours. `None` if it has no hours. Text in quotes does not count.
#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn has_24_hours(format: &str) -> Option<bool> {
    let mut quoted = false;
    for letter in format.chars() {
        match letter {
            '\'' => quoted = !quoted,
            'H' | 'k' if !quoted => return Some(true),
            'h' | 'K' if !quoted => return Some(false),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_format_tells_the_clock() {
        for (format, expected) in [
            ("HH:mm:ss", Some(true)),
            ("h:mm:ss tt", Some(false)),
            ("H 'h' mm", Some(true)),
            ("'klokken' hh.mm", Some(false)),
            ("a h", Some(false)),
            ("HH", Some(true)),
            ("mm", None),
        ] {
            assert_eq!(has_24_hours(format), expected, "{format}");
        }
    }

    #[test]
    fn the_theme_of_a_window_is_the_scheme() {
        window_theme(Some(Theme::Dark));
        window_theme(None);
        let scheme = || scarlet_ui_core::SystemPreferences::current().color_scheme;
        assert_eq!(scheme(), Some(ColorScheme::Dark));
        window_theme(Some(Theme::Light));
        assert_eq!(scheme(), Some(ColorScheme::Light));
    }
}
