//! Platform abstraction for window systems.

use crate::buffer::Buffer;
use crate::element::{TextInputElementState, WindowSizeLimits};
use crate::error::Result;
use crate::event::Event;
use crate::geometry::Rect;
use crate::geometry::{EdgeInsets, Size};
use crate::input_environment::InputEnvironment;
use crate::renderer::PaintBackend;
use crate::views::{WindowInfo, window_type};
use alloc::boxed::Box;
use alloc::string::String;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

#[doc(inline)]
pub use crate::renderer::{CompositorBackendKind, RendererBackendKind};

/// A changed region of a window in physical pixels: x, y, width and height.
pub type DamageRect = (u32, u32, u32, u32);

/// Platform-specific defaults applied while building top-level windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlatformWindowDefaults {
    /// Whether ordinary custom-framed windows receive ScarletUI's standard shadow.
    pub standard_shadow: bool,
    /// Concrete frame and titlebar ownership preferred by this backend.
    pub decoration: WindowDecoration,
}

impl PlatformWindowDefaults {
    /// Create platform window defaults.
    ///
    /// # Arguments
    ///
    /// * `standard_shadow` - Whether normal custom-framed windows use a shadow.
    ///
    /// # Returns
    ///
    /// A platform-default snapshot.
    pub const fn new(standard_shadow: bool) -> Self {
        Self {
            standard_shadow,
            decoration: WindowDecoration::CUSTOM,
        }
    }

    /// Select the backend's preferred decoration without changing explicit app choices.
    pub const fn with_decoration(mut self, decoration: WindowDecoration) -> Self {
        self.decoration = decoration.resolve_with(WindowDecoration::CUSTOM);
        self
    }
}

impl Default for PlatformWindowDefaults {
    fn default() -> Self {
        Self::new(false)
    }
}

static PLATFORM_STANDARD_WINDOW_SHADOW: AtomicBool = AtomicBool::new(false);
static PLATFORM_WINDOW_DECORATION: AtomicU8 = AtomicU8::new(0);

pub(crate) fn install_platform_window_defaults(defaults: PlatformWindowDefaults) {
    PLATFORM_STANDARD_WINDOW_SHADOW.store(defaults.standard_shadow, Ordering::Release);
    let concrete = defaults.decoration.resolve_with(WindowDecoration::CUSTOM);
    let frame = match concrete.frame {
        WindowFrame::System => 1,
        WindowFrame::None => 2,
        _ => 0,
    };
    let title = match concrete.title_bar {
        WindowTitleBar::System => 1,
        WindowTitleBar::SystemOverlay => 3,
        WindowTitleBar::None => 2,
        _ => 0,
    };
    PLATFORM_WINDOW_DECORATION.store(frame | (title << 2), Ordering::Release);
}

fn platform_window_decoration() -> WindowDecoration {
    let bits = PLATFORM_WINDOW_DECORATION.load(Ordering::Acquire);
    let frame = match bits & 3 {
        1 => WindowFrame::System,
        2 => WindowFrame::None,
        _ => WindowFrame::Custom,
    };
    let title = match (bits >> 2) & 3 {
        1 => WindowTitleBar::System,
        2 => WindowTitleBar::None,
        3 => WindowTitleBar::SystemOverlay,
        _ => WindowTitleBar::Custom,
    };
    WindowDecoration::new(frame, title)
}

pub(crate) fn platform_standard_window_shadow() -> bool {
    PLATFORM_STANDARD_WINDOW_SHADOW.load(Ordering::Acquire)
}

/// Hint used by the window manager when placing a newly created window.
///
/// The compositor may adjust or ignore a placement request. Applications
/// should use this as an initial placement preference, not as ownership of
/// global screen coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowPlacement {
    /// Let the window manager apply its normal placement policy.
    #[default]
    Default,
    /// Place the window at the center of the current workarea.
    Centered,
    /// Request an absolute position in logical screen coordinates.
    At { x: i32, y: i32 },
}

