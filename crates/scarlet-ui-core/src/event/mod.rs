//! Event types and handling for ScarletUI

use crate::input_environment::InputEnvironment;
use alloc::string::String;
use alloc::vec::Vec;

pub(crate) mod dispatcher;
mod gamepad;
mod shortcut;
pub(crate) mod touch;
pub use gamepad::{GamepadButton, GamepadEvent};

pub(crate) use dispatcher::WHEEL_DIRECTION_DISTANCE;
pub use dispatcher::{
    DragEvent, DragGesture, HoverPhase, LongPressEvent, LongPressGesture, PointerHover,
    PointerKind, TapEvent,
};
pub(crate) use dispatcher::EventDispatcher;
pub use dispatcher::{Phase, wheel_gesture_begins};
#[doc(hidden)]
pub use dispatcher::{GestureInput, GestureSpec, InputObserver, ObserverAction};
pub(crate) use shortcut::Registration;
pub use shortcut::{Shortcut, shortcut_is_registered};
pub(crate) use touch::TouchArena;
pub use touch::{
    GesturePhase, TouchChange, TouchDragAxis, TouchFrame, TouchGesture, TouchPhase,
};

/// UI Events
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Event {
    /// Quit event - application should exit
    Quit,

    /// The platform's runtime input-device environment changed.
    InputEnvironmentChanged(InputEnvironment),

    /// Platform notification of a new logical surface size (not a resize request).
    Resize { width: u32, height: u32 },

    /// Reserved edges changed, possibly without a surface resize. The backend
    /// must update PlatformWindow::safe_area_insets before emitting this event.
    SafeAreaChanged { insets: crate::geometry::EdgeInsets },

    /// Apply a confirmed fullscreen state and its logical backing size together.
    /// No frame may be painted between the decoration callback and resize.
    FullscreenConfigure {
        width: u32,
        height: u32,
        fullscreen: bool,
    },

    /// Window fullscreen state changed on the platform.
    FullscreenChanged { fullscreen: bool },

    /// The compositor presents this app scene without desktop window chrome.
    /// This does not change the application's explicit fullscreen state.
    TabletPresentationChanged { active: bool },

    /// Keyboard-covered rectangle in window-local logical coordinates.
    /// The backing surface and app layout keep their full size.
    InputPanelOcclusionChanged {
        occlusion: Option<crate::geometry::Rect>,
    },

    /// One compositor-paced frame opportunity is ready for this window.
    FrameReady {
        /// Compositor monotonic timestamp in nanoseconds. It never goes back, but
        /// two frames in a row can have the same one, as in a browser. Animations
        /// take their steps from a clock of their own.
        presentation_time_ns: u64,
    },

    /// The compositor started or stopped presenting this window.
    WindowSuspendedChanged {
        /// `true` while the compositor is not presenting this window.
        suspended: bool,
    },

    /// The platform surface was exposed and may have lost its old contents.
    /// The next frame repaints the whole window.
    Exposed,

    /// Window pointer-lock state changed on the platform.
    PointerLockChanged { locked: bool },

    /// Screen size changed
    ScreenSizeChanged { width: u32, height: u32 },

    /// Mouse event
    Mouse(MouseEvent),

    /// One target-local native direct-touch report.
    TouchFrame(TouchFrame),
    /// One contact routed to its captured widget path.
    Touch(TouchChange),
    /// A gesture accepted by the touch arena for that widget path.
    TouchGesture(TouchGesture),

    /// Current native modifier state, including modifier-only changes.
    ModifiersChanged(KeyModifiers),

    /// Keyboard event
    Keyboard(KeyEvent),
    /// Native gamepad snapshot, separate from optional menu navigation keys.
    Gamepad(GamepadEvent),

    /// Input event (from SWS)
    Input(InputEvent),

    /// Focus event
    Focus(FocusEvent),

    /// Lifecycle event
    Lifecycle(LifecycleEvent),

    /// Custom event with user data
    Custom { event_type: u32, data: Vec<u8> },

    /// Window control event (from Window titlebar buttons)
    Window(WindowEvent),

    /// Menu item activation (from SWS)
    MenuItemActivated {
        window_id: u32,
        menu_item_id: String,
    },

    /// IME preedit text for a text-input context.
    TextInputPreedit {
        context_id: u32,
        serial: u32,
        cursor_byte: u32,
        anchor_byte: u32,
        text: String,
        spans: Vec<u8>,
    },

    /// Reveal the focused caret within platform-visible window coordinates.
    /// `None` restores temporary keyboard occlusion scroll allowances.
    /// ScrollViews can extend trailing travel for bottom/right occlusion;
    /// leading-edge reveal remains bounded by the authored scroll origin.
    TextInputReveal {
        visible_rect: Option<crate::geometry::Rect>,
    },

    /// Platform selection in UTF-8 bytes of the surrounding text.
    TextInputSelection { cursor_byte: u32, anchor_byte: u32 },

    /// IME committed text for a text-input context.
    TextInputCommit {
        context_id: u32,
        serial: u32,
        text: String,
    },

    /// Request to delete surrounding text for a text-input context.
    TextInputDeleteSurroundingText {
        context_id: u32,
        serial: u32,
        before_bytes: u32,
        after_bytes: u32,
    },

    /// End of a text-input update batch.
    TextInputDone { context_id: u32, serial: u32 },
    /// The user explicitly closed the software keyboard for this editor.
    TextInputDismissed { context_id: u32, serial: u32 },
}

