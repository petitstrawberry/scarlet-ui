//! What the user chose for all applications in the operating system or browser.

use crate::color::ColorScheme;
use crate::environment::EnvironmentKey;
use crate::os::Mutex;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The settings of the operating system or browser that applications follow.
///
/// Everything is unknown until the platform tells it, and stays so where it
/// does not. [`current`](Self::current) can be read anywhere. A component that
/// reads it while it describes its content is described again after a change,
/// and [`Application::on_system_preferences_changed`] is called.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let preferences = SystemPreferences::current();
/// let is_dark = preferences.color_scheme == Some(ColorScheme::Dark);
/// let time = if preferences.uses_24_hour_clock.unwrap_or(true) {
///     "15:30"
/// } else {
///     "3:30 PM"
/// };
/// ```
///
/// [`Application::on_system_preferences_changed`]: crate::Application::on_system_preferences_changed
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SystemPreferences {
    /// Whether the system is light or dark. A window only follows this if it
    /// says so with
    /// [`Window::follow_system_color_scheme`](crate::Window::follow_system_color_scheme).
    pub color_scheme: Option<ColorScheme>,
    /// Whether the user asked for less motion. See [`ReduceMotion`].
    pub reduces_motion: Option<bool>,
    /// The languages that the user reads as BCP 47 tags such as `ja-JP`, the
    /// preferred one first. Empty if unknown.
    pub languages: Vec<String>,
    /// The first day of the week: 0 is Sunday, 1 is Monday.
    pub first_weekday: Option<u8>,
    /// Whether times are written like 15:30 instead of 3:30 PM.
    pub uses_24_hour_clock: Option<bool>,
}

impl SystemPreferences {
    const UNKNOWN: Self = Self {
        color_scheme: None,
        reduces_motion: None,
        languages: Vec::new(),
        first_weekday: None,
        uses_24_hour_clock: None,
    };

    /// What is known now.
    pub fn current() -> Self {
        published(|published| published.preferences.lock().clone())
    }

    /// The first of the languages that is one of `available`, and which of
    /// them that is. A language counts without its region too, so `pt-BR`
    /// finds `pt`, and `en` finds `en-GB`.
    ///
    /// ```rust
    /// use scarlet_ui_core::SystemPreferences;
    ///
    /// let mut preferences = SystemPreferences::default();
    /// preferences.languages = vec!["pt-BR".into(), "ja-JP".into()];
    /// assert_eq!(preferences.language_of(&["en", "ja", "pt"]), Some(2));
    /// ```
    pub fn language_of(&self, available: &[&str]) -> Option<usize> {
        fn language(tag: &str) -> &str {
            tag.split(['-', '_']).next().unwrap_or(tag)
        }
        self.languages.iter().find_map(|wanted| {
            let is_wanted = |tag: &&str| tag.eq_ignore_ascii_case(wanted);
            let is_close = |tag: &&str| language(tag).eq_ignore_ascii_case(language(wanted));
            (available.iter().position(is_wanted))
                .or_else(|| available.iter().position(|tag| is_close(tag)))
        })
    }
}

/// Whether movement is kept to a minimum around a view.
///
/// It follows the system unless [`ViewExt::reduce_motion`] decides for a view
/// and everything inside it. Then what would move, turn or change its size is
/// there at once or fades. Fades, spinners, progress and scrolling stay, but the
/// notches of a wheel jump.
///
/// The modifiers, transitions and controls of this library follow it by
/// themselves. A component that moves something else reads it with
/// [`EnvironmentKey::current`]:
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
/// use core::time::Duration;
///
/// let turn = (!ReduceMotion::current())
///     .then(|| Animation::spring(Duration::from_millis(400), 0.7));
/// ```
///
/// [`ViewExt::reduce_motion`]: crate::ViewExt::reduce_motion
pub struct ReduceMotion;

impl EnvironmentKey for ReduceMotion {
    type Value = bool;

    /// The setting of the system.
    fn default_value() -> bool {
        published(|published| published.reduces_motion.load(Ordering::Relaxed))
    }
}

struct Published {
    preferences: Mutex<SystemPreferences>,
    /// The same as in `preferences`, for every motion that begins.
    reduces_motion: AtomicBool,
    /// How often `preferences` changed.
    generation: AtomicUsize,
}

impl Published {
    const fn new() -> Self {
        Self {
            preferences: Mutex::new(SystemPreferences::UNKNOWN),
            reduces_motion: AtomicBool::new(false),
            generation: AtomicUsize::new(0),
        }
    }
}

#[cfg(not(test))]
static PUBLISHED: Published = Published::new();

// Tests run next to each other, and most of them expect motion.
#[cfg(test)]
std::thread_local! {
    static PUBLISHED: Published = const { Published::new() };
}

fn published<R>(read: impl FnOnce(&Published) -> R) -> R {
    #[cfg(not(test))]
    {
        read(&PUBLISHED)
    }
    #[cfg(test)]
    {
        PUBLISHED.with(read)
    }
}

/// Tell what the platform knows about the settings of the system.
///
/// This is for platform backends, which call it before they create the first
/// window and whenever something changes, from any thread. Applications notice
/// a change at the start of their next cycle, which this brings about.
/// `change` gets what is known now, and must not ask for it in another way.
///
/// ```rust
/// use scarlet_ui_core::{ColorScheme, update_system_preferences};
///
/// update_system_preferences(|preferences| {
///     preferences.color_scheme = Some(ColorScheme::Dark);
/// });
/// ```
pub fn update_system_preferences(change: impl FnOnce(&mut SystemPreferences)) {
    let changed = published(|published| {
        let mut current = published.preferences.lock();
        let mut changed = current.clone();
        change(&mut changed);
        if changed == *current {
            return false;
        }
        let reduces = changed.reduces_motion == Some(true);
        *current = changed;
        published.reduces_motion.store(reduces, Ordering::Relaxed);
        published.generation.fetch_add(1, Ordering::Release);
        true
    });
    if changed {
        crate::activity::wake_application();
    }
}

/// Differs from an earlier one if something changed since.
pub(crate) fn generation() -> usize {
    published(|published| published.generation.load(Ordering::Acquire))
}

#[cfg(test)]
mod tests;