/// Selects who owns the outer frame around a top-level window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowFrame {
    /// Use the current backend's preferred frame.
    #[default]
    PlatformDefault,
    /// ScarletUI draws the frame inside the window surface.
    Custom,
    /// The platform window manager draws its standard frame.
    System,
    /// No outer frame is drawn.
    None,
}

impl WindowFrame {
    /// Return whether ScarletUI owns and draws the frame.
    pub fn is_custom(self) -> bool {
        matches!(self, Self::Custom)
            || matches!(self, Self::PlatformDefault)
                && platform_window_decoration().frame.is_custom()
    }

    /// Return whether the platform window manager owns the frame.
    pub fn is_system(self) -> bool {
        matches!(self, Self::System)
            || matches!(self, Self::PlatformDefault)
                && platform_window_decoration().frame.is_system()
    }
}

/// Selects who owns the titlebar of a top-level window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowTitleBar {
    /// Use the current backend's preferred titlebar.
    #[default]
    PlatformDefault,
    /// ScarletUI draws the titlebar and window controls.
    Custom,
    /// The platform window manager draws its standard titlebar and controls.
    System,
    /// Native controls overlay application content without a separate titlebar.
    ///
    /// macOS Winit only. Requires a system frame. The title is hidden visually
    /// but retained for accessibility/window menus. Reserve a top strip (at
    /// least 28 logical pixels) and keep controls clear of the traffic lights.
    /// Applications provide their own drag region using `PlatformWindow::request_move`.
    SystemOverlay,
    /// No titlebar is drawn.
    None,
}

impl WindowTitleBar {
    /// Return whether ScarletUI owns and draws the titlebar.
    pub fn is_custom(self) -> bool {
        matches!(self, Self::Custom)
            || matches!(self, Self::PlatformDefault)
                && platform_window_decoration().title_bar.is_custom()
    }

    /// Return whether the platform window manager owns the titlebar.
    pub fn is_system(self) -> bool {
        matches!(self, Self::System | Self::SystemOverlay)
            || matches!(self, Self::PlatformDefault)
                && platform_window_decoration().title_bar.is_system()
    }
}

/// Independent frame and titlebar ownership for a top-level window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WindowDecoration {
    pub frame: WindowFrame,
    pub title_bar: WindowTitleBar,
}

impl WindowDecoration {
    /// Resolve ownership when the Window is built for its backend.
    pub const DEFAULT: Self = Self::new(
        WindowFrame::PlatformDefault,
        WindowTitleBar::PlatformDefault,
    );
    /// ScarletUI draws both the frame and titlebar.
    pub const CUSTOM: Self = Self::new(WindowFrame::Custom, WindowTitleBar::Custom);
    /// The platform window manager draws both the frame and titlebar.
    pub const SYSTEM: Self = Self::new(WindowFrame::System, WindowTitleBar::System);
    /// macOS native traffic lights over full-size application content.
    pub const SYSTEM_OVERLAY: Self = Self::new(WindowFrame::System, WindowTitleBar::SystemOverlay);
    /// Neither a frame nor titlebar is drawn.
    pub const NONE: Self = Self::new(WindowFrame::None, WindowTitleBar::None);

    /// Create a decoration configuration with independent ownership.
    pub const fn new(frame: WindowFrame, title_bar: WindowTitleBar) -> Self {
        Self { frame, title_bar }
    }

    /// Resolve backend-dependent fields, retaining all explicit ownership choices.
    pub const fn resolve_with(self, defaults: Self) -> Self {
        let frame = match self.frame {
            WindowFrame::PlatformDefault => match defaults.frame {
                WindowFrame::PlatformDefault => WindowFrame::Custom,
                other => other,
            },
            other => other,
        };
        let title_bar = match self.title_bar {
            WindowTitleBar::PlatformDefault => match defaults.title_bar {
                WindowTitleBar::PlatformDefault => WindowTitleBar::Custom,
                other => other,
            },
            other => other,
        };
        Self::new(frame, title_bar)
    }

