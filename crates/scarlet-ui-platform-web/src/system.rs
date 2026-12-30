//! What the browser tells about the settings of the user.
//!
//! They are read when the canvas starts and when the browser reports a change.

use scarlet_ui_core::{ColorScheme, update_system_preferences};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{EventTarget, Window};

const DARK: &str = "(prefers-color-scheme: dark)";
const LESS_MOTION: &str = "(prefers-reduced-motion: reduce)";

/// Read everything, and return what reports which change.
pub(crate) fn watch(browser: &Window) -> Vec<(EventTarget, &'static str, fn())> {
    read_scheme();
    read_motion();
    read_languages();
    let mut watched: Vec<(EventTarget, &'static str, fn())> =
        vec![(browser.clone().into(), "languagechange", read_languages)];
    for (query, read) in [(DARK, read_scheme as fn()), (LESS_MOTION, read_motion)] {
        if let Ok(Some(list)) = browser.match_media(query) {
            watched.push((list.into(), "change", read));
        }
    }
    watched
}

fn matches(query: &str) -> Option<bool> {
    let list = web_sys::window()?.match_media(query).ok()??;
    Some(list.matches())
}

fn read_scheme() {
    let scheme = matches(DARK).map(|is_dark| {
        if is_dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    });
    update_system_preferences(|preferences| preferences.color_scheme = scheme);
}

fn read_motion() {
    let reduces = matches(LESS_MOTION);
    update_system_preferences(|preferences| preferences.reduces_motion = reduces);
}

fn read_languages() {
    let languages = web_sys::window()
        .map(|window| window.navigator().languages())
        .map(|languages| languages.iter().filter_map(|tag| tag.as_string()).collect())
        .unwrap_or_default();
    let (first_weekday, uses_24_hour_clock) = conventions().unwrap_or_default();
    update_system_preferences(|preferences| {
        preferences.languages = languages;
        preferences.first_weekday = first_weekday;
        preferences.uses_24_hour_clock = uses_24_hour_clock;
    });
}

/// The first day of the week, which not every browser knows, and whether the
/// clock has 24 hours, both for the default locale of the browser.
fn conventions() -> Option<(Option<u8>, Option<bool>)> {
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"hour".into(), &"numeric".into()).ok()?;
    let format = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &options);
    let resolved = format.resolved_options();
    let uses_24_hour_clock = text(&resolved, "hourCycle").map(|cycle| cycle.starts_with("h2"));
    let first_weekday = text(&resolved, "locale").and_then(|locale| first_weekday(&locale));
    Some((first_weekday, uses_24_hour_clock))
}

fn text(object: &JsValue, name: &str) -> Option<String> {
    get(object, name)?.as_string()
}

fn get(object: &JsValue, name: &str) -> Option<JsValue> {
    let value = js_sys::Reflect::get(object, &name.into()).ok()?;
    (!value.is_undefined() && !value.is_null()).then_some(value)
}

fn first_weekday(locale: &str) -> Option<u8> {
    let intl = get(&js_sys::global(), "Intl")?;
    let constructor: js_sys::Function = get(&intl, "Locale")?.dyn_into().ok()?;
    let locale = js_sys::Reflect::construct(&constructor, &js_sys::Array::of1(&locale.into()));
    let locale = locale.ok()?;
    // It was a property before it became a method.
    let week = match get(&locale, "getWeekInfo") {
        Some(method) => method.dyn_ref::<js_sys::Function>()?.call0(&locale).ok()?,
        None => get(&locale, "weekInfo")?,
    };
    // Monday is 1 and Sunday 7.
    let day = get(&week, "firstDay")?.as_f64()? as u8;
    (1..=7).contains(&day).then_some(day % 7)
}
