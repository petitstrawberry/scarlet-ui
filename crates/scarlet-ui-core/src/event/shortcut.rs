//! Keyboard shortcuts of an application.

use super::{KeyCode, KeyModifiers};
use crate::os::Mutex;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// A key, with the modifiers that are held while it is pressed.
///
/// [`Shortcut::primary`] is the usual choice: it takes Command on macOS and
/// Control elsewhere. Use it with
/// [`ViewExt::keyboard_shortcut`](crate::ViewExt::keyboard_shortcut).
///
/// ```
/// use scarlet_ui_core::event::{KeyCode, Shortcut};
///
/// let save = Shortcut::primary('s');
/// let save_as = Shortcut::primary('s').shift();
/// let refresh = Shortcut::key(KeyCode::F(5));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    key: KeyCode,
    primary: bool,
    control: bool,
    alt: bool,
    shift: bool,
}

impl Shortcut {
    /// Enter, for the main button of a window.
    pub const DEFAULT_ACTION: Self = Self::key(KeyCode::Enter);
    /// Escape, for the button that leaves without doing anything.
    pub const CANCEL_ACTION: Self = Self::key(KeyCode::Escape);

    /// A key without modifiers.
    pub const fn key(key: KeyCode) -> Self {
        Self {
            key,
            primary: false,
            control: false,
            alt: false,
            shift: false,
        }
    }

    /// A character with Command on macOS and Control elsewhere. Upper and
    /// lower case are the same; add [`Self::shift`] for Shift.
    pub const fn primary(character: char) -> Self {
        Self {
            primary: true,
            ..Self::key(KeyCode::Char(character))
        }
    }

    /// Add Command on macOS and Control elsewhere to any key.
    pub const fn with_primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Add Shift.
    pub const fn shift(mut self) -> Self {
        self.shift = true;
        self
    }

    /// Add Alt, which is Option on macOS.
    pub const fn alt(mut self) -> Self {
        self.alt = true;
        self
    }

    /// Add Control on every platform, macOS included.
    pub const fn control(mut self) -> Self {
        self.control = true;
        self
    }

    /// Whether this key press is the shortcut.
    pub fn matches(&self, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
        let same_key = match (self.key, keycode) {
            (KeyCode::Char(a), KeyCode::Char(b)) => a.to_lowercase().eq(b.to_lowercase()),
            (a, b) => a == b,
        };
        // Many layouts need Shift to type a symbol such as + or ?.
        let symbol = matches!(self.key, KeyCode::Char(c) if !c.is_alphanumeric());
        same_key
            && self.alt == modifiers.alt
            && (self.shift == modifiers.shift || (symbol && modifiers.shift))
            && self.matches_commands(modifiers)
    }

    fn matches_commands(&self, modifiers: KeyModifiers) -> bool {
        let pressed = (modifiers.control, modifiers.super_key);
        if cfg!(target_family = "wasm") {
            // A browser does not say on which system it runs.
            pressed == (self.control || self.primary, false)
                || (self.primary && pressed == (self.control, true))
        } else if cfg!(target_os = "macos") {
            pressed == (self.control, self.primary)
        } else {
            pressed == (self.control || self.primary, false)
        }
    }

    /// Whether the press would write or edit something while text has focus.
    pub(crate) fn edits_text(&self) -> bool {
        // Option writes letters of its own on macOS.
        !(self.primary || self.control || (self.alt && !cfg!(target_os = "macos")))
            && !matches!(
                self.key,
                KeyCode::Enter | KeyCode::Escape | KeyCode::Tab | KeyCode::Insert | KeyCode::F(_)
            )
    }
}

/// The usual spelling, such as `Ctrl+Shift+S`, or `Cmd+Shift+S` on macOS. Menu
/// items take it as their shortcut.
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mac = cfg!(target_os = "macos");
        if self.control || (self.primary && !mac) {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str(if mac { "Option+" } else { "Alt+" })?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.primary && mac {
            f.write_str("Cmd+")?;
        }
        match self.key {
            KeyCode::Char(c) => write!(f, "{}", c.to_uppercase()),
            KeyCode::F(number) => write!(f, "F{number}"),
            key => write!(f, "{key:?}"),
        }
    }
}

impl From<Shortcut> for String {
    fn from(shortcut: Shortcut) -> Self {
        alloc::format!("{shortcut}")
    }
}

/// Shortcuts of the views that are mounted, in all windows.
static REGISTERED: Mutex<Vec<Shortcut>> = Mutex::new(Vec::new());

/// Keeps a shortcut registered while a view has it.
pub(crate) struct Registration(Shortcut);

impl Registration {
    pub fn new(shortcut: Shortcut) -> Self {
        REGISTERED.lock().push(shortcut);
        Self(shortcut)
    }

    pub fn shortcut(&self) -> Shortcut {
        self.0
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut registered = REGISTERED.lock();
        if let Some(index) = registered.iter().position(|other| *other == self.0) {
            registered.swap_remove(index);
        }
    }
}

/// Whether a view has a shortcut for this key press, `editing` text or not. A
/// platform that has uses of its own for keys, such as a browser, leaves these
/// to the application.
#[doc(hidden)]
pub fn shortcut_is_registered(keycode: KeyCode, modifiers: KeyModifiers, editing: bool) -> bool {
    REGISTERED
        .lock()
        .iter()
        .any(|shortcut| shortcut.matches(keycode, modifiers) && !(editing && shortcut.edits_text()))
}
