#![cfg(not(target_os = "scarlet"))]

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};
use core::num::NonZeroU32;
use core::sync::atomic::{AtomicU32, Ordering};
use scarlet_ui_core::buffer::Buffer;
use scarlet_ui_core::platform::DamageRect;
use scarlet_ui_core::element::TextInputElementState;
use scarlet_ui_core::error::{Error, Result};
use scarlet_ui_core::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, ScrollSource,
    TouchChange as UiTouchChange, TouchFrame as UiTouchFrame, TouchPhase as UiTouchPhase,
    WHEEL_LINE, WheelPhase,
};
use scarlet_ui_core::geometry::Size;
use scarlet_ui_core::input_environment::{
    InputEnvironment, WindowingMode, current_input_environment,
};
use scarlet_ui_core::platform::{
    PlatformBackend, PlatformWindow, PlatformWindowDefaults, WindowCreateRequest, WindowDecoration,
};
#[cfg(feature = "sgfx")]
use scarlet_ui_core::backend::PaintBackend;
pub use scarlet_ui_renderer_sgfx::{
    ExternalGpuSurface, ExternalGpuSurfaceRenderObject, SgfxCanvas, SgfxCanvasDraw,
    SgfxCanvasFrame, SgfxCanvasHandle, SgfxCanvasRenderObject, SgfxCanvasVertex, SgfxFrameLease,
    SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
};
#[cfg(feature = "sgfx")]
use sgfx_renderer::SgfxWindowPaintBackend;
use std::time::{Duration, Instant};

use ::winit::application::ApplicationHandler;
use ::winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, Position};
use ::winit::event::{
    DeviceEvent, DeviceId, ElementState as WinitElementState, Ime, MouseButton as WinitMouseButton,
    MouseScrollDelta, TouchPhase, WindowEvent,
};
use ::winit::event_loop::{ActiveEventLoop, EventLoop};
use ::winit::keyboard::{Key, ModifiersState, NamedKey};
#[cfg(target_os = "macos")]
use ::winit::platform::macos::WindowAttributesExtMacOS;
use ::winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
#[cfg(target_os = "macos")]
use ::winit::platform::run_on_demand::EventLoopExtRunOnDemand;
use ::winit::window::{
    CursorGrabMode, Fullscreen, Window as WinitWindow, WindowAttributes, WindowId,
};

#[cfg(feature = "accessibility")]
mod accessibility;
mod clipboard;
#[cfg(target_os = "macos")]
mod display_link;
#[cfg(target_os = "macos")]
mod file_dialog;
mod file_drop;
#[cfg(any(target_os = "macos", test))]
mod frame_pacing;
#[cfg(target_os = "macos")]
mod native_menu;
#[cfg(target_os = "macos")]
mod native_move;
#[cfg(feature = "notifications")]
mod notification;
#[cfg(feature = "sgfx")]
mod sgfx_renderer;
mod system;
mod tablet_mode;
mod wake;
mod window_memory;

use tablet_mode::parse_tablet_mode_override;

type SoftbufferContext = softbuffer::Context<::winit::event_loop::OwnedDisplayHandle>;
type SoftbufferSurface =
    softbuffer::Surface<::winit::event_loop::OwnedDisplayHandle, Rc<WinitWindow>>;

const DOUBLE_CLICK_THRESHOLD: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_DISTANCE: f32 = 5.0;
const TRACKPAD_END_GRACE: Duration = Duration::from_millis(120);
const TRACKPAD_MOVED_MIN_INTERVAL: Duration = Duration::from_millis(16);
/// How soon the loop goes round once more before it waits for longer.
#[cfg(target_os = "macos")]
const LOOK_AGAIN: Duration = Duration::from_millis(16);

pub struct WinitBackend {
    shared: Rc<WinitSharedState>,
}

fn startup_input_environment() -> InputEnvironment {
    match parse_tablet_mode_override(std::env::var("SCARLET_TABLET_MODE").ok().as_deref()) {
        Some(true) => InputEnvironment::new(1, Some(true), None, true, false, false, false)
            .with_system_mode(Some(WindowingMode::Focused), Some(true), Some(false)),
        Some(false) => InputEnvironment::new(1, Some(false), None, false, true, true, false)
            .with_system_mode(Some(WindowingMode::Freeform), Some(true), Some(false)),
        None => InputEnvironment::desktop(),
    }
}

impl WinitBackend {
    /// Create a winit backend.
    ///
    /// # Returns
    ///
    /// A backend that creates native desktop windows.
    pub fn new() -> Self {
        let wheel_log_enabled = wheel_log_env_enabled();
        scarlet_ui_core::debug::set_wheel_log_enabled(wheel_log_enabled);
        if wheel_log_enabled {
            println!("[Wheel] logging enabled in scarlet-ui-platform-winit");
        }
        Self {
            shared: Rc::new(WinitSharedState::new()),
        }
    }
}

fn wheel_log_env_enabled() -> bool {
    std::env::var("SCARLET_UI_WHEEL_LOG")
        .is_ok_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
}

fn winit_wheel_coalesce_env_enabled() -> bool {
    std::env::var("SCARLET_UI_WINIT_WHEEL_COALESCE").is_ok_and(|value| env_flag_enabled(&value))
}

fn env_flag_enabled(value: &str) -> bool {
    matches!(value, "1" | "true" | "TRUE" | "yes" | "YES" | "on" | "ON")
}

#[cfg(feature = "sgfx")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WinitRendererPreference {
    Auto,
    Cpu,
    Sgfx,
}

#[cfg(feature = "sgfx")]
fn winit_renderer_preference() -> WinitRendererPreference {
    match std::env::var("SCARLET_UI_WINIT_RENDERER").ok().as_deref() {
        Some("cpu") | Some("CPU") => WinitRendererPreference::Cpu,
        Some("sgfx") | Some("SGFX") | Some("wgpu") | Some("WGPU") => WinitRendererPreference::Sgfx,
        _ => WinitRendererPreference::Auto,
    }
}

#[cfg(feature = "sgfx")]
fn sgfx_backend_override_requested() -> bool {
    !matches!(
        sgfx::BackendPreference::from_environment(),
        Ok(sgfx::BackendPreference::Auto)
    )
}

#[cfg(feature = "sgfx")]
fn create_sgfx_backend(
    window: Rc<WinitWindow>,
    width: u32,
    height: u32,
    transparent: bool,
    presented_on_x11: &Rc<Cell<Option<Instant>>>,
    gone: Rc<Cell<bool>>,
) -> Result<SgfxWindowPaintBackend> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle};

    let raw_window_handle = window
        .window_handle()
        .map_err(|_| Error::SurfaceCreationFailed)?
        .as_raw();
    let raw_display_handle = window
        .display_handle()
        .map_err(|_| Error::SurfaceCreationFailed)?
        .as_raw();
    let instance = sgfx::Instance::new().map_err(|_| Error::RenderError)?;
    let backend = instance.backend();
    // SAFETY: `WinitPlatformWindow` declares its SGFX backend before `window`,
    // and the application drops the paint backend before the platform window.
    let window_context = unsafe {
        instance.create_window_context(raw_display_handle, raw_window_handle, width, height)
    }
    .map_err(|_| Error::SurfaceCreationFailed)?;
    eprintln!("[ScarletUI] platform-winit renderer=sgfx backend={backend}");
    let is_x11 = matches!(
        raw_display_handle,
        RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)
    );
    let presented = is_x11.then(|| presented_on_x11.clone());
    SgfxWindowPaintBackend::new(
        window_context,
        window,
        width,
        height,
        transparent,
        presented,
        gone,
    )
}

#[cfg(all(feature = "sgfx", target_os = "macos"))]
fn configure_sgfx_surface_alpha(window: &WinitWindow, transparent: bool) {
    use objc2_app_kit::NSView;
    use objc2_quartz_core::CALayer;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    fn set_layer_tree_opaque(layer: &CALayer, opaque: bool) {
        layer.setOpaque(opaque);
        let Some(sublayers) = (unsafe { layer.sublayers() }) else {
            return;
        };
        for index in 0..sublayers.count() {
            // SAFETY: `index` is bounded by the retained NSArray's count.
            let child = unsafe { sublayers.objectAtIndex(index) };
            set_layer_tree_opaque(&child, opaque);
        }
    }

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let view_ptr = handle.ns_view.as_ptr().cast::<NSView>();
    // SAFETY: Winit owns this NSView for at least as long as `window`, and the
    // caller invokes this only while the window is alive on the UI thread.
    let view = unsafe { &*view_ptr };
    if let Some(root_layer) = unsafe { view.layer() } {
        set_layer_tree_opaque(&root_layer, !transparent);
    }
}

#[cfg(all(feature = "sgfx", not(target_os = "macos")))]
fn configure_sgfx_surface_alpha(_window: &WinitWindow, _transparent: bool) {}

const WINIT_WINDOW_DEFAULTS: PlatformWindowDefaults =
    PlatformWindowDefaults::new(false).with_decoration(WindowDecoration::SYSTEM);

impl PlatformBackend for WinitBackend {
    fn window_defaults(&mut self) -> PlatformWindowDefaults {
        WINIT_WINDOW_DEFAULTS
    }

    fn initial_input_environment(&mut self) -> InputEnvironment {
        startup_input_environment()
    }

    fn output_scale_milli(&mut self) -> u32 {
        1000
    }

    fn create_window(&mut self, request: WindowCreateRequest) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(WinitPlatformWindow::create(
            self.shared.clone(),
            request,
        )?))
    }

    #[cfg(feature = "notifications")]
    fn show_notification(
        &mut self,
        notification: scarlet_ui_core::notification::Notification,
        receipt: scarlet_ui_core::notification::NotificationHandle,
    ) {
        let app_id = self.shared.app_id.borrow().clone();
        notification::show(app_id, notification, receipt);
    }

    fn create_remembered_window(
        &mut self,
        request: WindowCreateRequest,
        key: &str,
    ) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(WinitPlatformWindow::create_with_active_loop(
            self.shared.clone(),
            request,
            Some(key),
            None,
        )?))
    }

    fn waker(&self) -> Option<scarlet_ui_core::ApplicationWaker> {
        (self.shared.is_driven.get()).then(|| self.shared.wake.waker())
    }

    #[cfg(not(target_os = "macos"))]
    fn run_event_loop(
        &mut self,
        tick: &mut dyn FnMut(&mut dyn PlatformBackend) -> Result<Option<Duration>>,
    ) -> Result<bool> {
        self.shared.is_driven.set(true);
        let result = loop {
            self.shared.has_news.set(false);
            self.shared.wake.received();
            match tick(self) {
                Ok(Some(delay)) => {
                    if let Err(error) = self.shared.wait(delay) {
                        break Err(error);
                    }
                }
                Ok(None) => break Ok(true),
                Err(error) => break Err(error),
            }
        };
        self.shared.is_driven.set(false);
        result
    }

    #[cfg(target_os = "macos")]
    fn run_event_loop(
        &mut self,
        tick: &mut dyn FnMut(&mut dyn PlatformBackend) -> Result<Option<Duration>>,
    ) -> Result<bool> {
        let mut handler = WinitNativeHandler {
            pump: WinitPumpHandler {
                shared: self.shared.clone(),
            },
            tick,
            error: None,
            exited: false,
            look_again: None,
        };
        self.shared.native_loop_active.set(true);
        self.shared.is_driven.set(true);
        let result = self
            .shared
            .event_loop
            .borrow_mut()
            .run_app_on_demand(&mut handler);
        self.shared.native_loop_active.set(false);
        self.shared.is_driven.set(false);
        result.map_err(|_| Error::EventDispatchError)?;
        if let Some(error) = handler.error {
            return Err(error);
        }
        Ok(true)
    }
}

impl Default for WinitBackend {
    fn default() -> Self {
        Self::new()
    }
}

struct WinitEventState {
    scale_factor: f64,
    cursor_physical_x: f64,
    cursor_physical_y: f64,
    cursor_x: f32,
    cursor_y: f32,
    cursor_position_known: bool,
    cursor_inside: bool,
    window_focused: bool,
    fullscreen: bool,
    /// The system last told that the window is fully hidden.
    suspended: bool,
    pointer_locked: bool,
    manual_move_active: bool,
    manual_move_origin_outer_x: i32,
    manual_move_origin_outer_y: i32,
    manual_move_origin_global_x: f64,
    manual_move_origin_global_y: f64,
    // The system moves the window. The press that began it was cancelled, and
    // its release can still arrive or not.
    native_move_active: bool,
    #[cfg(target_os = "macos")]
    left_press: Option<native_move::PressEvent>,
    ime_preedit_active: bool,
    text_input_context_id: u32,
    text_input_serial: u32,
    pending_empty_preedit: Option<(u32, u32)>,
    modifiers: KeyModifiers,
    click_state: ClickState,
    pending_trackpad_end: Option<PendingTrackpadEnd>,
    pending_trackpad_moved: Option<PendingTrackpadMoved>,
    last_trackpad_moved_emit_at: Option<Instant>,
    wheel_coalesce_enabled: bool,
    direct_touch_advertised: bool,
    native_touch_contacts: Vec<(DeviceId, u64, u64, f32, f32)>,
    next_native_touch_id: u64,
    next_native_touch_serial: u64,
    native_touch_clock: Instant,
    queue: VecDeque<Event>,
    file_drops: file_drop::FileDrops,
    /// The window was moved or resized.
    frame_changed: bool,
    /// When the frame of a remembered window has rested for long enough.
    frame_settles_at: Option<Instant>,
    /// The place of the caret, if the system still knows it.
    ime_area: Option<(LogicalPosition<f32>, LogicalSize<f32>)>,
    wants_attention: bool,
    /// Someone has asked the window for events since the loop last waited.
    is_asked: bool,
    /// The window no longer exists. Winit panics on some questions about it.
    gone: Rc<Cell<bool>>,
    /// The size of the content that the system told last, in physical pixels.
    inner_size: PhysicalSize<u32>,
}

#[derive(Clone, Debug)]
struct PendingTrackpadEnd {
    event: Event,
    queued_at: Instant,
}

#[derive(Clone, Debug)]
struct PendingTrackpadMoved {
    event: Event,
}

#[derive(Clone, Copy, Debug)]
struct ClickState {
    last_button: Option<MouseButton>,
    last_x: f32,
    last_y: f32,
    last_time: Option<Instant>,
    last_count: u8,
    active_button: Option<MouseButton>,
    active_count: u8,
}