    /// Resolve ownership using the active application backend.
    pub fn resolved(self) -> Self {
        self.resolve_with(platform_window_decoration())
    }

    /// Return whether ScarletUI draws any window chrome.
    pub fn has_custom_chrome(self) -> bool {
        self.frame.is_custom() || self.title_bar.is_custom()
    }

    /// Return whether any visible frame or titlebar is configured.
    pub fn is_visible(self) -> bool {
        let concrete = self.resolved();
        !matches!(concrete.frame, WindowFrame::None)
            || !matches!(concrete.title_bar, WindowTitleBar::None)
    }
}

impl Default for WindowDecoration {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Parameters used by a backend to create a window.
#[non_exhaustive]
pub struct WindowCreateRequest {
    /// Preferred display; positions are local to this display. None follows activation.
    pub output_id: Option<u32>,
    /// Stable application identifier.
    pub app_id: String,
    /// Initial window title.
    pub title: String,
    /// Initial logical window size.
    pub size: Size,
    /// Logical min/max constraints and resize policy known before creation.
    pub size_limits: WindowSizeLimits,
    /// Backend-specific window type.
    pub window_type: u32,
    /// Serialized top-level menu titles.
    pub menu_titles: String,
    /// Whether the window should receive focus when created.
    pub focus_on_create: bool,
    /// Whether focusing the window should activate the app.
    pub active_on_focus: bool,
    /// Whether the window contents are fully opaque.
    pub opaque: bool,
    /// Owner of the visible top-level window frame.
    pub decoration: WindowDecoration,
    /// Initial placement hint passed to the window manager.
    pub placement: WindowPlacement,
    /// Non-interactive decoration excluded from managed window geometry.
    pub window_geometry_insets: EdgeInsets,
}

impl WindowCreateRequest {
    /// Request a window with a frame of the platform, placed by the platform.
    ///
    /// It is a normal window that can be resized to any size, is opaque, and takes
    /// the focus. All fields can be changed afterwards:
    ///
    /// ```
    /// use scarlet_ui_core::element::WindowSizeLimits;
    /// use scarlet_ui_core::{Size, WindowCreateRequest, WindowPlacement};
    ///
    /// let mut request = WindowCreateRequest::new("org.example.notes", "Notes", Size::new(640.0, 480.0));
    /// request.placement = WindowPlacement::Centered;
    /// request.size_limits = WindowSizeLimits::between(Some(Size::new(320.0, 240.0)), None);
    /// ```
    pub fn new(app_id: impl Into<String>, title: impl Into<String>, size: Size) -> Self {
        Self {
            output_id: None,
            app_id: app_id.into(),
            title: title.into(),
            size,
            size_limits: WindowSizeLimits::between(None, None),
            window_type: window_type::NORMAL,
            menu_titles: String::new(),
            focus_on_create: true,
            active_on_focus: true,
            opaque: true,
            decoration: WindowDecoration::SYSTEM,
            placement: WindowPlacement::Default,
            window_geometry_insets: EdgeInsets::ZERO,
        }
    }

    /// Take over what the root [`Window`](crate::views::Window) asks for, as
    /// returned by [`RenderingPipeline::layout_initial`](crate::RenderingPipeline::layout_initial).
    ///
    /// It can be resized to any size, whatever the window asks for, since the
    /// limits are not part of [`WindowInfo`]. All fields can be changed afterwards.
    pub fn from_window(info: &WindowInfo) -> Self {
        Self {
            output_id: info.output_id,
            app_id: info.app_id.clone(),
            title: info.title.clone(),
            size: info.size,
            size_limits: WindowSizeLimits::between(None, None),
            window_type: info.window_type,
            menu_titles: info
                .menu_bar
                .as_ref()
                .map(|menu_bar| menu_bar.to_json())
                .unwrap_or_default(),
            focus_on_create: info.focus_on_create,
            active_on_focus: info.active_on_focus,
            opaque: info.platform_surface_is_opaque(),
            decoration: info.decoration,
            placement: info.placement,
            window_geometry_insets: info.window_geometry_insets,
        }
    }
}

/// Surface-local material and input region in logical pixels. A backdrop
/// samples the already composed scene, before this window's sharp content.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SurfaceRegion {
    pub rect: Rect,
    pub corner_radius: f32,
    pub blur_radius: f32,
    pub accepts_input: bool,
}