impl Event {
    /// Whether every coordinate and distance is a number.
    pub(crate) fn has_finite_coordinates(&self) -> bool {
        match self {
            Self::Mouse(event) => match *event {
                MouseEvent::Moved { x, y }
                | MouseEvent::Entered { x, y }
                | MouseEvent::Exited { x, y }
                | MouseEvent::RelativeMotion { dx: x, dy: y }
                | MouseEvent::ButtonPressed { x, y, .. }
                | MouseEvent::ButtonReleased { x, y, .. }
                | MouseEvent::ButtonCancelled { x, y, .. } => x.is_finite() && y.is_finite(),
                MouseEvent::Wheel {
                    delta_x,
                    delta_y,
                    x,
                    y,
                    ..
                } => [delta_x, delta_y, x, y].into_iter().all(f32::is_finite),
            },
            Self::TouchFrame(frame) => {
                (frame.changes.iter()).all(|change| change.x.is_finite() && change.y.is_finite())
            }
            _ => true,
        }
    }

    /// Motion may batch platform metadata refreshes, but must still be dispatched
    /// sample by sample: touch recognition and fling velocity need its history.
    pub(crate) fn is_continuous_motion(&self) -> bool {
        match self {
            Self::Mouse(MouseEvent::Moved { .. } | MouseEvent::RelativeMotion { .. }) => true,
            Self::Mouse(MouseEvent::Wheel {
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
                ..
            }) => true,
            Self::TouchFrame(frame) => {
                !frame.changes.is_empty()
                    && frame
                        .changes
                        .iter()
                        .all(|change| change.phase == TouchPhase::Move)
            }
            _ => false,
        }
    }
}

/// Mouse events.
///
/// Positions and distances are in logical pixels, with fractions: on a display
/// with a scale of 2, the pointer moves in steps of half a pixel. A view gets
/// positions in its own coordinates. A platform adapter must leave out an event
/// with a coordinate that is not finite.
///
/// Platform adapters that map a direct-touch contact into this compatibility
/// stream must end the contact with `ButtonReleased` or `ButtonCancelled`,
/// followed immediately by `Exited` at the terminal location. This guarantees
/// that the dispatcher clears hover after both activated and cancelled touch
/// contacts.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum MouseEvent {
    /// Mouse moved
    Moved { x: f32, y: f32 },
    /// Mouse entered an element
    Entered { x: f32, y: f32 },
    /// Mouse exited an element
    Exited { x: f32, y: f32 },

    /// Pointer motion relative to its previous position while pointer lock is active.
    RelativeMotion { dx: f32, dy: f32 },

    /// Mouse button pressed
    ButtonPressed {
        button: MouseButton,
        x: f32,
        y: f32,
        click_count: u8,
    },

    /// Mouse button released
    ButtonReleased {
        button: MouseButton,
        x: f32,
        y: f32,
        click_count: u8,
    },

    /// Mouse button interaction cancelled by the platform without activation.
    ///
    /// Direct-touch adapters emit this before the terminal [`Self::Exited`]
    /// event, so controls clear pressed state without committing an action.
    ButtonCancelled { button: MouseButton, x: f32, y: f32 },

    /// Mouse wheel scrolled.
    ///
    /// Positive deltas move the content right/down. Platform input policy
    /// applies the user's scroll-direction preference before delivery, and
    /// ScarletUI adapters preserve that normalized direction.
    ///
    /// Events of [`ScrollSource::Unknown`] and [`ScrollSource::Notches`] can all be
    /// [`WheelPhase::Moved`]. A pause between them ends a gesture then. A platform
    /// that knows when they happened can send the first of a gesture as
    /// [`WheelPhase::Started`], and has to do so for each gesture from then on.
    Wheel {
        delta_x: f32,
        delta_y: f32,
        x: f32,
        y: f32,
        phase: WheelPhase,
        source: ScrollSource,
    },
}

/// Phase of a wheel or trackpad scroll gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelPhase {
    /// A new scroll gesture started.
    Started,
    /// A scroll gesture moved.
    Moved,
    /// A scroll gesture ended normally.
    Ended,
    /// A scroll gesture was cancelled by the platform.
    Cancelled,
}

/// Physical source of a scroll event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScrollSource {
    /// A discrete mouse wheel or wheel-like device. One notch is 60 logical pixels,
    /// and parts of one are parts of that.
    Wheel,
    /// A high-resolution touchpad gesture.
    Trackpad,
    /// A platform source that could not be classified.
    Unknown,
    /// Whole notches of a wheel that the platform reports as the distance to
    /// scroll, as browsers do. A scroll view glides there instead of jumping.
    /// Anything that can also be a touchpad is [`Self::Unknown`].
    Notches,
}