impl Default for ClickState {
    fn default() -> Self {
        Self {
            last_button: None,
            last_x: 0.0,
            last_y: 0.0,
            last_time: None,
            last_count: 0,
            active_button: None,
            active_count: 1,
        }
    }
}

impl ClickState {
    fn press_count(&mut self, button: MouseButton, x: f32, y: f32) -> u8 {
        let now = Instant::now();
        let same_button = self.last_button == Some(button);
        let close_enough = (self.last_x - x).abs() <= DOUBLE_CLICK_DISTANCE
            && (self.last_y - y).abs() <= DOUBLE_CLICK_DISTANCE;
        let soon_enough = self
            .last_time
            .is_some_and(|last_time| now.duration_since(last_time) <= DOUBLE_CLICK_THRESHOLD);
        let count = if same_button && close_enough && soon_enough {
            self.last_count.saturating_add(1).max(1)
        } else {
            1
        };
        self.last_button = Some(button);
        self.last_x = x;
        self.last_y = y;
        self.last_time = Some(now);
        self.last_count = count;
        self.active_button = Some(button);
        self.active_count = count;
        count
    }

    fn release_count(&mut self, button: MouseButton) -> u8 {
        let count = if self.active_button == Some(button) {
            self.active_count
        } else {
            1
        };
        self.active_button = None;
        self.active_count = 1;
        count
    }

    fn cancel(&mut self, button: MouseButton) {
        if self.active_button == Some(button) {
            self.active_button = None;
            self.active_count = 1;
        }
        if self.last_button == Some(button) {
            self.last_button = None;
            self.last_time = None;
            self.last_count = 0;
        }
    }
}

impl WinitEventState {
    fn new(scale_factor: f64) -> Self {
        Self::new_with_wheel_coalesce(scale_factor, winit_wheel_coalesce_env_enabled())
    }

    fn new_with_wheel_coalesce(scale_factor: f64, wheel_coalesce_enabled: bool) -> Self {
        Self {
            scale_factor,
            cursor_physical_x: 0.0,
            cursor_physical_y: 0.0,
            cursor_x: 0.0,
            cursor_y: 0.0,
            cursor_position_known: false,
            cursor_inside: false,
            window_focused: true,
            fullscreen: false,
            suspended: false,
            pointer_locked: false,
            manual_move_active: false,
            manual_move_origin_outer_x: 0,
            manual_move_origin_outer_y: 0,
            manual_move_origin_global_x: 0.0,
            manual_move_origin_global_y: 0.0,
            native_move_active: false,
            #[cfg(target_os = "macos")]
            left_press: None,
            ime_preedit_active: false,
            text_input_context_id: 1,
            text_input_serial: 1,
            pending_empty_preedit: None,
            modifiers: KeyModifiers::empty(),
            click_state: ClickState::default(),
            pending_trackpad_end: None,
            pending_trackpad_moved: None,
            last_trackpad_moved_emit_at: None,
            wheel_coalesce_enabled,
            direct_touch_advertised: false,
            native_touch_contacts: Vec::new(),
            next_native_touch_id: 1,
            next_native_touch_serial: 1,
            native_touch_clock: Instant::now(),
            queue: VecDeque::new(),
            file_drops: file_drop::FileDrops::default(),
            frame_changed: false,
            frame_settles_at: None,
            ime_area: None,
            wants_attention: false,
            is_asked: false,
            gone: Rc::default(),
            inner_size: PhysicalSize::new(1, 1),
        }
    }

    /// The system reported the window fully hidden or uncovered.
    fn set_suspended(&mut self, suspended: bool) {
        if self.suspended != suspended {
            self.suspended = suspended;
            self.push(Event::WindowSuspendedChanged { suspended });
        }
    }

    /// The system exposed the window and may have forgotten its contents
    /// (on X11 without a compositor they are gone).
    fn exposed(&mut self) {
        // An expose also ends any suspension; report that first, or a
        // following Occluded(false) would be dropped as a duplicate and
        // the application would stay suspended.
        self.set_suspended(false);
        self.push(Event::Exposed);
    }

    /// The window was destroyed, by the application or from outside. Only that is
    /// left to tell: the other events would lead to questions about the window.
    fn window_destroyed(&mut self) {
        self.gone.set(true);
        self.queue.clear();
        self.pending_empty_preedit = None;
        self.pending_trackpad_end = None;
        self.pending_trackpad_moved = None;
        self.file_drops.leave();
        self.frame_changed = false;
        self.frame_settles_at = None;
        mark_pointer_lock_released(self);
        self.push(Event::Quit);
    }

    fn set_cursor_inside(&mut self, inside: bool) -> bool {
        if self.cursor_inside == inside {
            false
        } else {
            self.cursor_inside = inside;
            true
        }
    }

    /// Returns whether the pointer moved. A place that is not finite is ignored.
    fn update_cursor_position(&mut self, physical_x: f64, physical_y: f64) -> bool {
        let (Some(x), Some(y)) = (
            physical_to_logical_pos(physical_x, self.scale_factor),
            physical_to_logical_pos(physical_y, self.scale_factor),
        ) else {
            return false;
        };
        let changed = !self.cursor_position_known || self.cursor_x != x || self.cursor_y != y;
        self.cursor_physical_x = physical_x;
        self.cursor_physical_y = physical_y;
        self.cursor_x = x;
        self.cursor_y = y;
        self.cursor_position_known = true;
        changed
    }

    fn push_native_touch_event(
        &mut self,
        device_id: DeviceId,
        touch_id: u64,
        phase: TouchPhase,
        location: PhysicalPosition<f64>,
    ) {
        let place = physical_to_logical_pos(location.x, self.scale_factor)
            .zip(physical_to_logical_pos(location.y, self.scale_factor));
        let (id, x, y) = if phase == TouchPhase::Started {
            let Some((x, y)) = place else {
                return;
            };
            let id = self.next_native_touch_id;
            self.next_native_touch_id = self
                .next_native_touch_id
                .checked_add(1)
                .expect("touch ID exhausted");
            self.native_touch_contacts
                .push((device_id, touch_id, id, x, y));
            (id, x, y)
        } else {
            let Some((_, _, id, last_x, last_y)) = self
                .native_touch_contacts
                .iter_mut()
                .find(|(device, raw_id, _, _, _)| *device == device_id && *raw_id == touch_id)
            else {
                return;
            };
            // Without a new place, a contact still ends where it last was.
            if let Some((x, y)) = place {
                (*last_x, *last_y) = (x, y);
            }
            (*id, *last_x, *last_y)
        };
        let serial = self.next_native_touch_serial;
        self.next_native_touch_serial = self.next_native_touch_serial.wrapping_add(1);
        let time_ns = self
            .native_touch_clock
            .elapsed()
            .as_nanos()
            .min(u64::MAX as u128) as u64;
        let change = UiTouchChange::new(
            0,
            serial,
            time_ns,
            id,
            match phase {
                TouchPhase::Started => UiTouchPhase::Down,
                TouchPhase::Moved => UiTouchPhase::Move,
                TouchPhase::Ended => UiTouchPhase::Up,
                TouchPhase::Cancelled => UiTouchPhase::Cancel,
            },
            x,
            y,
            None,
            None,
        );
        self.push(Event::TouchFrame(UiTouchFrame::new(
            0,
            serial,
            time_ns,
            alloc::vec![change],
        )));
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.native_touch_contacts
                .retain(|(device, raw_id, _, _, _)| *device != device_id || *raw_id != touch_id);
        }
    }

    fn cancel_native_touches(&mut self) {
        if self.native_touch_contacts.is_empty() {
            return;
        }
        let serial = self.next_native_touch_serial;
        self.next_native_touch_serial = self.next_native_touch_serial.wrapping_add(1);
        let time_ns = self
            .native_touch_clock
            .elapsed()
            .as_nanos()
            .min(u64::MAX as u128) as u64;
        let changes = self
            .native_touch_contacts
            .drain(..)
            .map(|(_, _, id, x, y)| UiTouchChange::new(0, serial, time_ns, id, UiTouchPhase::Cancel, x, y, None, None))
            .collect();
        self.push(Event::TouchFrame(UiTouchFrame::new(0, serial, time_ns, changes)));
    }

    fn push_modifiers(&mut self, modifiers: KeyModifiers) {
        if self.modifiers != modifiers {
            self.modifiers = modifiers;
            self.push(Event::ModifiersChanged(modifiers));
        }
    }

    fn push_keyboard_input(&mut self, key: &Key, state: WinitElementState) {
        let keycode = map_key(key);
        let modifiers = self.modifiers;
        if state == WinitElementState::Pressed {
            self.push(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
            // Ctrl/Command shortcuts must not also replace the selection with text.
            // Ctrl+Alt is retained for layouts that report AltGr this way.
            if !self.ime_preedit_active
                && !modifiers.super_key
                && !(modifiers.control && !modifiers.alt)
            {
                // Winit represents a normal space as a named key. Emit the
                // same text event as SWS, separately from the physical press.
                let text = match key {
                    Key::Character(text) => Some(text.as_str()),
                    Key::Named(NamedKey::Space) => Some(" "),
                    _ => None,
                };
                for c in text.into_iter().flat_map(str::chars) {
                    if !c.is_control() {
                        self.push(Event::Keyboard(KeyEvent::Char { c }));
                    }
                }
            }
        } else {
            self.push(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        }
    }

    fn push(&mut self, mut event: Event) {
        self.flush_expired_trackpad_end();

        if Self::is_trackpad_end(&event) {
            self.flush_pending_trackpad_moved(true);
            self.pending_trackpad_end = Some(PendingTrackpadEnd {
                event,
                queued_at: Instant::now(),
            });
            return;
        }

        if Self::is_trackpad_wheel(&event)
            && let Some(pending) = self.pending_trackpad_end.take()
        {
            if pending.queued_at.elapsed() <= TRACKPAD_END_GRACE {
                if let Event::Mouse(MouseEvent::Wheel {
                    phase: phase @ WheelPhase::Started,
                    ..
                }) = &mut event
                {
                    *phase = WheelPhase::Moved;
                }
                if scarlet_ui_core::debug::wheel_log_enabled() {
                    println!("[Wheel] join deferred trackpad end into continuing gesture");
                }
            } else {
                self.queue.push_back(pending.event);
            }
        }

        if self.coalesce_trackpad_moved(&event) {
            self.flush_pending_trackpad_moved(false);
            return;
        }

        self.flush_pending_trackpad_moved(true);
        self.queue.push_back(event);
    }

    fn pop(&mut self) -> Option<Event> {
        self.flush_expired_trackpad_end();
        self.flush_pending_trackpad_moved(false);
        self.queue.pop_front()
    }

    /// Leave the pointer to the system, which moves the window with it.
    #[cfg(any(target_os = "macos", test))]
    fn begin_native_move(&mut self) {
        self.reconcile_pointer_buttons(0);
        self.native_move_active = true;
    }

    /// Whether a change of a button ends a move by the system, whose press the
    /// content no longer knows of.
    fn ends_native_move(&mut self, button: MouseButton, state: WinitElementState) -> bool {
        button == MouseButton::Left
            && core::mem::take(&mut self.native_move_active)
            && state == WinitElementState::Released
    }

    fn reconcile_pointer_buttons(&mut self, pressed_buttons: usize) {
        if pressed_buttons & 1 == 0 {
            self.manual_move_active = false;
        }
        let Some(button) = self.click_state.active_button else {
            return;
        };
        let mask = match button {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 4,
            _ => return,
        };
        if pressed_buttons & mask != 0 {
            return;
        }
        self.click_state.release_count(button);
        // A native tracking loop can consume mouse-up. Cancel capture rather
        // than synthesize a click at the last content coordinate.
        self.push(Event::Mouse(MouseEvent::ButtonCancelled {
            button,
            x: self.cursor_x,
            y: self.cursor_y,
        }));
    }

    fn flush_expired_trackpad_end(&mut self) {
        let Some(pending) = self.pending_trackpad_end.as_ref() else {
            return;
        };
        if pending.queued_at.elapsed() >= TRACKPAD_END_GRACE
            && let Some(pending) = self.pending_trackpad_end.take()
        {
            self.queue.push_back(pending.event);
        }
    }

    fn is_trackpad_wheel(event: &Event) -> bool {
        matches!(
            event,
            Event::Mouse(MouseEvent::Wheel {
                source: ScrollSource::Trackpad,
                ..
            })
        )
    }

    fn is_trackpad_end(event: &Event) -> bool {
        matches!(
            event,
            Event::Mouse(MouseEvent::Wheel {
                source: ScrollSource::Trackpad,
                phase: WheelPhase::Ended | WheelPhase::Cancelled,
                ..
            })
        )
    }

    fn coalesce_trackpad_moved(&mut self, event: &Event) -> bool {
        if !self.wheel_coalesce_enabled {
            return false;
        }

        let Event::Mouse(MouseEvent::Wheel {
            delta_x,
            delta_y,
            x,
            y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }) = &event
        else {
            return false;
        };

        let pending = if let Some(pending) = self.pending_trackpad_moved.as_mut() {
            pending
        } else {
            self.pending_trackpad_moved = Some(PendingTrackpadMoved {
                event: Event::Mouse(MouseEvent::Wheel {
                    delta_x: *delta_x,
                    delta_y: *delta_y,
                    x: *x,
                    y: *y,
                    phase: WheelPhase::Moved,
                    source: ScrollSource::Trackpad,
                }),
            });
            return true;
        };
        let Event::Mouse(MouseEvent::Wheel {
            delta_x: pending_delta_x,
            delta_y: pending_delta_y,
            x: pending_x,
            y: pending_y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }) = &mut pending.event
        else {
            return false;
        };

        *pending_delta_x += *delta_x;
        *pending_delta_y += *delta_y;
        *pending_x = *x;
        *pending_y = *y;
        if scarlet_ui_core::debug::wheel_log_enabled() {
            println!(
                "[Wheel] coalesced trackpad moved delta=({}, {}) cursor=({}, {})",
                *pending_delta_x, *pending_delta_y, *x, *y
            );
        }
        true
    }

    fn flush_pending_trackpad_moved(&mut self, force: bool) {
        let should_flush = force
            || self
                .last_trackpad_moved_emit_at
                .is_none_or(|last| last.elapsed() >= TRACKPAD_MOVED_MIN_INTERVAL);
        if !should_flush {
            return;
        }
        if let Some(pending) = self.pending_trackpad_moved.take() {
            self.queue.push_back(pending.event);
            self.last_trackpad_moved_emit_at = Some(Instant::now());
        }
    }

    /// When there is something for the runner that the system does not tell of.
    fn due_at(&self, now: Instant) -> Option<Instant> {
        if !self.queue.is_empty()
            || self.pending_empty_preedit.is_some()
            || self.file_drops.has_news()
        {
            return Some(now);
        }
        let end = (self.pending_trackpad_end.as_ref())
            .map(|pending| pending.queued_at + TRACKPAD_END_GRACE);
        let moved = (self.pending_trackpad_moved.as_ref()).map(|_| {
            (self.last_trackpad_moved_emit_at)
                .map_or(now, |last| last + TRACKPAD_MOVED_MIN_INTERVAL)
        });
        [end, moved, self.frame_settles_at]
            .into_iter()
            .flatten()
            .min()
    }

    fn next_text_input_serial(&mut self) -> u32 {
        let serial = self.text_input_serial;
        self.text_input_serial = self.text_input_serial.saturating_add(1);
        serial
    }

    fn sync_fullscreen_state(&mut self, window: &WinitWindow) -> bool {
        let fullscreen = window.fullscreen().is_some();
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            self.push(Event::FullscreenChanged { fullscreen });
            true
        } else {
            false
        }
    }

    fn defer_empty_preedit(&mut self) {
        let context_id = self.text_input_context_id;
        let serial = self.next_text_input_serial();
        self.pending_empty_preedit = Some((context_id, serial));
    }

    fn discard_pending_empty_preedit(&mut self) {
        self.pending_empty_preedit = None;
    }

    fn flush_pending_empty_preedit(&mut self) {
        let Some((context_id, serial)) = self.pending_empty_preedit.take() else {
            return;
        };
        self.push(Event::TextInputPreedit {
            context_id,
            serial,
            cursor_byte: 0,
            anchor_byte: 0,
            text: alloc::string::String::new(),
            spans: Vec::new(),
        });
    }
}

