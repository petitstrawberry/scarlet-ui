//! What the desktop portal tells: its color scheme and whether it animates.
//!
//! A thread asks it, as the portal can take its time to start, and then waits
//! for changes. Without a session bus or a portal it ends at once.

use scarlet_ui_core::{ColorScheme, SystemPreferences, update_system_preferences};
use std::collections::HashMap;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

const APPEARANCE: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";

pub(super) fn watch() {
    let thread = std::thread::Builder::new().name("system-settings".into());
    // Without a thread the settings stay unknown.
    let _ = thread.spawn(|| {
        let _ = follow();
    });
}

fn follow() -> zbus::Result<()> {
    let connection = Connection::session()?;
    let portal = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )?;
    // Listen first, so that no change is missed in between.
    let changes = portal.receive_signal("SettingChanged")?;
    let all: HashMap<String, HashMap<String, OwnedValue>> =
        portal.call("ReadAll", &(vec![APPEARANCE, GNOME],))?;
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let mut settings = Settings {
        is_gnome: desktop.split(':').any(|name| name == "GNOME"),
        ..Settings::default()
    };
    for (namespace, values) in &all {
        for (key, value) in values {
            settings.set(namespace, key, value);
        }
    }
    update_system_preferences(|preferences| settings.tell(preferences));
    for change in changes {
        let body = change.body();
        let Ok((namespace, key, value)) = body.deserialize::<(&str, &str, Value<'_>)>() else {
            continue;
        };
        if settings.set(namespace, key, &value) {
            update_system_preferences(|preferences| settings.tell(preferences));
        }
    }
    Ok(())
}

#[derive(Default)]
struct Settings {
    /// Whether the settings of GNOME are what the user chose. Other desktops
    /// can report their defaults.
    is_gnome: bool,
    scheme: Option<ColorScheme>,
    reduces_motion: Option<bool>,
    animates: Option<bool>,
    uses_24_hour_clock: Option<bool>,
}

impl Settings {
    /// Take over a setting. Return whether it is one of those used here.
    fn set(&mut self, namespace: &str, key: &str, value: &Value<'_>) -> bool {
        let mut value = value;
        while let Value::Value(inner) = value {
            value = inner;
        }
        match (namespace, key, value) {
            (APPEARANCE, "color-scheme", Value::U32(scheme)) => {
                self.scheme = match scheme {
                    1 => Some(ColorScheme::Dark),
                    2 => Some(ColorScheme::Light),
                    _ => None,
                };
            }
            (APPEARANCE, "reduced-motion", Value::U32(reduced)) => {
                self.reduces_motion = Some(*reduced == 1);
            }
            (GNOME, "enable-animations", Value::Bool(animates)) => self.animates = Some(*animates),
            (GNOME, "clock-format", Value::Str(format)) => {
                self.uses_24_hour_clock = match format.as_str() {
                    "24h" => Some(true),
                    "12h" => Some(false),
                    _ => None,
                };
            }
            _ => return false,
        }
        true
    }

    fn tell(&self, preferences: &mut SystemPreferences) {
        preferences.color_scheme = self.scheme;
        // Animations are on unless somebody turned them off.
        let is_still = self.animates == Some(false);
        preferences.reduces_motion = match (self.reduces_motion, self.animates) {
            (None, None) => None,
            (reduces, _) => Some(is_still || reduces == Some(true)),
        };
        if self.is_gnome && self.uses_24_hour_clock.is_some() {
            preferences.uses_24_hour_clock = self.uses_24_hour_clock;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(settings: &Settings) -> SystemPreferences {
        let mut preferences = SystemPreferences::default();
        settings.tell(&mut preferences);
        preferences
    }

    #[test]
    fn the_portal_tells_scheme_motion_and_clock() {
        let mut settings = Settings::default();
        assert_eq!(told(&settings), SystemPreferences::default());
        // Values come wrapped in another one from some portals.
        let dark = Value::Value(Box::new(Value::U32(1)));
        assert!(settings.set(APPEARANCE, "color-scheme", &dark));
        assert_eq!(told(&settings).color_scheme, Some(ColorScheme::Dark));
        settings.set(APPEARANCE, "color-scheme", &Value::U32(2));
        assert_eq!(told(&settings).color_scheme, Some(ColorScheme::Light));
        settings.set(APPEARANCE, "color-scheme", &Value::U32(0));
        assert_eq!(told(&settings).color_scheme, None, "no preference");

        settings.set(GNOME, "enable-animations", &Value::Bool(true));
        assert_eq!(told(&settings).reduces_motion, Some(false));
        settings.set(APPEARANCE, "reduced-motion", &Value::U32(1));
        assert_eq!(told(&settings).reduces_motion, Some(true));
        settings.set(APPEARANCE, "reduced-motion", &Value::U32(0));
        assert_eq!(told(&settings).reduces_motion, Some(false));
        settings.set(GNOME, "enable-animations", &Value::Bool(false));
        assert_eq!(told(&settings).reduces_motion, Some(true));

        settings.set(GNOME, "clock-format", &Value::from("12h"));
        assert_eq!(told(&settings).uses_24_hour_clock, None);
        settings.is_gnome = true;
        assert_eq!(told(&settings).uses_24_hour_clock, Some(false));
        assert!(!settings.set(GNOME, "font-name", &Value::from("Sans")));
        assert!(!settings.set(GNOME, "clock-format", &Value::U32(1)));
    }
}