/// How far one notch of a wheel goes in the events of [`ScrollSource::Wheel`], in
/// logical pixels. Window systems call a notch a line, however many lines of text
/// it stands for.
#[doc(hidden)]
pub const WHEEL_LINE: f32 = 60.0;

impl ScrollSource {
    /// Returns whether this source should keep a single scroll transaction target.
    ///
    /// # Returns
    ///
    /// `true` when events from this source should remain captured by the
    /// initially selected scroll view until the platform ends the gesture.
    pub const fn uses_transaction_capture(self) -> bool {
        matches!(self, Self::Trackpad)
    }
}

/// Mouse button
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// Keyboard modifier flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    /// Shift modifier state.
    pub shift: bool,
    /// Control modifier state.
    pub control: bool,
    /// Alt modifier state.
    pub alt: bool,
    /// Super/Command/Windows modifier state.
    pub super_key: bool,
}

impl KeyModifiers {
    /// Only Shift.
    pub const SHIFT: Self = Self::from_flags(true, false, false, false);
    /// Only Control.
    pub const CONTROL: Self = Self::from_flags(false, true, false, false);
    /// Only Alt, or Option.
    pub const ALT: Self = Self::from_flags(false, false, true, false);
    /// Only Super, Command or Windows.
    pub const SUPER: Self = Self::from_flags(false, false, false, true);

    /// These modifiers from flags, as window systems report them.
    pub const fn from_flags(shift: bool, control: bool, alt: bool, super_key: bool) -> Self {
        Self {
            shift,
            control,
            alt,
            super_key,
        }
    }

    /// Add the modifier of application shortcuts: Command on macOS, Control
    /// elsewhere. [`primary`](Self::primary) is then `true`.
    ///
    /// ```
    /// use scarlet_ui_core::event::KeyModifiers;
    ///
    /// let redo = KeyModifiers::SHIFT.with_primary();
    /// assert!(redo.shift && redo.primary());
    /// assert_eq!(KeyModifiers::SHIFT | KeyModifiers::ALT, KeyModifiers::from_flags(true, false, true, false));
    /// ```
    pub fn with_primary(mut self) -> Self {
        if cfg!(target_os = "macos") {
            self.super_key = true;
        } else {
            self.control = true;
        }
        self
    }

    /// Returns the application shortcut modifier state.
    ///
    /// Uses Command (Super/Meta) on macOS and Control on other platforms.
    ///
    /// # Returns
    ///
    /// `true` when the platform's primary modifier is pressed.
    pub fn primary(self) -> bool {
        if cfg!(target_os = "macos") {
            self.super_key
        } else {
            self.control
        }
    }

    /// Returns empty keyboard modifiers.
    ///
    /// # Returns
    ///
    /// A modifier set with Shift, Control, Alt, and Super all cleared.
    pub const fn empty() -> Self {
        Self {
            shift: false,
            control: false,
            alt: false,
            super_key: false,
        }
    }
}

/// The modifiers of both.
impl core::ops::BitOr for KeyModifiers {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            shift: self.shift || other.shift,
            control: self.control || other.control,
            alt: self.alt || other.alt,
            super_key: self.super_key || other.super_key,
        }
    }
}

/// Keyboard events
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum KeyEvent {
    /// Key pressed
    Pressed {
        keycode: KeyCode,
        modifiers: KeyModifiers,
    },

    /// Key released
    Released {
        keycode: KeyCode,
        modifiers: KeyModifiers,
    },

    /// Character received (Unicode)
    Char { c: char },
}

/// Key codes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyCode {
    Unknown,
    Escape,
    Enter,
    Tab,
    Backspace,
    Space,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
    Char(char),
}

/// Input event (from SWS input system)
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct InputEvent {
    pub timestamp: u64,
    pub event_type: u16,
    pub code: u16,
    pub value: i32,
}

impl InputEvent {
    /// One raw input event from the platform.
    pub const fn new(timestamp: u64, event_type: u16, code: u16, value: i32) -> Self {
        Self {
            timestamp,
            event_type,
            code,
            value,
        }
    }
}

/// Window control events
///
/// Fired when user interacts with window titlebar controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowEvent {
    /// Close button was clicked
    CloseRequested,
    /// Maximize button was clicked (expand to screen)
    MaximizeRequested,
    /// Restore button was clicked (restore from maximized/minimized)
    RestoreRequested,
    /// Minimize button was clicked
    MinimizeRequested,
    /// Titlebar was pressed to start interactive move
    MoveRequested,
}

/// Focus events
///
/// Fired when an element gains or loses keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusEvent {
    /// Element gained focus
    Gained,
    /// Element lost focus
    Lost,
}

/// Lifecycle events
///
/// Fired during element lifecycle: mount, unmount, appear, disappear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LifecycleEvent {
    /// Element was mounted to the tree
    Mount,
    /// Element will be unmounted from the tree
    Unmount,
    /// Element became visible on screen
    Appear,
    /// Element is no longer visible on screen
    Disappear,
}