/// Shared by the window and the native event handler.
#[cfg(feature = "accessibility")]
type SharedAccessibility = Rc<RefCell<Option<accessibility::WindowAccessibility>>>;

struct WinitWindowEntry {
    #[cfg(feature = "accessibility")]
    accessibility: SharedAccessibility,
    clipboard_access: std::sync::Arc<clipboard::Access>,
    state: Rc<RefCell<WinitEventState>>,
    window: Rc<WinitWindow>,
    #[cfg(target_os = "macos")]
    pacing: Rc<frame_pacing::FramePacing>,
}

struct WinitSharedState {
    event_loop: RefCell<EventLoop<()>>,
    native_loop_active: Cell<bool>,
    wake: wake::Wake,
    /// The backend runs the loop, and not a host that calls the runner itself
    /// and could not wait for the events of Winit.
    is_driven: Cell<bool>,
    /// Winit has handed over an event since this was cleared.
    has_news: Cell<bool>,
    /// The loop has just waited, which handles all events that are there.
    has_waited: Cell<bool>,
    /// The last frame that the graphics driver got for a window on X11.
    presented_on_x11: Rc<Cell<Option<Instant>>>,
    windows: RefCell<BTreeMap<WindowId, WinitWindowEntry>>,
    pointer_lock_owner: RefCell<Option<WindowId>>,
    system: system::SystemWatch,
    /// The files that keep the frames of the open windows.
    remembered: RefCell<Vec<std::path::PathBuf>>,
    /// As given for the first window.
    #[cfg(feature = "notifications")]
    app_id: RefCell<alloc::string::String>,
    #[cfg(target_os = "macos")]
    menus: RefCell<native_menu::NativeMenus>,
}

impl WinitSharedState {
    fn new() -> Self {
        let event_loop = EventLoop::new().expect("winit event loop creation must succeed");
        let proxy = event_loop.create_proxy();
        Self {
            wake: wake::Wake::new(move || {
                // A loop that is gone has nothing to do.
                let _ = proxy.send_event(());
            }),
            event_loop: RefCell::new(event_loop),
            native_loop_active: Cell::new(false),
            is_driven: Cell::new(false),
            has_news: Cell::new(false),
            has_waited: Cell::new(false),
            presented_on_x11: Rc::default(),
            windows: RefCell::new(BTreeMap::new()),
            pointer_lock_owner: RefCell::new(None),
            system: system::SystemWatch::new(),
            remembered: RefCell::new(Vec::new()),
            #[cfg(feature = "notifications")]
            app_id: RefCell::default(),
            #[cfg(target_os = "macos")]
            menus: RefCell::new(native_menu::NativeMenus::default()),
        }
    }

    /// Handle events until there are none, and wait for one if there are none
    /// yet, for as long as `timeout` says or without a limit.
    ///
    /// # Returns
    ///
    /// Whether the event loop still works.
    fn pump(self: &Rc<Self>, timeout: Option<Duration>) -> bool {
        let mut handler = WinitPumpHandler {
            shared: self.clone(),
        };
        let status = self
            .event_loop
            .borrow_mut()
            .pump_app_events(timeout, &mut handler);
        !matches!(status, PumpStatus::Exit(_))
    }

    /// Wait for an event, until something is due, or for `delay` at most.
    fn wait(self: &Rc<Self>, delay: Duration) -> Result<()> {
        if self.native_loop_active.get() || delay.is_zero() {
            return Ok(());
        }
        // Calls of a cycle can lead to events on Windows. Winit keeps those until
        // the next call, which hands them over and then waits for others.
        if cfg!(windows) && !self.pump(Some(Duration::ZERO)) {
            return Err(Error::EventDispatchError);
        }
        // A cycle looks at the first windows before the last ones ask for events.
        if self.has_news.take() {
            return Ok(());
        }
        let mut now = Instant::now();
        let timeout = wake::limit(delay, self.due_at(now), now);
        if timeout == Some(Duration::ZERO) {
            return Ok(());
        }
        let end = timeout.map(|timeout| now + timeout);
        self.has_waited.set(true);
        loop {
            let look =
                (self.presented_on_x11.get()).and_then(|presented| wake::next_look(presented, now));
            let next = [end, look].into_iter().flatten().min();
            if !self.pump(next.map(|next| next.saturating_duration_since(now))) {
                return Err(Error::EventDispatchError);
            }
            now = Instant::now();
            if look.is_none() || self.has_news.get() || end.is_some_and(|end| end <= now) {
                return Ok(());
            }
        }
    }

    /// When a window has something for the runner that no event will tell. Events
    /// of a window that nobody asks would keep the loop from ever waiting.
    fn due_at(&self, now: Instant) -> Option<Instant> {
        (self.windows.borrow().values())
            .filter_map(|entry| {
                let mut state = entry.state.borrow_mut();
                let is_asked = core::mem::take(&mut state.is_asked);
                state.due_at(now).filter(|_| is_asked)
            })
            .min()
    }

    /// The monitors that are there now.
    #[cfg(not(target_os = "macos"))]
    fn monitors(self: &Rc<Self>) -> Vec<window_memory::Monitor> {
        /// Only a running event loop tells them.
        struct Ask(WinitPumpHandler, Vec<window_memory::Monitor>);
        impl ApplicationHandler for Ask {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                self.0.resumed(event_loop);
            }
            fn window_event(
                &mut self,
                event_loop: &ActiveEventLoop,
                window_id: WindowId,
                event: WindowEvent,
            ) {
                self.0.window_event(event_loop, window_id, event);
            }
            fn user_event(&mut self, event_loop: &ActiveEventLoop, event: ()) {
                self.0.user_event(event_loop, event);
            }
            fn device_event(
                &mut self,
                event_loop: &ActiveEventLoop,
                device_id: DeviceId,
                event: DeviceEvent,
            ) {
                self.0.device_event(event_loop, device_id, event);
            }
            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                self.0.about_to_wait(event_loop);
                self.1 = event_loop
                    .available_monitors()
                    .map(|monitor| window_memory::Monitor::describe(&monitor))
                    .collect();
            }
        }
        let shared = self.clone();
        let mut ask = Ask(WinitPumpHandler { shared }, Vec::new());
        let _ = self
            .event_loop
            .borrow_mut()
            .pump_app_events(Some(Duration::ZERO), &mut ask);
        ask.1
    }

    /// The monitors that are there now. The event loop only tells them while it
    /// runs, which it does not before the first window.
    #[cfg(target_os = "macos")]
    fn monitors(&self) -> Vec<window_memory::Monitor> {
        window_memory::Monitor::all()
    }

    fn window_entry(
        &self,
        window_id: WindowId,
    ) -> Option<(Rc<RefCell<WinitEventState>>, Rc<WinitWindow>)> {
        self.windows
            .borrow()
            .get(&window_id)
            .map(|entry| (entry.state.clone(), entry.window.clone()))
    }

    #[cfg(feature = "accessibility")]
    fn process_accessibility_event(&self, window_id: WindowId, event: &WindowEvent) {
        let entry = self
            .windows
            .borrow()
            .get(&window_id)
            .map(|entry| (entry.accessibility.clone(), entry.window.clone()));
        // Raising accessibility events can deliver window events.
        if let Some((accessibility, window)) = entry
            && let Ok(mut accessibility) = accessibility.try_borrow_mut()
            && let Some(accessibility) = accessibility.as_mut()
        {
            accessibility.process_event(&window, event);
        }
    }

    fn remove_window(&self, window_id: WindowId) {
        #[cfg(target_os = "macos")]
        self.menus.borrow_mut().remove(window_id);
        self.clear_pointer_lock_owner(window_id);
        if let Some(entry) = self.windows.borrow_mut().remove(&window_id) {
            entry.clipboard_access.close();
        }
    }

    /// How long the event loop can wait at most for a display that a window
    /// has asked for a frame.
    #[cfg(target_os = "macos")]
    fn frame_patience(&self) -> Option<Duration> {
        let now = Instant::now();
        let windows = self.windows.borrow();
        (windows.values())
            .filter_map(|entry| entry.pacing.patience(now))
            .min()
    }

    fn claim_pointer_lock(
        &self,
        window_id: WindowId,
    ) -> Option<(Rc<RefCell<WinitEventState>>, Rc<WinitWindow>)> {
        let previous =
            replace_exclusive_owner(&mut self.pointer_lock_owner.borrow_mut(), window_id);
        previous
            .filter(|previous| *previous != window_id)
            .and_then(|previous| self.window_entry(previous))
    }

    fn clear_pointer_lock_owner(&self, window_id: WindowId) {
        let _ = clear_exclusive_owner(&mut self.pointer_lock_owner.borrow_mut(), window_id);
    }

    fn pointer_lock_owner(&self) -> Option<WindowId> {
        *self.pointer_lock_owner.borrow()
    }
}

fn replace_exclusive_owner<T: Copy + Eq>(owner: &mut Option<T>, new_owner: T) -> Option<T> {
    if *owner == Some(new_owner) {
        None
    } else {
        owner.replace(new_owner)
    }
}

fn clear_exclusive_owner<T: Copy + Eq>(owner: &mut Option<T>, expected_owner: T) -> bool {
    if *owner != Some(expected_owner) {
        false
    } else {
        *owner = None;
        true
    }
}

struct WinitPumpHandler {
    shared: Rc<WinitSharedState>,
}

#[cfg(target_os = "macos")]
struct WinitCallbackBackend<'a> {
    shared: Rc<WinitSharedState>,
    event_loop: &'a ActiveEventLoop,
}

#[cfg(target_os = "macos")]
impl PlatformBackend for WinitCallbackBackend<'_> {
    fn window_defaults(&mut self) -> PlatformWindowDefaults {
        WINIT_WINDOW_DEFAULTS
    }
    fn output_scale_milli(&mut self) -> u32 {
        1000
    }
    fn create_window(&mut self, request: WindowCreateRequest) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(WinitPlatformWindow::create_with_active_loop(
            self.shared.clone(),
            request,
            None,
            Some(self.event_loop),
        )?))
    }
    #[cfg(feature = "notifications")]
    fn show_notification(
        &mut self,
        notification: scarlet_ui_core::notification::Notification,
        receipt: scarlet_ui_core::notification::NotificationHandle,
    ) {
        let app_id = self.shared.app_id.borrow().clone();
        notification::show(app_id, notification, receipt);
    }

    fn create_remembered_window(
        &mut self,
        request: WindowCreateRequest,
        key: &str,
    ) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(WinitPlatformWindow::create_with_active_loop(
            self.shared.clone(),
            request,
            Some(key),
            Some(self.event_loop),
        )?))
    }

    fn waker(&self) -> Option<scarlet_ui_core::ApplicationWaker> {
        (self.shared.is_driven.get()).then(|| self.shared.wake.waker())
    }
}

#[cfg(target_os = "macos")]
struct WinitNativeHandler<'a> {
    pump: WinitPumpHandler,
    tick: &'a mut dyn FnMut(&mut dyn PlatformBackend) -> Result<Option<Duration>>,
    error: Option<Error>,
    exited: bool,
    /// When to go round once more, after which the loop may rest.
    look_again: Option<Instant>,
}

#[cfg(target_os = "macos")]
impl WinitNativeHandler<'_> {
    fn run_tick(&mut self, event_loop: &ActiveEventLoop) {
        if self.exited {
            return;
        }
        self.pump.shared.wake.received();
        let mut backend = WinitCallbackBackend {
            shared: self.pump.shared.clone(),
            event_loop,
        };
        match (self.tick)(&mut backend) {
            Ok(Some(delay)) => {
                let delay = match self.pump.shared.frame_patience() {
                    Some(patience) => delay.min(patience),
                    None => delay,
                };
                // Calls of a cycle can lead to events. Winit hands those over in
                // the next round of the run loop, but does not begin one.
                let now = Instant::now();
                let has_news = self.pump.shared.has_news.take();
                self.look_again = match self.look_again {
                    Some(look) if look <= now && !has_news => None,
                    _ => Some(now + LOOK_AGAIN),
                };
                let due = self.pump.shared.due_at(now);
                let due = [due, self.look_again].into_iter().flatten().min();
                event_loop.set_control_flow(match wake::limit(delay, due, now) {
                    None => ::winit::event_loop::ControlFlow::Wait,
                    Some(Duration::ZERO) => ::winit::event_loop::ControlFlow::Poll,
                    Some(wait) => ::winit::event_loop::ControlFlow::WaitUntil(now + wait),
                });
            }
            Ok(None) => {
                self.exited = true;
                event_loop.exit();
            }
            Err(error) => {
                self.error = Some(error);
                self.exited = true;
                event_loop.exit();
            }
        }
    }
}

