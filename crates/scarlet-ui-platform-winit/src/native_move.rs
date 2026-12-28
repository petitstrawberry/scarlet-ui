//! Moving a window with the pointer through AppKit.
//!
//! AppKit moves the window itself, so that it neither depends on how fast the
//! application handles events nor loses window tiling and moving to another
//! space.
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSEvent, NSEventType};
use objc2_foundation::MainThreadMarker;

/// The mouse-down that a window can be moved from.
///
/// Kept from when it arrives. A move is only asked for once the event loop has
/// returned, and to make it return Winit posts an event of its own, which is
/// `NSApplication.currentEvent` by then.
pub(crate) struct PressEvent(Retained<NSEvent>);

impl PressEvent {
    /// Take the event being handled, if it is a press of the left button.
    pub(crate) fn current() -> Option<Self> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
        let event = app.currentEvent()?;
        (unsafe { event.r#type() } == NSEventType::LeftMouseDown).then_some(Self(event))
    }

    /// Let AppKit move the window until the button is released.
    ///
    /// # Returns
    ///
    /// Whether the event still has a window to move.
    pub(crate) fn move_window(&self) -> bool {
        let window = MainThreadMarker::new().and_then(|mtm| unsafe { self.0.window(mtm) });
        if let Some(window) = &window {
            window.performWindowDragWithEvent(&self.0);
        }
        window.is_some()
    }
}

/// Whether the left button is held right now, whatever events are still queued.
pub(crate) fn left_button_is_held() -> bool {
    unsafe { NSEvent::pressedMouseButtons() & 1 != 0 }
}