impl SurfaceRegion {
    /// A region that takes input and does not blur what is behind it.
    pub const fn new(rect: Rect, corner_radius: f32) -> Self {
        Self {
            rect,
            corner_radius,
            blur_radius: 0.0,
            accepts_input: true,
        }
    }

    /// Blur what is behind the region. Zero blurs nothing.
    pub const fn blur_radius(mut self, radius: f32) -> Self {
        self.blur_radius = radius;
        self
    }

    /// Set whether the region takes input.
    pub const fn accepts_input(mut self, accepts: bool) -> Self {
        self.accepts_input = accepts;
        self
    }
}

/// Creates platform windows for the application runner.
pub trait PlatformBackend {
    /// Return visual defaults for top-level windows created by this backend.
    ///
    /// # Returns
    ///
    /// Platform-specific defaults installed before scene construction.
    fn window_defaults(&mut self) -> PlatformWindowDefaults {
        PlatformWindowDefaults::default()
    }

    /// Return the input environment to install before initial scene layout.
    ///
    /// Backends that do not implement device discovery retain compact desktop
    /// behavior through this backwards-compatible default.
    fn initial_input_environment(&mut self) -> InputEnvironment {
        InputEnvironment::desktop()
    }

    /// Return the current output scale in milli-units.
    fn output_scale_milli(&mut self) -> u32;

    /// Create a new platform window for the supplied request.
    fn create_window(&mut self, request: WindowCreateRequest) -> Result<Box<dyn PlatformWindow>>;

    /// Create a window that keeps its size and position under `key` from one
    /// run of the application to the next.
    ///
    /// What was kept replaces the size and placement of the request. Backends
    /// for systems where windows do not place themselves ignore the key.
    fn create_remembered_window(
        &mut self,
        request: WindowCreateRequest,
        _key: &str,
    ) -> Result<Box<dyn PlatformWindow>> {
        self.create_window(request)
    }

    /// Show a notification of the system, and report the outcome to `receipt`
    /// when it is known. This must not block.
    fn show_notification(
        &mut self,
        _notification: crate::notification::Notification,
        receipt: crate::notification::NotificationHandle,
    ) {
        receipt.complete(Err(crate::notification::NotificationError::Unsupported(
            "notifications are not available on this system".into(),
        )));
    }

    /// Drive application ticks inside the native event loop when required by
    /// the window system. A tick returns its next wake delay, or `None` to exit.
    /// The delay is `Duration::MAX` if nothing is due. That needs a window with a
    /// [`waker`](PlatformWindow::waker), which has to end the wait then, as has
    /// everything else that `waker` speaks of.
    /// The callback receives a backend valid for creating windows in that
    /// native callback. Return `false` to retain the portable polling runner.
    fn run_event_loop(
        &mut self,
        _tick: &mut dyn FnMut(&mut dyn PlatformBackend) -> Result<Option<core::time::Duration>>,
    ) -> Result<bool> {
        Ok(false)
    }

    /// Handle that ends the backend's wait from any thread, as a window's
    /// [`waker`](PlatformWindow::waker) does. The runner waits on it while
    /// it has no window, instead of going round every 16 ms. Anything that
    /// changes what the runner does must then end the wait through it.
    ///
    /// Backends whose loop cannot be woken keep the default.
    fn waker(&self) -> Option<crate::application::ApplicationWaker> {
        None
    }
}