#[cfg(target_os = "macos")]
impl ApplicationHandler for WinitNativeHandler<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.pump.resumed(event_loop);
        self.run_tick(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let synchronous = matches!(
            event,
            WindowEvent::RedrawRequested
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::CloseRequested
        );
        self.pump.window_event(event_loop, window_id, event);
        // In particular RedrawRequested is delivered synchronously by AppKit
        // drawRect during live resize. Finish rendering before it returns.
        if synchronous {
            self.run_tick(event_loop);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: ()) {
        self.pump.user_event(event_loop, event);
    }

    fn device_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        device_id: DeviceId,
        event: DeviceEvent,
    ) {
        self.pump.device_event(event_loop, device_id, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.pump.about_to_wait(event_loop);
        self.run_tick(event_loop);
    }
}

impl ApplicationHandler for WinitPumpHandler {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        self.shared.menus.borrow_mut().launched();
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        // AppKit can deliver didBecomeKey before NSApplication.keyWindow is
        // updated. Reconcile once its native event dispatch has completed.
        #[cfg(target_os = "macos")]
        self.shared.menus.borrow_mut().refresh();
    }

    /// The loop was woken, and the runner looks for the reason.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        self.shared.has_news.set(true);
        self.shared.wake.received();
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        self.shared.has_news.set(true);
        let Some((state, window)) = self.shared.window_entry(window_id) else {
            return;
        };
        if state.borrow().gone.get() {
            return;
        }
        if matches!(event, WindowEvent::Destroyed) {
            if let Some(entry) = self.shared.windows.borrow().get(&window_id) {
                entry.clipboard_access.close();
            }
            #[cfg(target_os = "macos")]
            self.shared.menus.borrow_mut().remove(window_id);
            self.shared.clear_pointer_lock_owner(window_id);
            state.borrow_mut().window_destroyed();
            return;
        }
        #[cfg(feature = "accessibility")]
        self.shared.process_accessibility_event(window_id, &event);
        let mut state = state.borrow_mut();

        // After these the system may have forgotten the place of the caret.
        if matches!(
            &event,
            WindowEvent::Focused(_)
                | WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::Ime(Ime::Enabled)
        ) {
            state.ime_area = None;
        }

        // Winit does not expose a dedicated fullscreen-changed event. Its
        // macOS delegate does update Window::fullscreen(), so synthesize the
        // framework event while handling the next native window event.
        let resize_event = matches!(
            &event,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
        );
        let fullscreen_changed = state.sync_fullscreen_state(&window);
        if fullscreen_changed && !resize_event {
            let size = window.inner_size();
            state.inner_size = size;
            let scale_factor = state.scale_factor;
            state.push(Event::Resize {
                width: physical_to_logical_len(size.width, scale_factor),
                height: physical_to_logical_len(size.height, scale_factor),
            });
        }

        match event {
            WindowEvent::CloseRequested => {
                state.push(Event::Window(
                    scarlet_ui_core::event::WindowEvent::CloseRequested,
                ));
            }
            WindowEvent::Moved(_) => state.frame_changed = true,
            WindowEvent::Resized(size) => {
                state.frame_changed = true;
                state.inner_size = size;
                let logical_width = physical_to_logical_len(size.width, state.scale_factor);
                let logical_height = physical_to_logical_len(size.height, state.scale_factor);
                state.push(Event::Resize {
                    width: logical_width,
                    height: logical_height,
                });
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                state.scale_factor = scale_factor;
                let size = window.inner_size();
                state.inner_size = size;
                state.push(Event::Resize {
                    width: physical_to_logical_len(size.width, scale_factor),
                    height: physical_to_logical_len(size.height, scale_factor),
                });
            }
            WindowEvent::Focused(focused) => {
                if let Some(entry) = self.shared.windows.borrow().get(&window_id) {
                    entry.clipboard_access.focus(focused);
                }
                #[cfg(target_os = "macos")]
                self.shared.menus.borrow_mut().refresh();
                state.window_focused = focused;
                if focused && core::mem::take(&mut state.wants_attention) {
                    // On X11 the mark stays until someone takes it away.
                    window.request_user_attention(None);
                }
                if focused {
                    self.shared.system.window_focused();
                } else {
                    state.reconcile_pointer_buttons(0);
                    state.cancel_native_touches();
                    self.shared.clear_pointer_lock_owner(window_id);
                    release_native_pointer_lock(&window, &mut state);
                    state.manual_move_active = false;
                    state.ime_preedit_active = false;
                    state.push_modifiers(KeyModifiers::empty());
                    state.discard_pending_empty_preedit();
                }
            }
            WindowEvent::ThemeChanged(theme) => system::window_theme(Some(theme)),
            WindowEvent::ModifiersChanged(modifiers) => {
                state.push_modifiers(map_modifiers(modifiers.state()));
            }
            WindowEvent::CursorMoved { position, .. } => {
                if state.manual_move_active {
                    if let Ok(outer) = window.outer_position() {
                        let global_x = outer.x as f64 + position.x;
                        let global_y = outer.y as f64 + position.y;
                        let new_outer_x = state.manual_move_origin_outer_x as f64 + global_x
                            - state.manual_move_origin_global_x;
                        let new_outer_y = state.manual_move_origin_outer_y as f64 + global_y
                            - state.manual_move_origin_global_y;
                        window.set_outer_position(PhysicalPosition::new(
                            f64_to_i32_saturated(new_outer_x.round()),
                            f64_to_i32_saturated(new_outer_y.round()),
                        ));
                    }
                    state.update_cursor_position(position.x, position.y);
                    return;
                }
                let position_changed = state.update_cursor_position(position.x, position.y);
                if state.pointer_locked || !position_changed {
                    return;
                }
                let x = state.cursor_x;
                let y = state.cursor_y;
                state.push(Event::Mouse(MouseEvent::Moved { x, y }));
            }
            WindowEvent::CursorEntered { .. } => {
                if !state.set_cursor_inside(true) {
                    return;
                }
                let x = state.cursor_x;
                let y = state.cursor_y;
                state.push(Event::Mouse(MouseEvent::Entered { x, y }));
            }
            WindowEvent::CursorLeft { .. } => {
                if !state.set_cursor_inside(false) {
                    return;
                }
                if state.pointer_locked {
                    self.shared.clear_pointer_lock_owner(window_id);
                    release_native_pointer_lock(&window, &mut state);
                }
                let x = state.cursor_x;
                let y = state.cursor_y;
                state.push(Event::Mouse(MouseEvent::Exited { x, y }));
            }
            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                let Some(button) = map_mouse_button(button) else {
                    return;
                };
                #[cfg(target_os = "macos")]
                if button == MouseButton::Left {
                    state.left_press = (button_state == WinitElementState::Pressed)
                        .then(native_move::PressEvent::current)
                        .flatten();
                }
                if state.ends_native_move(button, button_state) {
                    return;
                }
                let x = state.cursor_x;
                let y = state.cursor_y;
                if state.manual_move_active {
                    if button == MouseButton::Left && button_state == WinitElementState::Released {
                        state.manual_move_active = false;
                        let click_count = state.click_state.release_count(MouseButton::Left);
                        state.push(Event::Mouse(MouseEvent::ButtonReleased {
                            button: MouseButton::Left,
                            x,
                            y,
                            click_count,
                        }));
                    }
                    return;
                }
                let event = if button_state == WinitElementState::Pressed {
                    let click_count = state.click_state.press_count(button, x, y);
                    MouseEvent::ButtonPressed {
                        button,
                        x,
                        y,
                        click_count,
                    }
                } else {
                    let click_count = state.click_state.release_count(button);
                    MouseEvent::ButtonReleased {
                        button,
                        x,
                        y,
                        click_count,
                    }
                };
                state.push(Event::Mouse(event));
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let scale_factor = state.scale_factor;
                let (delta_x, delta_y, source) = map_winit_wheel_delta(delta, scale_factor);
                let x = state.cursor_x;
                let y = state.cursor_y;
                let mapped_phase = map_wheel_phase(phase);
                if scarlet_ui_core::debug::wheel_log_enabled() {
                    println!(
                        "[Wheel] winit source={:?} phase={:?} delta=({}, {}) cursor=({}, {})",
                        source, mapped_phase, delta_x, delta_y, x, y
                    );
                }
                state.push(Event::Mouse(MouseEvent::Wheel {
                    delta_x,
                    delta_y,
                    x,
                    y,
                    phase: mapped_phase,
                    source,
                }));
            }
            WindowEvent::Touch(touch) => {
                if !state.direct_touch_advertised {
                    state.direct_touch_advertised = true;
                    let current = current_input_environment();
                    if !current.direct_touch {
                        state.push(Event::InputEnvironmentChanged(
                            InputEnvironment::new(
                                current.generation.saturating_add(1),
                                current.tablet_mode,
                                current.lid_closed,
                                true,
                                current.fine_pointer,
                                current.keyboard,
                                current.pen,
                            )
                            .with_system_mode(
                                current.windowing_mode,
                                current.tablet_mode_override_active,
                                current.windowing_mode_override_active,
                            ),
                        ));
                    }
                }

                state.push_native_touch_event(
                    touch.device_id,
                    touch.id,
                    touch.phase,
                    touch.location,
                );
            }
            WindowEvent::KeyboardInput { event, .. } => {
                #[cfg(target_os = "macos")]
                {
                    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
                    if let Key::Character(key) = event.key_without_modifiers() {
                        let action = self.shared.menus.borrow().option_shortcut(
                            window_id,
                            key.as_str(),
                            state.modifiers,
                        );
                        if let Some((surface, action)) = action {
                            if event.state == WinitElementState::Pressed {
                                scarlet_ui_core::menu_model::invoke_menu_callback(surface, &action);
                            }
                            return;
                        }
                    }
                }
                state.push_keyboard_input(&event.logical_key, event.state);
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                state.discard_pending_empty_preedit();
                state.ime_preedit_active = false;
                let context_id = state.text_input_context_id;
                let serial = state.next_text_input_serial();
                state.push(Event::TextInputCommit {
                    context_id,
                    serial,
                    text,
                });
            }
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                state.discard_pending_empty_preedit();
                if text.is_empty() {
                    state.ime_preedit_active = false;
                    state.defer_empty_preedit();
                    return;
                }
                state.ime_preedit_active = true;
                let (cursor_byte, anchor_byte) = cursor
                    .map_or((text.len() as u32, text.len() as u32), |(start, end)| {
                        (end as u32, start as u32)
                    });
                let context_id = state.text_input_context_id;
                let serial = state.next_text_input_serial();
                state.push(Event::TextInputPreedit {
                    context_id,
                    serial,
                    cursor_byte,
                    anchor_byte,
                    text,
                    spans: Vec::new(),
                });
            }
            WindowEvent::Ime(Ime::Disabled) => {
                state.discard_pending_empty_preedit();
                state.ime_preedit_active = false;
                let context_id = state.text_input_context_id;
                let serial = state.next_text_input_serial();
                state.push(Event::TextInputPreedit {
                    context_id,
                    serial,
                    cursor_byte: 0,
                    anchor_byte: 0,
                    text: alloc::string::String::new(),
                    spans: Vec::new(),
                });
            }
            WindowEvent::HoveredFile(path) => state.file_drops.hover(path),
            WindowEvent::DroppedFile(path) => state.file_drops.drop(path),
            WindowEvent::HoveredFileCancelled => state.file_drops.leave(),
            WindowEvent::Occluded(suspended) => state.set_suspended(suspended),
            // Say the window is presenting again so the frame is painted
            // into the exposed surface.
            WindowEvent::RedrawRequested => state.exposed(),
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: ::winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        self.shared.has_news.set(true);
        let DeviceEvent::MouseMotion { delta: (dx, dy) } = event else {
            return;
        };
        let Some(owner) = self.shared.pointer_lock_owner() else {
            return;
        };
        let Some((state, _window)) = self.shared.window_entry(owner) else {
            self.shared.clear_pointer_lock_owner(owner);
            return;
        };
        let mut state = state.borrow_mut();
        if let Some(event) = relative_motion_event(dx, dy, true, &state) {
            state.push(event);
        }
    }
}

fn relative_motion_event(
    dx: f64,
    dy: f64,
    is_pointer_lock_owner: bool,
    state: &WinitEventState,
) -> Option<Event> {
    if !(is_pointer_lock_owner && state.window_focused && state.pointer_locked) {
        return None;
    }
    let (dx, dy) = (finite(dx)?, finite(dy)?);
    Some(Event::Mouse(MouseEvent::RelativeMotion { dx, dy }))
}

fn release_native_pointer_lock(window: &WinitWindow, state: &mut WinitEventState) {
    let _ = window.set_cursor_grab(CursorGrabMode::None);
    window.set_cursor_visible(true);
    mark_pointer_lock_released(state);
}

fn mark_pointer_lock_released(state: &mut WinitEventState) {
    if !state.pointer_locked {
        return;
    }
    state.pointer_locked = false;
    state.push(Event::PointerLockChanged { locked: false });
}

pub struct WinitPlatformWindow {
    #[cfg(feature = "accessibility")]
    accessibility: SharedAccessibility,
    clipboard: scarlet_ui_core::clipboard::TextClipboard,
    shared: Rc<WinitSharedState>,
    #[cfg(feature = "sgfx")]
    sgfx_backend: Option<SgfxWindowPaintBackend>,
    #[cfg(feature = "sgfx")]
    using_sgfx: bool,
    window: Rc<WinitWindow>,
    surface: SoftbufferSurface,
    state: Rc<RefCell<WinitEventState>>,
    current_size: Size,
    ime_allowed: bool,
    surface_id: u32,
    event_batch_open: bool,
    pointer: file_drop::Pointer,
    memory: Option<window_memory::WindowMemory>,
    #[cfg(target_os = "macos")]
    display_link: Option<display_link::DisplayLink>,
}

fn validate_window_decoration(decoration: WindowDecoration) -> Result<()> {
    #[cfg(not(target_os = "macos"))]
    if decoration.title_bar == scarlet_ui_core::platform::WindowTitleBar::SystemOverlay {
        return Err(Error::WindowDecorationUnsupported);
    }
    if decoration.title_bar.is_system() && !decoration.frame.is_system() {
        return Err(Error::WindowDecorationUnsupported);
    }
    #[cfg(not(target_os = "macos"))]
    if decoration.frame.is_system() && !decoration.title_bar.is_system() {
        return Err(Error::WindowDecorationUnsupported);
    }
    Ok(())
}

fn system_window_decorations_enabled(decoration: WindowDecoration) -> bool {
    decoration.frame.is_system() || decoration.title_bar.is_system()
}

