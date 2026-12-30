//! The settings of a Unix desktop: the locale from the environment, and what
//! the desktop portal tells about its look.

use scarlet_ui_core::update_system_preferences;

// Not every Unix has a desktop portal, nor the dependency for it.
#[cfg(all(
    feature = "portal",
    any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )
))]
#[path = "portal.rs"]
mod portal;
#[cfg(not(all(
    feature = "portal",
    any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )
)))]
mod portal {
    pub(super) fn watch() {}
}

pub(super) struct Watch;

impl Watch {
    pub(super) fn new() -> Self {
        let variable = |name: &str| std::env::var(name).ok();
        let languages = languages(variable);
        let clock = locale_of("LC_TIME", variable).and_then(|name| time_locale(&name));
        update_system_preferences(|preferences| {
            preferences.languages = languages;
            if let Some((first_weekday, uses_24_hour_clock)) = clock {
                preferences.first_weekday = first_weekday;
                preferences.uses_24_hour_clock = uses_24_hour_clock;
            }
        });
        portal::watch();
        Self
    }

    // The environment stays, and the portal tells about changes.
    pub(super) fn window_focused(&self) {}
}

/// The locale for a category, if there is any but the neutral one.
fn locale_of(category: &str, variable: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", category, "LANG"]
        .into_iter()
        .find_map(|name| variable(name).filter(|value| !value.is_empty()))
        .filter(|name| language_tag(name).is_some())
}

fn languages(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let Some(locale) = locale_of("LC_MESSAGES", &variable) else {
        return Vec::new();
    };
    let list = variable("LANGUAGE").unwrap_or_default();
    let mut languages: Vec<String> = list.split(':').filter_map(language_tag).collect();
    // The list usually names the language of the locale already.
    if let Some(tag) = language_tag(&locale) {
        let language = |tag: &str| tag.split('-').next().map(str::to_owned);
        if !(languages.iter()).any(|listed| language(listed) == language(&tag)) {
            languages.push(tag);
        }
    }
    languages
}

/// `sr_RS.UTF-8@latin` is `sr-Latn-RS`. The neutral locales are no language.
fn language_tag(locale: &str) -> Option<String> {
    let (name, modifier) = locale.split_once('@').unwrap_or((locale, ""));
    let name = name.split('.').next().unwrap_or(name);
    if matches!(name, "" | "C" | "POSIX") {
        return None;
    }
    let (language, region) = name.split_once('_').unwrap_or((name, ""));
    let script = match modifier {
        "latin" => "-Latn",
        "cyrillic" => "-Cyrl",
        "devanagari" => "-Deva",
        _ => "",
    };
    let separator = if region.is_empty() { "" } else { "-" };
    Some(format!("{language}{script}{separator}{region}"))
}

/// The first day of the week and whether the clock has 24 hours, if the locale
/// is installed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn time_locale(name: &str) -> Option<(Option<u8>, Option<bool>)> {
    use std::ffi::{CStr, CString};

    // From langinfo.h of the GNU C library.
    const TIME_WEEK_1STDAY: libc::nl_item = 0x20066;
    const TIME_FIRST_WEEKDAY: libc::nl_item = 0x20068;

    let name = CString::new(name).ok()?;
    // SAFETY: The name ends with a zero. The locale is used and freed only
    // here, and the global one stays.
    unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return None;
        }
        // This one is a number in place of a pointer: the date of a day that
        // the other one counts from, beginning with 1.
        let origin = libc::nl_langinfo_l(TIME_WEEK_1STDAY, locale) as usize as u32;
        let first = *libc::nl_langinfo_l(TIME_FIRST_WEEKDAY, locale).cast::<u8>();
        let time = CStr::from_ptr(libc::nl_langinfo_l(libc::T_FMT, locale))
            .to_string_lossy()
            .into_owned();
        libc::freelocale(locale);
        Some((first_weekday(origin, first), has_24_hours(&time)))
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn time_locale(_name: &str) -> Option<(Option<u8>, Option<bool>)> {
    None
}

#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn first_weekday(origin: u32, first: u8) -> Option<u8> {
    let origin = match origin {
        1997_11_30 => 0,
        1997_12_01 => 1,
        _ => return None,
    };
    let first = first.checked_sub(1).filter(|day| *day < 7)?;
    Some((origin + first) % 7)
}

/// The same for a format of `strftime`.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn has_24_hours(format: &str) -> Option<bool> {
    let mut parts = format.split('%').skip(1);
    parts.find_map(|part| {
        // There can be a flag, as in `%-H` or `%OH`.
        let letter = part
            .chars()
            .find(|letter| !matches!(letter, '-' | '_' | '0' | '^' | '#' | 'E' | 'O'))?;
        match letter {
            'H' | 'k' | 'T' | 'R' => Some(true),
            'I' | 'l' | 'r' | 'p' | 'P' => Some(false),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn languages_with(variables: &[(&str, &str)]) -> Vec<String> {
        languages(|name| {
            let found = variables.iter().find(|(variable, _)| *variable == name);
            found.map(|(_, value)| String::from(*value))
        })
    }

    #[test]
    fn languages_come_from_the_environment() {
        assert!(languages_with(&[]).is_empty());
        assert!(languages_with(&[("LANG", "C.UTF-8"), ("LANGUAGE", "de")]).is_empty());
        assert_eq!(languages_with(&[("LANG", "ja_JP.UTF-8")]), ["ja-JP"]);
        assert_eq!(
            languages_with(&[("LANG", "ja_JP.UTF-8"), ("LC_MESSAGES", "de_CH")]),
            ["de-CH"]
        );
        assert_eq!(
            languages_with(&[("LC_ALL", ""), ("LANG", "sr_RS.UTF-8@latin")]),
            ["sr-Latn-RS"]
        );
        assert_eq!(
            languages_with(&[("LANG", "pt_BR.UTF-8"), ("LANGUAGE", "pt_BR:pt:en")]),
            ["pt-BR", "pt", "en"]
        );
        assert_eq!(
            languages_with(&[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "de:en")]),
            ["de", "en"]
        );
        assert_eq!(
            languages_with(&[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "fr")]),
            ["fr", "de-DE"]
        );
        assert_eq!(languages_with(&[("LANG", "de_DE@euro")]), ["de-DE"]);
    }

    #[test]
    fn the_week_and_the_clock_of_a_locale() {
        assert_eq!(first_weekday(1997_11_30, 1), Some(0));
        assert_eq!(first_weekday(1997_11_30, 2), Some(1));
        assert_eq!(first_weekday(1997_12_01, 1), Some(1));
        assert_eq!(first_weekday(1997_11_30, 7), Some(6));
        assert_eq!(first_weekday(0, 1), None);
        assert_eq!(first_weekday(1997_11_30, 0), None);
        for (format, expected) in [
            ("%H:%M:%S", Some(true)),
            ("%T", Some(true)),
            ("%r", Some(false)),
            ("%-I:%M:%S %p", Some(false)),
            ("%OH.%OM", Some(true)),
            ("%M", None),
            ("", None),
        ] {
            assert_eq!(has_24_hours(format), expected, "{format}");
        }
    }

    #[test]
    fn a_locale_that_is_not_there_tells_nothing() {
        assert_eq!(time_locale("xx_XX.nothing"), None);
        assert_eq!(locale_of("LC_TIME", |_| Some("C".into())), None);
    }
}