/// Platform-independent window interface
///
/// PlatformWindow abstracts platform-specific window functionality,
/// allowing ScarletUI to work with different window systems.
///
/// Only what every window has is required. An operation that the system does not
/// have keeps its default: a request returns
/// [`Error::WindowOperationUnsupported`](crate::error::Error::WindowOperationUnsupported),
/// and a hint is ignored.
pub trait PlatformWindow: Any {
    /// Return a window-bound asynchronous service for the real platform clipboard.
    /// Unsupported backends never substitute a private app-local buffer.
    fn text_clipboard(
        &self,
    ) -> core::result::Result<crate::clipboard::TextClipboard, crate::clipboard::ClipboardError>
    {
        Err(crate::clipboard::ClipboardError::Unsupported)
    }
    /// Begin owner-bound selection on the UI thread without blocking the event loop.
    /// Existing/custom backends explicitly report unsupported by default.
    fn begin_file_dialog(
        &mut self,
        _options: &crate::file_dialog::FileDialog,
    ) -> core::result::Result<
        Box<dyn crate::file_dialog::FileDialogSession>,
        crate::file_dialog::FileDialogError,
    > {
        Err(crate::file_dialog::FileDialogError::Unsupported(
            "file dialogs unavailable on this backend".into(),
        ))
    }

    /// Poll for events (returns None if no events available)
    fn poll_event(&mut self) -> Option<Event>;

    /// Take the next change of a drag of files from another application.
    ///
    /// The runner asks after it has handled the events of a cycle. Report where
    /// the files are as [`FileDrag::Moved`](crate::file_drop::FileDrag::Moved)
    /// each time that changes, and end with one of the others.
    fn poll_file_drag(&mut self) -> Option<crate::file_drop::FileDrag> {
        None
    }

    /// Wait until more events arrive or the timeout expires.
    fn wait_for_event(&mut self, timeout: Duration) {
        std::thread::sleep(timeout);
    }

    /// Handle that ends the current or next [`Self::wait_for_event`] early,
    /// from any thread. Platforms without one only notice other threads when
    /// the runner's idle timeout expires.
    ///
    /// Providing one also lets the runner wait for seconds at a time. Anything
    /// the platform wants noticed, including a changed size, scale or safe
    /// area, must then end the wait or be reported by [`Self::has_pending_work`].
    fn waker(&self) -> Option<crate::application::ApplicationWaker> {
        None
    }

    /// Whether this window has unfinished work, such as a failed request to
    /// repeat, that needs another cycle although no event will announce it.
    fn has_pending_work(&self) -> bool {
        false
    }

    /// Return the window output scale in milli-units.
    fn output_scale_milli(&self) -> u32 {
        1000
    }

    /// Return the renderer selected for this window.
    ///
    /// # Returns
    ///
    /// The renderer backend used for frames presented to this window.
    fn renderer_backend(&self) -> RendererBackendKind {
        RendererBackendKind::Cpu
    }

    /// Return the compositor selected by the platform window server.
    ///
    /// # Returns
    ///
    /// The reported compositor backend, or `Unknown` when unavailable.
    fn compositor_backend(&self) -> CompositorBackendKind {
        CompositorBackendKind::Unknown
    }

    /// Return whether this window supports compositor-paced frame callbacks.
    ///
    /// # Returns
    ///
    /// `true` when [`Self::request_frame`] can provide one-shot frame grants.
    fn frame_callbacks_supported(&self) -> bool {
        false
    }

    /// Request one compositor-paced frame opportunity.
    ///
    /// Backends without frame callback support retain the runner's existing
    /// timer pacing through this backwards-compatible no-op default.
    ///
    /// # Returns
    ///
    /// `Ok(())` after the request is accepted or when callbacks are unsupported.
    fn request_frame(&mut self) -> Result<()> {
        Ok(())
    }

    /// Take the platform-owned external paint backend, when one is available.
    ///
    /// This method is called once during window setup. Returning an error keeps
    /// strict backend selection failures visible to the application runner.
    ///
    /// # Returns
    ///
    /// An external backend, `None` for CPU rendering, or an initialization error.
    fn take_paint_backend(&mut self) -> Result<Option<Box<dyn PaintBackend>>> {
        Ok(None)
    }