#[cfg(target_os = "macos")]
fn apply_platform_window_decoration(
    attributes: WindowAttributes,
    decoration: WindowDecoration,
) -> WindowAttributes {
    if decoration.title_bar == scarlet_ui_core::platform::WindowTitleBar::SystemOverlay {
        attributes
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_titlebar_buttons_hidden(false)
            .with_fullsize_content_view(true)
            .with_has_shadow(true)
    } else if decoration.frame.is_system() && !decoration.title_bar.is_system() {
        attributes
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_titlebar_buttons_hidden(true)
            .with_fullsize_content_view(true)
            .with_has_shadow(true)
    } else {
        attributes
    }
}

#[cfg(not(target_os = "macos"))]
fn apply_platform_window_decoration(
    attributes: WindowAttributes,
    _decoration: WindowDecoration,
) -> WindowAttributes {
    attributes
}

fn window_attributes(request: &WindowCreateRequest) -> Result<WindowAttributes> {
    let decoration = request
        .decoration
        .resolve_with(WINIT_WINDOW_DEFAULTS.decoration);
    validate_window_decoration(decoration)?;
    let mut attributes = WindowAttributes::default()
        .with_title(request.title.clone())
        .with_decorations(system_window_decorations_enabled(decoration))
        .with_transparent(!request.opaque)
        .with_inner_size(LogicalSize::new(request.size.width, request.size.height))
        .with_resizable(request.size_limits.resizable);
    if let Some(size) = request.size_limits.min {
        attributes = attributes.with_min_inner_size(LogicalSize::new(size.width, size.height));
    }
    if let Some(size) = request.size_limits.max {
        attributes = attributes.with_max_inner_size(LogicalSize::new(size.width, size.height));
    }
    Ok(apply_platform_window_decoration(attributes, decoration))
}

impl WinitPlatformWindow {
    /// Open a window with an event loop of its own.
    pub fn new(app_id: &str, title: &str, size: Size) -> Result<Self> {
        let backend = WinitBackend::new();
        Self::create(
            backend.shared.clone(),
            WindowCreateRequest::new(app_id, title, size),
        )
    }

    fn create(shared: Rc<WinitSharedState>, request: WindowCreateRequest) -> Result<Self> {
        Self::create_with_active_loop(shared, request, None, None)
    }

    fn create_with_active_loop(
        shared: Rc<WinitSharedState>,
        mut request: WindowCreateRequest,
        remember: Option<&str>,
        active_loop: Option<&ActiveEventLoop>,
    ) -> Result<Self> {
        // Window creation while the native loop is borrowed must use the
        // scoped callback backend and its ActiveEventLoop.
        if active_loop.is_none() && shared.native_loop_active.get() {
            return Err(Error::WindowCreationFailed);
        }
        #[cfg(feature = "notifications")]
        if shared.app_id.borrow().is_empty() {
            *shared.app_id.borrow_mut() = request.app_id.clone();
        }
        request.decoration = request.decoration.resolve_with(WindowDecoration::SYSTEM);
        validate_window_decoration(request.decoration)?;
        let placement = request.placement;
        let requested_position = match request.placement {
            scarlet_ui_core::platform::WindowPlacement::At { x, y } => {
                Some(Position::Logical(LogicalPosition::new(x as f64, y as f64)))
            }
            _ => None,
        };
        let mut attributes = window_attributes(&request)?;
        if let Some(position) = requested_position {
            attributes = attributes.with_position(position);
        }
        let mut memory =
            remember.and_then(|key| window_memory::WindowMemory::new(&request.app_id, key));
        let mut placed = false;
        if let Some(memory) = &memory {
            let is_first = !shared
                .remembered
                .borrow()
                .iter()
                .any(|path| path == memory.path());
            let monitors = shared.monitors();
            (attributes, placed) =
                memory.apply(attributes, &request.size_limits, &monitors, is_first);
        }
        #[cfg(feature = "accessibility")]
        if accessibility::NEEDS_HIDDEN_WINDOW {
            attributes = attributes.with_visible(false);
        }
        let context = if let Some(active_loop) = active_loop {
            SoftbufferContext::new(active_loop.owned_display_handle())
                .map_err(|_| Error::IoError)?
        } else {
            let event_loop = shared.event_loop.borrow();
            SoftbufferContext::new(event_loop.owned_display_handle()).map_err(|_| Error::IoError)?
        };
        #[allow(deprecated)]
        let window = if let Some(active_loop) = active_loop {
            Rc::new(
                active_loop
                    .create_window(attributes)
                    .map_err(|_| Error::WindowCreationFailed)?,
            )
        } else {
            let event_loop = shared.event_loop.borrow();
            Rc::new(
                event_loop
                    .create_window(attributes)
                    .map_err(|_| Error::WindowCreationFailed)?,
            )
        };
        #[cfg(feature = "accessibility")]
        let accessibility: SharedAccessibility = Rc::new(RefCell::new(
            accessibility::WindowAccessibility::new(&window),
        ));
        #[cfg(feature = "accessibility")]
        if accessibility::NEEDS_HIDDEN_WINDOW {
            window.set_visible(true);
        }
        window.set_ime_allowed(false);
        system::window_theme(window.theme());
        if !placed
            && matches!(
                placement,
                scarlet_ui_core::platform::WindowPlacement::Centered
            )
            && let Some(monitor) = window.current_monitor()
        {
            let monitor_position = monitor.position();
            let monitor_size = monitor.size();
            let window_size = window.outer_size();
            window.set_outer_position(PhysicalPosition::new(
                monitor_position.x
                    + (monitor_size.width as i32 - window_size.width as i32).max(0) / 2,
                monitor_position.y
                    + (monitor_size.height as i32 - window_size.height as i32).max(0) / 2,
            ));
        }
        let scale_factor = window.scale_factor();
        let inner_size = window.inner_size();
        let mut state = WinitEventState::new(scale_factor);
        state.inner_size = inner_size;
        let state = Rc::new(RefCell::new(state));
        let surface =
            SoftbufferSurface::new(&context, window.clone()).map_err(|_| Error::IoError)?;
        #[cfg(feature = "sgfx")]
        let sgfx_backend = match winit_renderer_preference() {
            WinitRendererPreference::Cpu => None,
            preference @ (WinitRendererPreference::Auto | WinitRendererPreference::Sgfx) => {
                match create_sgfx_backend(
                    window.clone(),
                    inner_size.width,
                    inner_size.height,
                    !request.opaque,
                    &shared.presented_on_x11,
                    state.borrow().gone.clone(),
                ) {
                    Ok(backend) => Some(backend),
                    Err(error)
                        if preference == WinitRendererPreference::Auto
                            && !sgfx_backend_override_requested() =>
                    {
                        eprintln!(
                            "[ScarletUI] SGFX initialization failed ({error}); falling back to CPU"
                        );
                        None
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        if let Some(memory) = &mut memory {
            memory.opened(&window, request.size.width, request.size.height);
            let path = memory.path().to_owned();
            shared.remembered.borrow_mut().push(path);
        }
        let surface_id = next_surface_id();
        #[cfg(target_os = "macos")]
        shared.menus.borrow_mut().update(
            &window,
            surface_id,
            &request.menu_titles,
            Rc::downgrade(&state),
        )?;
        let clipboard_access = std::sync::Arc::new(clipboard::Access::default());
        clipboard_access.focus(window.has_focus());
        let clipboard = clipboard::service(clipboard_access.clone());
        #[cfg(target_os = "macos")]
        let pacing = Rc::new(frame_pacing::FramePacing::new());
        shared.windows.borrow_mut().insert(
            window.id(),
            WinitWindowEntry {
                #[cfg(feature = "accessibility")]
                accessibility: accessibility.clone(),
                clipboard_access,
                state: state.clone(),
                window: window.clone(),
                #[cfg(target_os = "macos")]
                pacing: pacing.clone(),
            },
        );
        Ok(Self {
            #[cfg(feature = "accessibility")]
            accessibility,
            clipboard,
            shared,
            #[cfg(feature = "sgfx")]
            using_sgfx: sgfx_backend.is_some(),
            #[cfg(feature = "sgfx")]
            sgfx_backend,
            surface,
            state,
            current_size: physical_to_logical_size(
                inner_size.width,
                inner_size.height,
                scale_factor,
            ),
            ime_allowed: false,
            surface_id,
            event_batch_open: false,
            pointer: file_drop::Pointer::default(),
            memory,
            #[cfg(target_os = "macos")]
            display_link: display_link::DisplayLink::new(&window, pacing),
            window,
        })
    }

    fn pump_events(&mut self) {
        if self.shared.native_loop_active.get() || self.shared.has_waited.take() {
            return;
        }
        let _ = self.shared.pump(Some(Duration::ZERO));
        let mut state = self.state.borrow_mut();
        state.flush_pending_empty_preedit();
        state.flush_expired_trackpad_end();
    }

    fn resize_surface(&mut self, width: u32, height: u32) -> Result<()> {
        let width = NonZeroU32::new(width.max(1)).ok_or(Error::InvalidSize { width, height })?;
        let height = NonZeroU32::new(height.max(1)).ok_or(Error::InvalidSize {
            width: width.get(),
            height,
        })?;
        self.surface
            .resize(width, height)
            .map_err(|_| Error::RenderError)
    }

    /// Whether the window was destroyed, so that nothing may be asked of it.
    fn is_gone(&self) -> bool {
        self.state.borrow().gone.get()
    }

    /// The size of the content in physical pixels.
    ///
    /// A window can be destroyed at any time, and winit tells it only later. On X11
    /// and Windows it panics if it is asked for the size in between, so this is the
    /// size of the last event there. On macOS the question always has an answer, and
    /// a size can change without an event.
    fn inner_size(&self) -> PhysicalSize<u32> {
        #[cfg(target_os = "macos")]
        if !self.is_gone() {
            return self.window.inner_size();
        }
        self.state.borrow().inner_size
    }

    pub(crate) fn set_observed_logical_size(&mut self, size: Size) {
        self.current_size = size;
    }

    /// Keep the frame of a remembered window once it rests.
    fn remember_frame(&mut self) {
        if self.is_gone() {
            return;
        }
        let Some(memory) = &mut self.memory else {
            return;
        };
        if core::mem::take(&mut self.state.borrow_mut().frame_changed) {
            memory.touch();
        }
        memory.save_settled(&self.window);
        self.state.borrow_mut().frame_settles_at = memory.settles_at();
    }

    /// Keep the last frame of a window that is about to close.
    fn save_frame(&mut self) {
        let Some(mut memory) = self.memory.take() else {
            return;
        };
        self.state.borrow_mut().frame_settles_at = None;
        if self.state.borrow().frame_changed {
            memory.touch();
        }
        if !self.is_gone() {
            memory.save(&self.window);
        }
        let mut remembered = self.shared.remembered.borrow_mut();
        if let Some(index) = remembered.iter().position(|path| path == memory.path()) {
            remembered.swap_remove(index);
        }
    }

    fn release_pointer_lock(&mut self) {
        self.shared.clear_pointer_lock_owner(self.window.id());
        if !self.is_gone() {
            release_native_pointer_lock(&self.window, &mut self.state.borrow_mut());
        }
    }
}

impl PlatformWindow for WinitPlatformWindow {
    fn text_clipboard(
        &self,
    ) -> core::result::Result<
        scarlet_ui_core::clipboard::TextClipboard,
        scarlet_ui_core::clipboard::ClipboardError,
    > {
        Ok(self.clipboard.clone())
    }

    #[cfg(target_os = "macos")]
    fn begin_file_dialog(
        &mut self,
        options: &scarlet_ui_core::file_dialog::FileDialog,
    ) -> core::result::Result<
        Box<dyn scarlet_ui_core::file_dialog::FileDialogSession>,
        scarlet_ui_core::file_dialog::FileDialogError,
    > {
        file_dialog::begin(&self.window, options)
    }


    /// Draw once for each refresh of the display. Without this, frames queue up
    /// until the main thread has to wait for a free one, and with it the input
    /// and everything that asks the application for something.
    #[cfg(target_os = "macos")]
    fn frame_callbacks_supported(&self) -> bool {
        self.display_link.is_some()
    }

    #[cfg(target_os = "macos")]
    fn request_frame(&mut self) -> Result<()> {
        let link = self.display_link.as_ref().ok_or(Error::RenderError)?;
        link.request_frame();
        Ok(())
    }

    fn waker(&self) -> Option<scarlet_ui_core::ApplicationWaker> {
        (self.shared.is_driven.get()).then(|| self.shared.wake.waker())
    }

    fn has_pending_work(&self) -> bool {
        #[cfg(target_os = "macos")]
        if (self.display_link.as_ref()).is_some_and(|link| link.pacing().is_granted()) {
            return true;
        }
        #[cfg(feature = "accessibility")]
        if (self.accessibility.borrow().as_ref()).is_some_and(|it| it.is_waiting()) {
            return true;
        }
        let state = self.state.borrow();
        // Nothing tells that the pointer moved with files from outside.
        state.file_drops.is_hovering()
            // Another window took this event from the system.
            || (self.memory.is_some() && state.frame_changed)
    }

    fn poll_event(&mut self) -> Option<Event> {
        self.state.borrow_mut().is_asked = true;
        #[cfg(target_os = "macos")]
        if let Some(link) = &self.display_link
            && link.pacing().take(Instant::now())
        {
            return Some(Event::FrameReady {
                presentation_time_ns: 0,
            });
        }
        self.state.borrow_mut().flush_pending_empty_preedit();
        let mut event = self.state.borrow_mut().pop();
        if event.is_none() {
            if self.event_batch_open {
                self.event_batch_open = false;
                self.remember_frame();
                return None;
            }
            self.pump_events();
            self.event_batch_open = true;
            event = self.state.borrow_mut().pop();
            if event.is_none() {
                self.event_batch_open = false;
                self.remember_frame();
            }
        }
        if let Some(Event::Resize { width, height }) = event {
            let size = Size::new(width as f32, height as f32);
            self.set_observed_logical_size(size);
            Some(Event::Resize { width, height })
        } else {
            event
        }
    }

    fn poll_file_drag(&mut self) -> Option<scarlet_ui_core::file_drop::FileDrag> {
        let Self {
            state,
            pointer,
            window,
            ..
        } = self;
        let mut state = state.borrow_mut();
        let drag = state.file_drops.poll(|| pointer.position(window));
        if pointer.let_go() {
            state.file_drops.leave();
        }
        if !state.file_drops.is_hovering() {
            pointer.forget();
        }
        drag
    }

    fn wait_for_event(&mut self, timeout: Duration) {
        let _ = self.shared.wait(timeout);
    }

    fn output_scale_milli(&self) -> u32 {
        scale_factor_to_milli(self.window.scale_factor())
    }

    fn renderer_backend(&self) -> scarlet_ui_core::platform::RendererBackendKind {
        #[cfg(feature = "sgfx")]
        if self.using_sgfx {
            return scarlet_ui_core::platform::RendererBackendKind::Sgfx;
        }
        scarlet_ui_core::platform::RendererBackendKind::Cpu
    }

    #[cfg(feature = "sgfx")]
    fn take_paint_backend(&mut self) -> Result<Option<Box<dyn PaintBackend>>> {
        Ok(self
            .sgfx_backend
            .take()
            .map(|backend| Box::new(backend) as Box<dyn PaintBackend>))
    }

    fn present(&mut self, buffer: &Buffer) {
        let _ = self.present_buffer(buffer);
    }

    fn present_with_damage(&mut self, buffer: &Buffer, _damage: Option<&[DamageRect]>) {
        let _ = self.present_buffer(buffer);
    }

    fn set_title(&mut self, title: &str) {
        self.window.set_title(title);
    }

    fn size(&self) -> Size {
        let physical = self.inner_size();
        physical_to_logical_size(
            physical.width.max(1),
            physical.height.max(1),
            self.window.scale_factor(),
        )
    }

    fn physical_size(&self) -> (u32, u32) {
        let size = self.inner_size();
        (size.width.max(1), size.height.max(1))
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidSize { width, height });
        }
        if self.is_gone() {
            return Ok(());
        }
        if let Some(observed) = self
            .window
            .request_inner_size(LogicalSize::new(width as f32, height as f32))
        {
            // winit may confirm the applied size synchronously without a
            // Resized event (notably on macOS). Only cache confirmed sizes;
            // an asynchronous request must wait for the native configure.
            self.state.borrow_mut().inner_size = observed;
            let scale = self.window.scale_factor();
            let width = physical_to_logical_len(observed.width, scale);
            let height = physical_to_logical_len(observed.height, scale);
            self.set_observed_logical_size(Size::new(width as f32, height as f32));
            self.state
                .borrow_mut()
                .push(Event::Resize { width, height });
        }
        Ok(())
    }

    fn apply_resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidSize { width, height });
        }
        // The OS has already resized. Re-requesting a queued event's size can
        // undo a newer resize (and generate another native notification).
        self.set_observed_logical_size(Size::new(width as f32, height as f32));
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        self.release_pointer_lock();
        self.save_frame();
        if self.is_gone() {
            return Ok(());
        }
        self.window.set_visible(false);
        if self.shared.native_loop_active.get() {
            return Ok(());
        }
        let _ = self.shared.pump(Some(Duration::ZERO));
        Ok(())
    }

    fn minimize(&mut self) -> Result<()> {
        self.release_pointer_lock();
        self.window.set_minimized(true);
        Ok(())
    }

    fn maximize(&mut self) -> Result<()> {
        self.window.set_maximized(true);
        Ok(())
    }

    fn set_fullscreen(&mut self, fullscreen: bool) -> Result<()> {
        if self.is_gone() {
            return Ok(());
        }
        let mode = fullscreen.then(|| Fullscreen::Borderless(self.window.current_monitor()));
        self.window.set_fullscreen(mode);
        Ok(())
    }

    fn set_pointer_lock(&mut self, locked: bool) -> Result<()> {
        if !locked {
            self.release_pointer_lock();
            return Ok(());
        }
        if self.state.borrow().pointer_locked {
            return Ok(());
        }

        self.window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
            .map_err(|_| Error::PointerLockUnsupported)?;
        self.window.set_cursor_visible(false);
        if let Some((previous_state, previous_window)) =
            self.shared.claim_pointer_lock(self.window.id())
        {
            release_native_pointer_lock(&previous_window, &mut previous_state.borrow_mut());
        }
        let mut state = self.state.borrow_mut();
        state.pointer_locked = true;
        state.push(Event::PointerLockChanged { locked: true });
        Ok(())
    }

    fn pointer_locked(&self) -> bool {
        self.state.borrow().pointer_locked
    }

    fn restore(&mut self) -> Result<()> {
        self.window.set_minimized(false);
        self.window.set_maximized(false);
        Ok(())
    }

    fn focus(&mut self) -> Result<()> {
        self.window.focus_window();
        Ok(())
    }

    fn request_attention(&mut self) -> bool {
        if self.window.has_focus() {
            // X11 would keep the mark until the window lost the focus and got
            // it again.
            return true;
        }
        self.window
            .request_user_attention(Some(::winit::window::UserAttentionType::Informational));
        self.state.borrow_mut().wants_attention = true;
        true
    }

    fn request_move(&mut self) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            // AppKit can deliver events while it moves the window, so nothing
            // may be borrowed meanwhile.
            let press = self.state.borrow_mut().left_press.take();
            if let Some(press) = press {
                if !native_move::left_button_is_held() {
                    // A click that is over already. Its release is queued.
                    return Ok(());
                }
                if press.move_window() {
                    self.state.borrow_mut().begin_native_move();
                    return Ok(());
                }
            }
        }
        let outer = self
            .window
            .outer_position()
            .map_err(|_| Error::EventDispatchError)?;
        let mut state = self.state.borrow_mut();
        state.manual_move_active = true;
        state.manual_move_origin_outer_x = outer.x;
        state.manual_move_origin_outer_y = outer.y;
        state.manual_move_origin_global_x = outer.x as f64 + state.cursor_physical_x;
        state.manual_move_origin_global_y = outer.y as f64 + state.cursor_physical_y;
        Ok(())
    }





    fn move_window(&mut self, x: i32, y: i32) -> Result<()> {
        if self.is_gone() {
            return Ok(());
        }
        self.window
            .set_outer_position(LogicalPosition::new(x as f32, y as f32));
        Ok(())
    }


    fn get_screen_size(&mut self) -> Result<(u32, u32)> {
        let Some(monitor) = self.window.current_monitor() else {
            return Ok((
                self.current_size.width as u32,
                self.current_size.height as u32,
            ));
        };
        let size = monitor.size();
        Ok((size.width, size.height))
    }

    fn surface_id(&self) -> u32 {
        self.surface_id
    }

    fn platform_window_id(&self) -> u64 {
        self.surface_id as u64
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn set_resizable(&mut self, resizable: bool) -> Result<()> {
        if self.is_gone() {
            return Ok(());
        }
        self.window.set_resizable(resizable);
        Ok(())
    }

    fn set_opaque(&mut self, _opaque: bool) -> Result<()> {
        Ok(())
    }

    fn set_menu_titles(&mut self, _menu_titles: &str) -> Result<()> {
        #[cfg(target_os = "macos")]
        self.shared.menus.borrow_mut().update(
            &self.window,
            self.surface_id,
            _menu_titles,
            Rc::downgrade(&self.state),
        )?;
        Ok(())
    }

    #[cfg(feature = "accessibility")]
    fn accessibility_active(&mut self) -> bool {
        self.accessibility
            .borrow_mut()
            .as_mut()
            .is_some_and(|accessibility| accessibility.is_active())
    }

    #[cfg(feature = "accessibility")]
    fn sync_accessibility(&mut self, tree: scarlet_ui_core::accessibility::AccessibilityTree) {
        if let Some(accessibility) = self.accessibility.borrow_mut().as_mut() {
            accessibility.sync(tree, self.window.scale_factor());
        }
    }

    #[cfg(feature = "accessibility")]
    fn poll_accessibility_action(
        &mut self,
    ) -> Option<scarlet_ui_core::accessibility::AccessibilityActionRequest> {
        self.accessibility.borrow_mut().as_mut()?.poll_action()
    }

    fn sync_text_input(&mut self, state: Option<&TextInputElementState>) {
        let Some(state) = state else {
            let mut event_state = self.state.borrow_mut();
            event_state.ime_preedit_active = false;
            event_state.discard_pending_empty_preedit();
            event_state.ime_area = None;
            if self.ime_allowed {
                self.window.set_ime_allowed(false);
                self.ime_allowed = false;
            }
            return;
        };
        if !self.ime_allowed {
            self.window.set_ime_allowed(true);
            self.ime_allowed = true;
        }
        let area = (
            LogicalPosition::new(state.cursor_rect.origin.x, state.cursor_rect.origin.y),
            LogicalSize::new(state.cursor_rect.size.width, state.cursor_rect.size.height),
        );
        // An input method can answer this with an event, which leads back here.
        if self.state.borrow_mut().ime_area.replace(area) != Some(area) {
            self.window.set_ime_cursor_area(area.0, area.1);
        }
    }

    fn raw_window_handle(&self) -> Option<raw_window_handle::RawWindowHandle> {
        use raw_window_handle::HasWindowHandle;
        self.window.window_handle().ok().map(|h| h.as_raw())
    }

    fn raw_display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle> {
        use raw_window_handle::HasDisplayHandle;
        self.window.display_handle().ok().map(|h| h.as_raw())
    }
}

