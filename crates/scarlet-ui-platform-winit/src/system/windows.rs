//! The settings of Windows. Its windows tell the color scheme.
//!
//! The event loop does not pass on that another setting changed, so they are
//! read again when a window gets the focus: they change in another window.

use super::has_24_hours;
use scarlet_ui_core::update_system_preferences;
use std::ffi::c_void;

const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
const MUI_LANGUAGE_NAME: u32 = 0x8;
const LOCALE_STIMEFORMAT: u32 = 0x1003;
const LOCALE_IFIRSTDAYOFWEEK: u32 = 0x100C;
const LOCALE_NAME_MAX_LENGTH: usize = 85;

#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, notify: u32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetUserPreferredUILanguages(
        flags: u32,
        count: *mut u32,
        names: *mut u16,
        length: *mut u32,
    ) -> i32;
    fn GetUserDefaultLocaleName(name: *mut u16, length: i32) -> i32;
    fn GetLocaleInfoEx(name: *const u16, kind: u32, data: *mut u16, length: i32) -> i32;
}

pub(super) struct Watch;

impl Watch {
    pub(super) fn new() -> Self {
        read();
        Self
    }

    pub(super) fn window_focused(&self) {
        read();
    }
}

fn read() {
    let animates = client_area_animation();
    let languages = languages();
    let first_weekday = locale_info(LOCALE_IFIRSTDAYOFWEEK);
    let time = locale_info(LOCALE_STIMEFORMAT);
    update_system_preferences(|preferences| {
        preferences.reduces_motion = animates.map(|animates| !animates);
        preferences.languages = languages;
        // They count from 0 for Monday.
        preferences.first_weekday = first_weekday
            .and_then(|day| day.parse::<u8>().ok())
            .filter(|day| *day < 7)
            .map(|day| (day + 1) % 7);
        preferences.uses_24_hour_clock = time.and_then(|format| has_24_hours(&format));
    });
}

fn client_area_animation() -> Option<bool> {
    let mut animates = 0_i32;
    // SAFETY: This action writes one BOOL.
    let read = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animates).cast(), 0)
    };
    (read != 0).then_some(animates != 0)
}

/// The display languages, or that of the regional format.
fn languages() -> Vec<String> {
    let (mut count, mut length) = (0, 0);
    // SAFETY: Without a buffer this only writes the length that one needs.
    let known = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut length,
        )
    };
    let mut names = vec![0_u16; length as usize];
    // SAFETY: The buffer has `length` elements.
    if known != 0
        && !names.is_empty()
        && unsafe {
            GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                names.as_mut_ptr(),
                &mut length,
            )
        } != 0
    {
        let languages: Vec<_> = (names.split(|unit| *unit == 0))
            .filter(|name| !name.is_empty())
            .map(String::from_utf16_lossy)
            .collect();
        if !languages.is_empty() {
            return languages;
        }
    }
    let mut name = [0_u16; LOCALE_NAME_MAX_LENGTH];
    // SAFETY: The buffer has the length that is passed.
    let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    text(&name, length).into_iter().collect()
}

/// What the user chose for the regional format.
fn locale_info(kind: u32) -> Option<String> {
    let mut data = [0_u16; 80];
    // SAFETY: The buffer has the length that is passed, and no name stands for
    // the locale of the user.
    let length =
        unsafe { GetLocaleInfoEx(std::ptr::null(), kind, data.as_mut_ptr(), data.len() as i32) };
    text(&data, length)
}

/// A result whose length includes the zero at its end, and is 0 for none.
fn text(data: &[u16], length: i32) -> Option<String> {
    let length = usize::try_from(length).ok()?.checked_sub(1)?;
    let text = data.get(..length).filter(|text| !text.is_empty())?;
    Some(String::from_utf16_lossy(text))
}