    /// Present a buffer to the screen
    fn present(&mut self, buffer: &Buffer);

    /// Present a buffer to the screen with optional physical damage rectangles.
    ///
    /// # Arguments
    ///
    /// * `buffer` - Pixel buffer to present
    /// * `damage` - Physical pixel regions to update, or `None` for the whole buffer
    fn present_with_damage(&mut self, buffer: &Buffer, damage: Option<&[DamageRect]>) {
        let _ = damage;
        self.present(buffer);
    }

    /// Set the window title
    fn set_title(&mut self, title: &str);

    /// Get the complete platform-surface size.
    ///
    /// # Returns
    ///
    /// The logical backing-surface size, including non-interactive decoration
    /// such as client-rendered shadow outsets.
    fn size(&self) -> Size;

    /// System-reserved edges inside this window, in logical pixels.
    ///
    /// Backends read the OS/browser safe-area API and report changes with
    /// [`Event::SafeAreaChanged`]. Return zero when the platform has already
    /// constrained the surface to its safe area, so it is not inset twice.
    /// Built-in Window content respects these edges; its background still
    /// covers the complete surface. Desktop backends default to zero.
    fn safe_area_insets(&self) -> EdgeInsets {
        EdgeInsets::ZERO
    }

    /// Get the managed visible window-body size.
    ///
    /// Backends without separate surface and window geometry return
    /// [`Self::size`].
    ///
    /// # Returns
    ///
    /// The logical size used for placement, hit testing, and application
    /// content layout.
    fn managed_size(&self) -> Size {
        self.size()
    }

    /// Get the window backing-store size in physical pixels.
    fn physical_size(&self) -> (u32, u32) {
        let size = self.size();
        let scale_milli = self.output_scale_milli().max(1) as f32;
        (
            libm::roundf(size.width * scale_milli / 1000.0).max(1.0) as u32,
            libm::roundf(size.height * scale_milli / 1000.0).max(1.0) as u32,
        )
    }

    /// Resize the complete platform surface.
    ///
    /// # Arguments
    ///
    /// * `width` - New logical backing-surface width.
    /// * `height` - New logical backing-surface height.
    ///
    /// # Returns
    ///
    /// `Ok(())` when the platform accepted the surface resize.
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;