impl Drop for WinitPlatformWindow {
    fn drop(&mut self) {
        self.save_frame();
        self.shared.remove_window(self.window.id());
    }
}

impl WinitPlatformWindow {
    fn present_buffer(&mut self, buffer: &Buffer) -> Result<()> {
        if self.is_gone() {
            return Ok(());
        }
        let physical_size = self.inner_size();
        let width = physical_size.width.max(1);
        let height = physical_size.height.max(1);
        self.resize_surface(width, height)?;
        let mut surface_buffer = self.surface.buffer_mut().map_err(|_| Error::RenderError)?;
        copy_scaled(buffer, &mut surface_buffer, width, height);
        surface_buffer.present().map_err(|_| Error::RenderError)
    }
}

fn physical_to_logical_len(value: u32, scale_factor: f64) -> u32 {
    ((value as f64 / scale_factor.max(0.001)).round() as u32).max(1)
}

fn scale_factor_to_milli(scale_factor: f64) -> u32 {
    (scale_factor.max(0.001) * 1000.0).round() as u32
}

fn physical_to_logical_pos(value: f64, scale_factor: f64) -> Option<f32> {
    finite(value / scale_factor.max(0.001))
}

/// A coordinate for the core, which takes no others than finite ones.
fn finite(value: f64) -> Option<f32> {
    let value = value as f32;
    value.is_finite().then_some(value)
}

/// How many notches of a wheel some lines are. Windows, X11 and Wayland give a line
/// for each notch, and the first two give parts of one for finer wheels. For a plain
/// mouse, macOS gives an event for each notch, with 0.1 lines if it was a slow one
/// and ten or more if it was quick. So there each is a notch at least, and only a few
/// if it is quick.
fn wheel_notches(lines: f32, accelerated: bool) -> f32 {
    if !accelerated || lines == 0.0 || !lines.is_finite() {
        return lines;
    }
    lines.abs().sqrt().round().max(1.0).copysign(lines)
}

/// The distance of a wheel event in logical pixels. An axis without a finite one
/// does not move.
fn map_winit_wheel_delta(delta: MouseScrollDelta, scale: f64) -> (f32, f32, ScrollSource) {
    let distance = |value| finite(value).unwrap_or(0.0);
    match delta {
        MouseScrollDelta::LineDelta(x, y) => {
            let lines = |lines| {
                let notches = wheel_notches(lines, cfg!(target_os = "macos"));
                distance(f64::from(notches * WHEEL_LINE))
            };
            (lines(x), lines(y), ScrollSource::Wheel)
        }
        MouseScrollDelta::PixelDelta(delta) => {
            let scale = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };
            (
                distance(delta.x / scale),
                distance(delta.y / scale),
                ScrollSource::Trackpad,
            )
        }
    }
}

fn f64_to_i32_saturated(value: f64) -> i32 {
    if value <= i32::MIN as f64 {
        i32::MIN
    } else if value >= i32::MAX as f64 {
        i32::MAX
    } else {
        value as i32
    }
}

fn physical_to_logical_size(width: u32, height: u32, scale_factor: f64) -> Size {
    Size::new(
        physical_to_logical_len(width, scale_factor) as f32,
        physical_to_logical_len(height, scale_factor) as f32,
    )
}

fn next_surface_id() -> u32 {
    static NEXT_SURFACE_ID: AtomicU32 = AtomicU32::new(1);
    NEXT_SURFACE_ID.fetch_add(1, Ordering::Relaxed).max(1)
}

fn copy_scaled(buffer: &Buffer, dst: &mut [u32], dst_width: u32, dst_height: u32) {
    let src_width = buffer.width().max(1);
    let src_height = buffer.height().max(1);
    let src = buffer.as_slice();
    if src_width == dst_width && src_height == dst_height {
        let len = dst.len().min(src.len());
        dst[..len].copy_from_slice(&src[..len]);
        return;
    }

    for y in 0..dst_height {
        let src_y = (y as u64 * src_height as u64 / dst_height as u64) as u32;
        for x in 0..dst_width {
            let src_x = (x as u64 * src_width as u64 / dst_width as u64) as u32;
            let src_index = (src_y * src_width + src_x) as usize;
            let dst_index = (y * dst_width + x) as usize;
            if let (Some(dst_px), Some(src_px)) = (dst.get_mut(dst_index), src.get(src_index)) {
                *dst_px = *src_px;
            }
        }
    }
}

fn map_mouse_button(button: WinitMouseButton) -> Option<MouseButton> {
    match button {
        WinitMouseButton::Left => Some(MouseButton::Left),
        WinitMouseButton::Middle => Some(MouseButton::Middle),
        WinitMouseButton::Right => Some(MouseButton::Right),
        _ => None,
    }
}

fn map_wheel_phase(phase: TouchPhase) -> WheelPhase {
    match phase {
        TouchPhase::Started => WheelPhase::Started,
        TouchPhase::Moved => WheelPhase::Moved,
        TouchPhase::Ended => WheelPhase::Ended,
        TouchPhase::Cancelled => WheelPhase::Cancelled,
    }
}

#[cfg(test)]
mod destroyed_window_tests {
    use super::*;

    #[test]
    fn a_destroyed_window_tells_only_that_it_is_gone() {
        let mut state = WinitEventState::new(1.0);
        let gone = state.gone.clone();
        state.frame_changed = true;
        state.push(Event::Resize {
            width: 300,
            height: 200,
        });
        state.defer_empty_preedit();
        state.window_destroyed();

        assert!(gone.get());
        assert!(!state.frame_changed);
        state.flush_pending_empty_preedit();
        assert!(matches!(state.pop(), Some(Event::Quit)));
        assert!(state.pop().is_none());
    }

