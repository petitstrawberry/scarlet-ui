//! The settings of macOS. Its windows tell the color scheme.

use super::has_24_hours;
use block2::RcBlock;
use core::ptr::NonNull;
use objc2::rc::Retained;
use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
use objc2_foundation::{
    NSCalendar, NSCurrentLocaleDidChangeNotification, NSDateFormatter, NSLocale, NSNotification,
    NSNotificationCenter, NSNotificationName, NSObject, NSOperationQueue, ns_string,
};
use scarlet_ui_core::update_system_preferences;

type Observer = (Retained<NSNotificationCenter>, Retained<NSObject>);

pub(super) struct Watch([Observer; 2]);

impl Watch {
    pub(super) fn new() -> Self {
        read_motion();
        read_locale();
        // SAFETY: Both names are constants of the system.
        let (motion, locale) = unsafe {
            (
                NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
                NSCurrentLocaleDidChangeNotification,
            )
        };
        // SAFETY: These accessors have no preconditions.
        let (workspace, general) = unsafe {
            (
                NSWorkspace::sharedWorkspace().notificationCenter(),
                NSNotificationCenter::defaultCenter(),
            )
        };
        Self([
            observe(workspace, motion, read_motion),
            observe(general, locale, read_locale),
        ])
    }

    pub(super) fn window_focused(&self) {}
}

impl Drop for Watch {
    fn drop(&mut self) {
        for (center, observer) in &self.0 {
            // SAFETY: The center returned this observer.
            unsafe { center.removeObserver(observer) };
        }
    }
}

fn observe(
    center: Retained<NSNotificationCenter>,
    name: &NSNotificationName,
    changed: fn(),
) -> Observer {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| changed());
    // SAFETY: The block has the expected signature, borrows nothing, and runs
    // on the main queue.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(name),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    (center, observer)
}

fn read_motion() {
    // SAFETY: These accessors have no preconditions.
    let reduces =
        unsafe { NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() };
    update_system_preferences(|preferences| preferences.reduces_motion = Some(reduces));
}

fn read_locale() {
    // SAFETY: These accessors have no preconditions. In a template, `j` stands
    // for the hour as the user writes it.
    let (languages, first_weekday, hour) = unsafe {
        let locale = NSLocale::currentLocale();
        (
            NSLocale::preferredLanguages(),
            NSCalendar::currentCalendar().firstWeekday(),
            NSDateFormatter::dateFormatFromTemplate_options_locale(
                ns_string!("j"),
                0,
                Some(&locale),
            ),
        )
    };
    update_system_preferences(|preferences| {
        preferences.languages = languages.iter().map(|tag| tag.to_string()).collect();
        // They count from 1 for Sunday.
        preferences.first_weekday = (1..=7)
            .contains(&first_weekday)
            .then(|| first_weekday as u8 - 1);
        preferences.uses_24_hour_clock = hour.and_then(|hour| has_24_hours(&hour.to_string()));
    });
}