    /// Apply a size reported by the platform, without requesting another
    /// native window resize.
    ///
    /// The runner calls this for [`crate::event::Event::Resize`]. Native
    /// backends should update only their local backing state here: a queued
    /// notification can describe an older size than the current OS window.
    /// The default preserves the backing-allocation handshake of legacy
    /// backends whose `resize` also applies a configure.
    fn apply_resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.resize(width, height)
    }

    /// Resize the managed visible window body.
    ///
    /// Backends with client-side decoration add their configured outsets before
    /// resizing the complete surface. Other backends delegate to [`Self::resize`].
    ///
    /// # Arguments
    ///
    /// * `width` - New logical managed-body width.
    /// * `height` - New logical managed-body height.
    ///
    /// # Returns
    ///
    /// `Ok(())` when the platform accepted the managed resize.
    fn resize_managed(&mut self, width: u32, height: u32) -> Result<()> {
        self.resize(width, height)
    }

    /// Close the window
    fn close(&mut self) -> Result<()>;

    /// Minimize the window (hide it)
    fn minimize(&mut self) -> Result<()> {
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// Maximize the window within the platform workarea.
    ///
    /// Maximized state remains distinct from fullscreen state and normally
    /// leaves shell UI such as panels visible.
    fn maximize(&mut self) -> Result<()> {
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// Set whether the window occupies an entire output in fullscreen mode.
    ///
    /// Fullscreen remains distinct from maximized state. Implementations may
    /// reject an enabled request when another window owns the output fullscreen
    /// slot.
    ///
    /// # Arguments
    ///
    /// * `fullscreen` - `true` to enter fullscreen, or `false` to leave it
    ///
    /// # Returns
    ///
    /// `Ok(())` when the platform accepted the request.
    fn set_fullscreen(&mut self, fullscreen: bool) -> Result<()> {
        let _ = fullscreen;
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// Request or release OS-level pointer lock for this window.
    ///
    /// # Arguments
    ///
    /// * `locked` - `true` to hide and constrain the pointer, or `false` to release it
    ///
    /// # Returns
    ///
    /// `Ok(())` when the backend accepted the request. Backends without
    /// pointer-lock support return [`crate::error::Error::PointerLockUnsupported`].
    fn set_pointer_lock(&mut self, locked: bool) -> Result<()> {
        let _ = locked;
        Err(crate::error::Error::PointerLockUnsupported)
    }

    /// Return the pointer-lock state confirmed by the platform backend.
    ///
    /// # Returns
    ///
    /// `true` only while the backend considers pointer lock active.
    fn pointer_locked(&self) -> bool {
        false
    }

    /// Restore the window from minimized or maximized state.
    ///
    /// This does not leave fullscreen state; call [`Self::set_fullscreen`]
    /// with `false` for that transition.
    fn restore(&mut self) -> Result<()> {
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// Focus and raise the window through the platform window manager.
    ///
    /// Backends that cannot explicitly request focus may leave this as a
    /// no-op. Window managers remain free to reject the request.
    fn focus(&mut self) -> Result<()> {
        Ok(())
    }

    /// Ask the user to look at this window, without raising it.
    ///
    /// # Returns
    ///
    /// Whether the system was asked. `false` where windows cannot do this.
    fn request_attention(&mut self) -> bool {
        false
    }

    /// Request that the window manager begins an interactive move
    fn request_move(&mut self) -> Result<()> {
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// Move a window to a specific position
    fn move_window(&mut self, x: i32, y: i32) -> Result<()> {
        let _ = (x, y);
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// Get the screen size
    fn get_screen_size(&mut self) -> Result<(u32, u32)> {
        Err(crate::error::Error::WindowOperationUnsupported)
    }

    /// The number of this window, which no other window of the backend has.
    /// Menu activations name the window by it.
    fn surface_id(&self) -> u32;

    /// Get the backend-native window ID as a backend-neutral integer.
    fn platform_window_id(&self) -> u64 {
        self.surface_id() as u64
    }

    /// Return mutable Any for backend-specific escape hatches.
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// Set whether the user can resize the window. The default ignores it.
    fn set_resizable(&mut self, resizable: bool) -> Result<()> {
        let _ = resizable;
        Ok(())
    }

    /// Set whether the window contents are fully opaque.
    fn set_opaque(&mut self, opaque: bool) -> Result<()> {
        let _ = opaque;
        Ok(())
    }
    /// Select native gamepad delivery and optional menu navigation for this window.
    fn set_gamepad_input(&mut self, _enabled: bool, _navigation: bool) -> Result<()> {
        Ok(())
    }

    /// Set backdrop areas and optionally limit pointer targeting to the input
    /// regions. An empty restricted list makes a surface pass through input.
    /// Backends without compositor materials keep their normal appearance.
    fn set_surface_regions(
        &mut self,
        _restrict_input: bool,
        _regions: &[SurfaceRegion],
    ) -> Result<()> {
        Ok(())
    }

    /// Tell the colors of the window, for what the backend draws itself around
    /// the content, such as a menu bar. Called before the first menu is
    /// installed, and each time the colors have changed.
    fn set_palette(&mut self, _palette: &crate::color::ColorPalette) {}

    /// Take the menus of the window, as JSON or empty for none. The default
    /// leaves them out.
    fn set_menu_titles(&mut self, menu_titles: &str) -> Result<()> {
        let _ = menu_titles;
        Ok(())
    }

    /// Install a shared menu model. Native backends retain their existing JSON bridge.
    fn set_menu_model(&mut self, model: &crate::menu_model::MenuBarModel) -> Result<()> {
        self.set_menu_titles(&model.to_json())
    }

    /// Opt in to refreshed menu models after scene presentation (for in-canvas menus).
    fn wants_menu_model_updates(&self) -> bool {
        false
    }

    /// Synchronize shared-popup keyboard ownership before text input state.
    fn sync_context_menu(&mut self, _open: bool) {}

    /// Whether assistive technology is reading this window. The pipeline
    /// describes its content only while this returns true.
    fn accessibility_active(&mut self) -> bool {
        false
    }

    /// Publish the content of the window to assistive technology.
    fn sync_accessibility(&mut self, _tree: crate::accessibility::AccessibilityTree) {}

    /// Take the next action that assistive technology asked for. Return it
    /// once, on the thread that polls events.
    fn poll_accessibility_action(
        &mut self,
    ) -> Option<crate::accessibility::AccessibilityActionRequest> {
        None
    }

    /// The application moved the focus to an editor. Show the software keyboard
    /// if the person uses touch. Comes right before the
    /// [`sync_text_input`](Self::sync_text_input) that tells about the editor.
    /// Without this method, the keyboard opens for a tap on an editor only.
    fn request_software_keyboard(&mut self) {}

    /// Synchronize focused text-input state with the backend.
    fn sync_text_input(&mut self, _state: Option<&TextInputElementState>) {}

    fn raw_window_handle(&self) -> Option<raw_window_handle::RawWindowHandle> {
        None
    }

    fn raw_display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu_model::MenuBarModel;
    use crate::pipeline::RenderingPipeline;
    use crate::view::View;
    use crate::views::{Text, Window};

    fn info(window: Window<Text>) -> WindowInfo {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial()
    }

    #[test]
    fn a_request_takes_over_what_the_window_asks_for() {
        let window = || {
            Window::new("Notes", Text::new("content"))
                .app_id("org.example.notes")
                .size(Size::new(320.0, 240.0))
        };
        let mut system = info(window().decoration(WindowDecoration::SYSTEM));
        system.output_id = Some(3);
        system.window_type = window_type::ALWAYS_ON_TOP;
        system.focus_on_create = false;
        system.active_on_focus = false;
        system.placement = WindowPlacement::At { x: 4, y: 5 };
        system.menu_bar = Some(MenuBarModel::new(alloc::vec![]));
        let custom = info(window().decoration(WindowDecoration::CUSTOM).shadow(true));

        for (info, opaque) in [(system, true), (custom, false)] {
            let request = WindowCreateRequest::from_window(&info);
            assert_eq!(request.output_id, info.output_id);
            assert_eq!(request.app_id, "org.example.notes");
            assert_eq!(request.title, "Notes");
            assert_eq!(request.size, info.size);
            assert_eq!(request.window_type, info.window_type);
            assert_eq!(
                request.menu_titles,
                info.menu_bar.map_or(String::new(), |menu| menu.to_json())
            );
            assert_eq!(request.focus_on_create, info.focus_on_create);
            assert_eq!(request.active_on_focus, info.active_on_focus);
            assert_eq!(request.opaque, opaque);
            assert_eq!(request.decoration, info.decoration);
            assert_eq!(request.placement, info.placement);
            assert_eq!(request.window_geometry_insets, info.window_geometry_insets);
            assert!(request.size_limits.resizable && request.size_limits.is_empty());
        }
    }

    #[test]
    fn a_new_request_is_for_a_normal_window_that_can_be_resized() {
        let request = WindowCreateRequest::new("app", "Title", Size::new(10.0, 20.0));
        assert!(request.size_limits.resizable && request.size_limits.is_empty());
        assert!(request.opaque && request.focus_on_create && request.active_on_focus);
        assert_eq!(request.window_type, window_type::NORMAL);
        assert_eq!(request.decoration, WindowDecoration::SYSTEM);
        assert_eq!(request.placement, WindowPlacement::Default);
    }
}