    #[test]
    fn a_destroyed_window_gives_the_pointer_back_before_it_quits() {
        let mut state = WinitEventState::new(1.0);
        state.pointer_locked = true;
        state.window_destroyed();
        assert!(matches!(
            state.pop(),
            Some(Event::PointerLockChanged { locked: false })
        ));
        assert!(matches!(state.pop(), Some(Event::Quit)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scarlet_ui_core::platform::{WindowFrame, WindowTitleBar};

    #[test]
    fn occlusion_is_reported_once_and_an_expose_always_reports_presenting_again() {
        let mut state = WinitEventState::new(1.0);
        state.set_suspended(false);
        assert!(state.pop().is_none());
        state.set_suspended(true);
        state.set_suspended(true);
        assert!(matches!(
            state.pop(),
            Some(Event::WindowSuspendedChanged { suspended: true })
        ));
        assert!(state.pop().is_none());
        state.exposed();
        // The expose ends the suspension first, so a following
        // Occluded(false) is not dropped as a duplicate.
        assert!(matches!(
            state.pop(),
            Some(Event::WindowSuspendedChanged { suspended: false })
        ));
        assert!(matches!(state.pop(), Some(Event::Exposed)));
        state.set_suspended(false);
        assert!(state.pop().is_none());
        // An expose after no suspension still says to paint again, because
        // the surface may have lost the old contents.
        state.exposed();
        assert!(matches!(state.pop(), Some(Event::Exposed)));
        assert!(state.pop().is_none());
    }

    #[test]
    fn modifier_only_changes_publish_command_control_and_release_for_pointer_actions() {
        let mut state = WinitEventState::new(1.0);
        for native in [
            ModifiersState::SUPER,
            ModifiersState::CONTROL,
            ModifiersState::empty(),
        ] {
            let modifiers = map_modifiers(native);
            state.push_modifiers(modifiers);
            assert_eq!(state.modifiers, modifiers);
            assert!(
                matches!(state.pop(), Some(Event::ModifiersChanged(actual)) if actual == modifiers)
            );
            assert!(
                state.pop().is_none(),
                "modifier changes must not synthesize text"
            );
            state.push_modifiers(modifiers);
            assert!(state.pop().is_none());
        }
    }

    #[test]
    fn application_shortcuts_emit_keys_without_printable_text() {
        for modifiers in [
            KeyModifiers {
                control: true,
                ..KeyModifiers::empty()
            },
            KeyModifiers {
                super_key: true,
                ..KeyModifiers::empty()
            },
        ] {
            for key in [
                Key::Character("a".into()),
                Key::Character("s".into()),
                Key::Named(NamedKey::Space),
            ] {
                let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
                state.modifiers = modifiers;
                state.push_keyboard_input(&key, WinitElementState::Pressed);
                state.push_keyboard_input(&key, WinitElementState::Released);
                assert!(matches!(
                    state.pop(),
                    Some(Event::Keyboard(KeyEvent::Pressed { .. }))
                ));
                assert!(matches!(
                    state.pop(),
                    Some(Event::Keyboard(KeyEvent::Released { .. }))
                ));
                assert!(state.pop().is_none());
            }
        }
    }

    #[test]
    fn shifted_and_altgr_text_remain_printable() {
        for (modifiers, text, expected) in [
            (
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::empty()
                },
                "A",
                'A',
            ),
            (
                KeyModifiers {
                    control: true,
                    alt: true,
                    ..KeyModifiers::empty()
                },
                "€",
                '€',
            ),
            (
                KeyModifiers {
                    alt: true,
                    ..KeyModifiers::empty()
                },
                "ø",
                'ø',
            ),
        ] {
            let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
            state.modifiers = modifiers;
            state.push_keyboard_input(&Key::Character(text.into()), WinitElementState::Pressed);
            assert!(matches!(
                state.pop(),
                Some(Event::Keyboard(KeyEvent::Pressed { .. }))
            ));
            assert!(
                matches!(state.pop(), Some(Event::Keyboard(KeyEvent::Char { c })) if c == expected)
            );
            assert!(state.pop().is_none());
        }
    }

    #[test]
    fn space_emits_one_text_event_per_press_and_repeat() {
        for key in [Key::Named(NamedKey::Space), Key::Character(" ".into())] {
            let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
            state.push_keyboard_input(&key, WinitElementState::Pressed);
            state.push_keyboard_input(&key, WinitElementState::Pressed);
            state.push_keyboard_input(&key, WinitElementState::Released);
            assert!(matches!(
                state.pop(),
                Some(Event::Keyboard(KeyEvent::Pressed { .. }))
            ));
            assert!(matches!(
                state.pop(),
                Some(Event::Keyboard(KeyEvent::Char { c: ' ' }))
            ));
            assert!(matches!(
                state.pop(),
                Some(Event::Keyboard(KeyEvent::Pressed { .. }))
            ));
            assert!(matches!(
                state.pop(),
                Some(Event::Keyboard(KeyEvent::Char { c: ' ' }))
            ));
            assert!(matches!(
                state.pop(),
                Some(Event::Keyboard(KeyEvent::Released { .. }))
            ));
            assert!(state.pop().is_none());
        }
    }

    #[test]
    fn space_during_ime_preedit_does_not_insert_raw_text() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
        state.ime_preedit_active = true;
        state.push_keyboard_input(&Key::Named(NamedKey::Space), WinitElementState::Pressed);
        state.push_keyboard_input(&Key::Named(NamedKey::Space), WinitElementState::Released);
        assert!(matches!(
            state.pop(),
            Some(Event::Keyboard(KeyEvent::Pressed { .. }))
        ));
        assert!(matches!(
            state.pop(),
            Some(Event::Keyboard(KeyEvent::Released { .. }))
        ));
        assert!(state.pop().is_none());
    }

    #[test]
    fn platform_defaults_and_window_limits_reach_native_attributes() {
        assert_eq!(WINIT_WINDOW_DEFAULTS.decoration, WindowDecoration::SYSTEM);
        let mut request = WindowCreateRequest::new("test.window", "Native", Size::new(800., 600.));
        request.size_limits = scarlet_ui_core::element::WindowSizeLimits {
            min: Some(Size::new(300., 200.)),
            max: Some(Size::new(1200., 900.)),
            resizable: false,
        };
        request.decoration = WindowDecoration::DEFAULT;
        let attributes = window_attributes(&request).unwrap();
        assert!(attributes.decorations);
        assert!(!attributes.resizable);
        assert_eq!(
            attributes.min_inner_size,
            Some(LogicalSize::new(300f32, 200f32).into())
        );
        assert_eq!(
            attributes.max_inner_size,
            Some(LogicalSize::new(1200f32, 900f32).into())
        );
        for explicit in [WindowDecoration::CUSTOM, WindowDecoration::NONE] {
            request.decoration = explicit;
            assert!(!window_attributes(&request).unwrap().decorations);
        }
    }

    #[test]
    fn system_owned_frame_or_titlebar_enables_platform_window_decorations() {
        assert!(system_window_decorations_enabled(WindowDecoration::SYSTEM));
        assert!(system_window_decorations_enabled(WindowDecoration::new(
            WindowFrame::System,
            WindowTitleBar::Custom,
        )));
        assert!(!system_window_decorations_enabled(WindowDecoration::CUSTOM));
        assert!(!system_window_decorations_enabled(WindowDecoration::NONE));
    }

    #[test]
    fn system_overlay_keeps_native_controls_and_requires_a_supported_frame() {
        assert!(system_window_decorations_enabled(
            WindowDecoration::SYSTEM_OVERLAY
        ));
        assert_eq!(
            validate_window_decoration(WindowDecoration::new(
                WindowFrame::Custom,
                WindowTitleBar::SystemOverlay
            )),
            Err(Error::WindowDecorationUnsupported)
        );
        #[cfg(target_os = "macos")]
        assert!(validate_window_decoration(WindowDecoration::SYSTEM_OVERLAY).is_ok());
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            validate_window_decoration(WindowDecoration::SYSTEM_OVERLAY),
            Err(Error::WindowDecorationUnsupported)
        );
    }

    #[test]
    fn system_titlebar_requires_a_system_frame() {
        assert_eq!(
            validate_window_decoration(WindowDecoration::new(
                WindowFrame::Custom,
                WindowTitleBar::System,
            )),
            Err(Error::WindowDecorationUnsupported)
        );
    }

    #[test]
    fn cursor_presence_changes_emit_once_per_boundary_crossing() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
        assert!(state.set_cursor_inside(true));
        assert!(!state.set_cursor_inside(true));
        assert!(state.set_cursor_inside(false));
        assert!(!state.set_cursor_inside(false));
    }

    #[test]
    fn native_tracking_mouse_up_cancels_capture_and_manual_move_once() {
        let mut state = WinitEventState::new_with_wheel_coalesce(2.0, false);
        state.cursor_x = 100.0;
        state.cursor_y = 200.0;
        state
            .click_state
            .press_count(MouseButton::Left, 100.0, 200.0);
        state.manual_move_active = true;
        state.reconcile_pointer_buttons(1);
        assert!(state.manual_move_active);
        assert!(state.pop().is_none());

        state.reconcile_pointer_buttons(0);
        assert!(!state.manual_move_active);
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 100.0,
                y: 200.0,
            }))
        ));
        assert!(state.click_state.active_button.is_none());
        state.reconcile_pointer_buttons(0);
        assert!(
            state.pop().is_none(),
            "cancel must not synthesize clicks or repeat"
        );
    }

    #[test]
    fn a_move_by_the_system_cancels_the_press_and_takes_a_late_release() {
        for released in [true, false] {
            let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
            state.click_state.press_count(MouseButton::Left, 5.0, 6.0);
            state.begin_native_move();
            assert!(matches!(
                state.pop(),
                Some(Event::Mouse(MouseEvent::ButtonCancelled {
                    button: MouseButton::Left,
                    ..
                }))
            ));
            assert!(state.pop().is_none());
            assert!(!state.ends_native_move(MouseButton::Right, WinitElementState::Released));
            if released {
                assert!(state.ends_native_move(MouseButton::Left, WinitElementState::Released));
            }
            // The next click is an ordinary one, whether or not AppKit told of
            // the release.
            assert!(!state.ends_native_move(MouseButton::Left, WinitElementState::Pressed));
            assert!(!state.ends_native_move(MouseButton::Left, WinitElementState::Released));
        }
    }

    #[test]
    fn pointer_reconciliation_keeps_other_held_buttons() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
        state.click_state.press_count(MouseButton::Right, 0.0, 0.0);
        state.reconcile_pointer_buttons(2);
        assert_eq!(state.click_state.active_button, Some(MouseButton::Right));
        assert!(state.pop().is_none());
        state.reconcile_pointer_buttons(0);
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Right,
                ..
            }))
        ));
    }

    #[test]
    fn cursor_position_changes_emit_once_per_position() {
        let mut state = WinitEventState::new_with_wheel_coalesce(2.0, false);
        assert!(state.update_cursor_position(10.0, 12.0));
        assert!(!state.update_cursor_position(10.0, 12.0));
        assert!(state.update_cursor_position(11.0, 12.0));
        assert_eq!((state.cursor_x, state.cursor_y), (5.5, 6.0));
        assert!(state.update_cursor_position(12.0, 12.0));
        assert_eq!((state.cursor_x, state.cursor_y), (6.0, 6.0));
        for (x, y) in [(f64::NAN, 12.0), (12.0, f64::INFINITY), (f64::MAX, 0.0)] {
            assert!(!state.update_cursor_position(x, y));
        }
        assert_eq!((state.cursor_x, state.cursor_y), (6.0, 6.0));
        assert_eq!(
            (state.cursor_physical_x, state.cursor_physical_y),
            (12.0, 12.0)
        );
    }

    #[test]
    fn line_wheel_mapping_preserves_platform_direction() {
        assert_eq!(
            map_winit_wheel_delta(MouseScrollDelta::LineDelta(1.0, -1.0), 1.0),
            (60.0, -60.0, ScrollSource::Wheel)
        );
    }

    #[test]
    fn parts_of_a_notch_add_up_and_accelerated_lines_are_whole_notches() {
        let parts: f32 = (0..8).map(|_| wheel_notches(0.125, false)).sum();
        assert_eq!(parts, 1.0);
        assert_eq!(wheel_notches(-3.0, false), -3.0);
        for (lines, notches) in [
            (0.0, 0.0),
            (0.1, 1.0),
            (-0.1, -1.0),
            (1.0, 1.0),
            (-3.0, -2.0),
            (10.0, 3.0),
            (-30.0, -5.0),
        ] {
            assert_eq!(wheel_notches(lines, true), notches, "{lines}");
        }
        assert!(wheel_notches(f32::NAN, true).is_nan());
    }

    #[test]
    fn trackpad_mapping_preserves_platform_direction_while_scaling() {
        assert_eq!(
            map_winit_wheel_delta(
                MouseScrollDelta::PixelDelta(PhysicalPosition::new(20.0, -10.0)),
                2.0,
            ),
            (10.0, -5.0, ScrollSource::Trackpad)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_supports_system_frame_with_custom_titlebar() {
        assert_eq!(
            validate_window_decoration(WindowDecoration::new(
                WindowFrame::System,
                WindowTitleBar::Custom,
            )),
            Ok(())
        );
    }

    fn wheel(delta_y: f32, phase: WheelPhase, source: ScrollSource) -> Event {
        Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y,
            x: 10.0,
            y: 20.0,
            phase,
            source,
        })
    }

    fn trackpad_moved(delta_y: f32, x: f32, y: f32) -> Event {
        Event::Mouse(MouseEvent::Wheel {
            delta_x: 1.0,
            delta_y,
            x,
            y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        })
    }

    #[test]
    fn device_motion_routes_only_to_exclusive_pointer_lock_owner() {
        let mut owner_state = WinitEventState::new_with_wheel_coalesce(1.0, false);
        let mut other_state = WinitEventState::new_with_wheel_coalesce(1.0, false);
        owner_state.pointer_locked = true;
        other_state.pointer_locked = true;

        assert!(matches!(
            relative_motion_event(3.6, -2.4, true, &owner_state),
            Some(Event::Mouse(MouseEvent::RelativeMotion {
                dx: 3.6,
                dy: -2.4
            }))
        ));
        assert!(relative_motion_event(3.6, -2.4, false, &other_state).is_none());
        assert!(relative_motion_event(f64::NAN, -2.4, true, &owner_state).is_none());

        owner_state.window_focused = false;
        assert!(relative_motion_event(3.6, -2.4, true, &owner_state).is_none());
    }

    #[test]
    fn claiming_pointer_lock_replaces_previous_owner() {
        let mut owner = Some(1_u32);

        assert_eq!(replace_exclusive_owner(&mut owner, 2), Some(1));
        assert_eq!(owner, Some(2));
        assert_eq!(replace_exclusive_owner(&mut owner, 2), None);
        assert_eq!(owner, Some(2));
    }

    #[test]
    fn lifecycle_release_clears_only_owner_and_notifies_once() {
        let mut owner = Some(2_u32);
        assert!(!clear_exclusive_owner(&mut owner, 1));
        assert_eq!(owner, Some(2));
        assert!(clear_exclusive_owner(&mut owner, 2));
        assert_eq!(owner, None);

        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);
        state.pointer_locked = true;
        mark_pointer_lock_released(&mut state);
        mark_pointer_lock_released(&mut state);
        assert!(matches!(
            state.pop(),
            Some(Event::PointerLockChanged { locked: false })
        ));
        assert!(state.pop().is_none());
    }

    #[test]
    fn native_touch_keeps_each_contact_and_does_not_move_the_mouse_cursor() {
        let mut state = WinitEventState::new_with_wheel_coalesce(2.0, false);
        let device = DeviceId::dummy();
        state.push_native_touch_event(
            device,
            7,
            TouchPhase::Started,
            PhysicalPosition::new(20.0, 12.0),
        );
        state.push_native_touch_event(
            device,
            8,
            TouchPhase::Started,
            PhysicalPosition::new(40.0, 24.0),
        );
        let Some(Event::TouchFrame(first)) = state.pop() else {
            panic!("first native touch frame missing")
        };
        let Some(Event::TouchFrame(second)) = state.pop() else {
            panic!("second native touch frame missing")
        };
        assert_eq!((first.changes[0].x, first.changes[0].y), (10.0, 6.0));
        assert_ne!(first.changes[0].id, second.changes[0].id);
        assert_eq!((state.cursor_x, state.cursor_y), (0.0, 0.0));

        state.push_native_touch_event(
            device,
            7,
            TouchPhase::Ended,
            PhysicalPosition::new(24.0, 16.0),
        );
        let Some(Event::TouchFrame(up)) = state.pop() else {
            panic!("touch up missing")
        };
        assert_eq!(up.changes[0].id, first.changes[0].id);
        assert_eq!(up.changes[0].phase, UiTouchPhase::Up);
        state.cancel_native_touches();
        let Some(Event::TouchFrame(cancel)) = state.pop() else {
            panic!("touch cancel missing")
        };
        assert_eq!(cancel.changes.len(), 1);
        assert_eq!(cancel.changes[0].id, second.changes[0].id);
        assert_eq!(cancel.changes[0].phase, UiTouchPhase::Cancel);
    }

    #[test]
    fn slow_hidpi_trackpad_gestures_preserve_motion_in_both_directions() {
        for sign in [-1.0, 1.0] {
            let mut sum = (0.0, 0.0);
            for _ in 0..100 {
                let delta =
                    MouseScrollDelta::PixelDelta(PhysicalPosition::new(sign * 0.4, sign * 0.2));
                let (x, y, source) = map_winit_wheel_delta(delta, 2.0);
                assert_eq!(source, ScrollSource::Trackpad);
                sum.0 += x;
                sum.1 += y;
            }
            assert!((sum.0 - sign as f32 * 20.0).abs() < 0.001, "{sum:?}");
            assert!((sum.1 - sign as f32 * 10.0).abs() < 0.001, "{sum:?}");
        }
    }

    #[test]
    fn wheel_fraction_belongs_to_its_own_sample() {
        let map = |x, scale| {
            let delta = MouseScrollDelta::PixelDelta(PhysicalPosition::new(x, 0.0));
            map_winit_wheel_delta(delta, scale).0
        };
        // Whatever came before, in either direction and at another scale.
        for _ in 0..2 {
            assert_eq!(map(0.4, 1.0), 0.4);
            assert_eq!(map(-0.4, 1.0), -0.4);
            assert_eq!(map(0.4, 2.0), 0.2);
            assert_eq!(map(0.0, 2.0), 0.0);
            assert_eq!(map(f64::NAN, 2.0), 0.0);
            assert_eq!(map(f64::INFINITY, 2.0), 0.0);
            assert_eq!(map(0.4, f64::NAN), 0.4);
            assert_eq!(map(0.4, 0.0), 0.4);
        }
        // Wheels with a high resolution turn by parts of a notch.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            map_winit_wheel_delta(MouseScrollDelta::LineDelta(f32::NAN, 0.125), 2.0),
            (0.0, 7.5, ScrollSource::Wheel)
        );
    }

    #[test]
    fn half_a_pixel_reaches_a_handler_on_a_scaled_display_in_a_scrolled_view() {
        use scarlet_ui_core::{pipeline::RenderingPipeline, prelude::*};
        use std::{cell::RefCell, rc::Rc};

        let places = Rc::new(RefCell::new(Vec::new()));
        let recorded = places.clone();
        let canvas = Rectangle::new()
            .frame(100.0, 1000.0)
            .on_mouse_move(move |x, y| recorded.borrow_mut().push((x, y)));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Half a pixel", ScrollView::new(canvas).wheel_scale(1.0))
                .decorated(false)
                .shadow(false)
                .size(Size::new(100.0, 100.0))
                .create_element(),
        );
        pipeline.set_scale_milli(2000);
        pipeline.layout_initial();
        pipeline.render_for_present().unwrap();

        let mut state = WinitEventState::new_with_wheel_coalesce(2.0, false);
        // Half a logical pixel, in physical ones.
        let finger = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -1.0));
        let (delta_x, delta_y, source) = map_winit_wheel_delta(finger, state.scale_factor);
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x,
            delta_y,
            x: 50.0,
            y: 50.0,
            phase: WheelPhase::Moved,
            source,
        }));
        pipeline.render_for_present().unwrap();
        places.take();
        for x in [41.0, 42.0] {
            assert!(state.update_cursor_position(x, 20.0));
            pipeline.handle_event(&Event::Mouse(MouseEvent::Moved {
                x: state.cursor_x,
                y: state.cursor_y,
            }));
        }
        places.borrow_mut().dedup();
        assert_eq!(*places.borrow(), [(20.5, 10.5), (21.0, 10.5)]);
    }

    #[test]
    fn half_a_pixel_and_no_place_at_all_arrive_as_they_should_from_a_finger() {
        let mut state = WinitEventState::new_with_wheel_coalesce(2.0, false);
        let device = DeviceId::dummy();
        let nowhere = PhysicalPosition::new(f64::NAN, 3.0);
        let mut touch = |phase, at| {
            state.push_native_touch_event(device, 7, phase, at);
            let Some(Event::TouchFrame(frame)) = state.pop() else {
                return None;
            };
            Some((frame.changes[0].x, frame.changes[0].y))
        };
        assert_eq!(touch(TouchPhase::Started, nowhere), None);
        assert_eq!(touch(TouchPhase::Ended, nowhere), None);
        let at = PhysicalPosition::new(21.0, 13.0);
        assert_eq!(touch(TouchPhase::Started, at), Some((10.5, 6.5)));
        // The core has to hear that it ended all the same.
        assert_eq!(touch(TouchPhase::Ended, nowhere), Some((10.5, 6.5)));
    }

    #[test]
    fn consecutive_trackpad_moved_events_are_coalesced() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, true);

        state.push(wheel(0.0, WheelPhase::Started, ScrollSource::Trackpad));
        state.push(trackpad_moved(4.0, 10.0, 20.0));
        state.push(trackpad_moved(7.0, 30.0, 40.0));
        state.push(trackpad_moved(-2.0, 50.0, 60.0));

        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                phase: WheelPhase::Started,
                source: ScrollSource::Trackpad,
                ..
            }))
        ));
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_x: 1.0,
                delta_y: 4.0,
                x: 10.0,
                y: 20.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }))
        ));
        assert!(state.pop().is_none());
        state.last_trackpad_moved_emit_at = Some(
            Instant::now()
                .checked_sub(TRACKPAD_MOVED_MIN_INTERVAL + Duration::from_millis(1))
                .unwrap(),
        );
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_x: 2.0,
                delta_y: 5.0,
                x: 50.0,
                y: 60.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }))
        ));
        assert!(state.pop().is_none());
    }

    #[test]
    fn everything_that_waits_for_a_time_tells_when_it_is_due() {
        let now = Instant::now();
        let mut state = WinitEventState::new(1.0);
        assert_eq!(state.due_at(now), None, "nothing keeps the loop awake");

        let settles = now + Duration::from_secs(1);
        state.frame_settles_at = Some(settles);
        assert_eq!(state.due_at(now), Some(settles));
        state.pending_trackpad_end = Some(PendingTrackpadEnd {
            event: trackpad_moved(0.0, 0.0, 0.0),
            queued_at: now,
        });
        assert_eq!(state.due_at(now), Some(now + TRACKPAD_END_GRACE));
        state.last_trackpad_moved_emit_at = Some(now);
        state.pending_trackpad_moved = Some(PendingTrackpadMoved {
            event: trackpad_moved(1.0, 0.0, 0.0),
        });
        let next = now + TRACKPAD_MOVED_MIN_INTERVAL;
        assert_eq!(state.due_at(now), Some(next));
        state.pending_empty_preedit = Some((1, 1));
        assert_eq!(state.due_at(now), Some(now));

        // Once it is all handled, the loop can rest.
        state.frame_settles_at = None;
        state.flush_pending_empty_preedit();
        assert_eq!(state.due_at(now), Some(now), "an event is there to take");
        std::thread::sleep(TRACKPAD_END_GRACE);
        while state.pop().is_some() {}
        assert_eq!(state.due_at(Instant::now()), None);
    }

    #[test]
    fn trackpad_moved_events_are_rate_limited() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, true);

        state.push(trackpad_moved(4.0, 10.0, 20.0));
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_y: 4.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
                ..
            }))
        ));

        state.push(trackpad_moved(7.0, 30.0, 40.0));
        assert!(state.pop().is_none());

        state.last_trackpad_moved_emit_at = Some(
            Instant::now()
                .checked_sub(TRACKPAD_MOVED_MIN_INTERVAL + Duration::from_millis(1))
                .unwrap(),
        );
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_y: 7.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
                ..
            }))
        ));
    }

    #[test]
    fn discrete_wheel_moved_events_are_not_coalesced() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, true);

        state.push(wheel(4.0, WheelPhase::Moved, ScrollSource::Wheel));
        state.push(wheel(7.0, WheelPhase::Moved, ScrollSource::Wheel));

        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_y: 4.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Wheel,
                ..
            }))
        ));
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_y: 7.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Wheel,
                ..
            }))
        ));
        assert!(state.pop().is_none());
    }

    #[test]
    fn winit_trackpad_moved_coalescing_can_be_disabled() {
        let mut state = WinitEventState::new_with_wheel_coalesce(1.0, false);

        state.push(trackpad_moved(4.0, 10.0, 20.0));
        state.push(trackpad_moved(7.0, 30.0, 40.0));

        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_x: 1.0,
                delta_y: 4.0,
                x: 10.0,
                y: 20.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }))
        ));
        assert!(matches!(
            state.pop(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_x: 1.0,
                delta_y: 7.0,
                x: 30.0,
                y: 40.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }))
        ));
        assert!(state.pop().is_none());
    }

    #[test]
    fn winit_wheel_coalesce_env_flag_defaults_off_and_one_enables() {
        assert!(env_flag_enabled("1"));
        assert!(env_flag_enabled("true"));
        assert!(env_flag_enabled("on"));
        assert!(!env_flag_enabled(""));
        assert!(!env_flag_enabled("0"));
        assert!(!env_flag_enabled("false"));
        assert!(!env_flag_enabled("off"));
    }
}

fn map_modifiers(modifiers: ModifiersState) -> KeyModifiers {
    KeyModifiers {
        shift: modifiers.shift_key(),
        control: modifiers.control_key(),
        alt: modifiers.alt_key(),
        super_key: modifiers.super_key(),
    }
}

fn map_key(key: &Key) -> KeyCode {
    match key {
        Key::Named(NamedKey::Escape) => KeyCode::Escape,
        Key::Named(NamedKey::Enter) => KeyCode::Enter,
        Key::Named(NamedKey::Tab) => KeyCode::Tab,
        Key::Named(NamedKey::Backspace) => KeyCode::Backspace,
        Key::Named(NamedKey::Space) => KeyCode::Space,
        Key::Named(NamedKey::ArrowLeft) => KeyCode::Left,
        Key::Named(NamedKey::ArrowRight) => KeyCode::Right,
        Key::Named(NamedKey::ArrowUp) => KeyCode::Up,
        Key::Named(NamedKey::ArrowDown) => KeyCode::Down,
        Key::Named(NamedKey::Home) => KeyCode::Home,
        Key::Named(NamedKey::End) => KeyCode::End,
        Key::Named(NamedKey::PageUp) => KeyCode::PageUp,
        Key::Named(NamedKey::PageDown) => KeyCode::PageDown,
        Key::Named(NamedKey::Insert) => KeyCode::Insert,
        Key::Named(NamedKey::Delete) => KeyCode::Delete,
        Key::Named(NamedKey::F1) => KeyCode::F(1),
        Key::Named(NamedKey::F2) => KeyCode::F(2),
        Key::Named(NamedKey::F3) => KeyCode::F(3),
        Key::Named(NamedKey::F4) => KeyCode::F(4),
        Key::Named(NamedKey::F5) => KeyCode::F(5),
        Key::Named(NamedKey::F6) => KeyCode::F(6),
        Key::Named(NamedKey::F7) => KeyCode::F(7),
        Key::Named(NamedKey::F8) => KeyCode::F(8),
        Key::Named(NamedKey::F9) => KeyCode::F(9),
        Key::Named(NamedKey::F10) => KeyCode::F(10),
        Key::Named(NamedKey::F11) => KeyCode::F(11),
        Key::Named(NamedKey::F12) => KeyCode::F(12),
        Key::Character(text) => text.chars().next().map_or(KeyCode::Unknown, KeyCode::Char),
        _ => KeyCode::Unknown,
    }
}
