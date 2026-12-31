//! Single-canvas browser platform using SGFX's WebGPU execution backend.
#![cfg(target_arch = "wasm32")]

mod clicks;
mod damage;
mod file_drop;
mod frame_pacing;
mod glyphs;
mod menu;
mod notification;
mod paint;
mod safe_area;
mod system;
pub use safe_area::{SafeAreaMode, browser_safe_area_insets};
mod text_edit;
mod text_input;
mod touch;
mod wake;
mod wheel;
use scarlet_ui_core::{
    Application, ApplicationRunner, Buffer, Error, Result, View,
    event::{
        Event, FocusEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, ScrollSource,
        WHEEL_LINE, shortcut_is_registered,
    },
    geometry::{EdgeInsets, Point, Size},
    platform::{
        PlatformBackend, PlatformWindow, PlatformWindowDefaults, WindowCreateRequest,
        WindowDecoration,
    },
    renderer::{PaintBackend, RendererBackendKind},
};
pub use scarlet_ui_renderer_sgfx::{
    ExternalGpuSurface, ExternalGpuSurfaceRenderObject, SgfxCanvas, SgfxCanvasDraw,
    SgfxCanvasFrame, SgfxCanvasHandle, SgfxCanvasRenderObject, SgfxCanvasVertex, SgfxFrameLease,
    SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    AddEventListenerOptions, HtmlCanvasElement, KeyboardEvent, PointerEvent, WheelEvent,
};

type Tick = Box<dyn FnMut() -> Result<Option<std::time::Duration>>>;

/// Browser layout ownership. Embedded applications opt out of window safe-area
/// padding when their containing DOM layout already owns it.
#[derive(Clone, Copy, Debug, Default)]
pub struct WebOptions {
    pub safe_area: SafeAreaMode,
}
impl WebOptions {
    /// The standard options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set who keeps content away from the reserved edges of the screen.
    pub const fn safe_area(mut self, mode: SafeAreaMode) -> Self {
        self.safe_area = mode;
        self
    }
}

struct FrameLoop {
    tick: Option<Tick>,
    frame: Option<gloo_render::AnimationFrame>,
    /// Ends the rest of the page when the next timer is due.
    alarm: Option<wake::Alarm>,
    /// Something came up during the tick, which cannot have seen it.
    woken: bool,
    error: Option<String>,
    pacing: Rc<frame_pacing::FramePacing>,
    text_input: std::rc::Weak<text_input::TextInput>,
}

/// Owns the application, GPU resources, event listeners and scheduled frame.
/// Dropping this handle cancels the pending frame and releases those resources,
/// even when the browser has suspended animation frames in a background tab.
pub struct WebApp {
    state: Rc<RefCell<FrameLoop>>,
    safe_area: Rc<safe_area::SafeArea>,
}
impl WebApp {
    /// Current reserved edges in canvas-local logical pixels, read from the
    /// browser's CSS env(safe-area-inset-*) API unless a native host overrides it.
    pub fn safe_area_insets(&self) -> EdgeInsets {
        self.safe_area.insets()
    }

    /// Supply a native host's current safe-area API result in canvas logical
    /// units. Call again from safeAreaInsetsDidChange/rotation notifications.
    /// A host that already constrains its WebView to the safe area passes zero.
    pub fn set_safe_area_insets(&self, insets: EdgeInsets) {
        self.safe_area.set_host_override(Some(insets));
        tick_now(&self.state);
    }

    /// Resume automatic CSS env() acquisition after a native host override.
    pub fn use_browser_safe_area(&self) {
        self.safe_area.set_host_override(None);
        tick_now(&self.state);
    }
    /// Whether the application is still accepting animation frames.
    pub fn is_running(&self) -> bool {
        let state = self.state.borrow();
        !state.pacing.is_paused() && state.tick.is_some()
    }
    /// Suspend animation frames while retaining application state and GPU resources.
    /// The embedding page should blur/inert the canvas while it is paused;
    /// event listeners remain installed until this handle is dropped.
    pub fn pause(&self) {
        // Commit/blur while the runner is still live; DOM focus callbacks may
        // drain it synchronously, so do not hold the FrameLoop borrow here.
        let editor = self.state.borrow().text_input.upgrade();
        if let Some(editor) = editor {
            editor.suspend();
        }
        let mut state = self.state.borrow_mut();
        state.pacing.pause();
        state.frame.take();
        state.alarm.take();
    }

    /// Resume a paused application. Repeated calls do not create extra RAF loops.
    /// A terminally stopped or failed application cannot be restarted this way.
    pub fn resume(&self) {
        let restart = {
            let state = self.state.borrow();
            let restart = state.pacing.is_paused();
            state.pacing.resume();
            restart
        };
        let editor = self.state.borrow().text_input.upgrade();
        if let Some(editor) = editor {
            editor.resume();
        }
        if restart {
            schedule_frame(&self.state);
        }
    }

    /// The terminal runtime error, if rendering or event processing failed.
    pub fn error(&self) -> Option<String> {
        self.state.borrow().error.clone()
    }
}

fn schedule_frame(state: &Rc<RefCell<FrameLoop>>) {
    {
        let mut state = state.borrow_mut();
        state.woken |= state.tick.is_none();
        if state.pacing.is_paused() || state.tick.is_none() || state.frame.is_some() {
            return;
        }
        state.alarm.take();
    }
    let weak = Rc::downgrade(state);
    let frame = gloo_render::request_animation_frame(move |timestamp_ms| {
        let Some(state) = weak.upgrade() else {
            return;
        };
        {
            let mut state = state.borrow_mut();
            state.frame.take();
            if state.pacing.is_paused() || state.tick.is_none() {
                return;
            }
            state.pacing.on_animation_frame(timestamp_ms);
        }
        tick_now(&state);
    });
    state.borrow_mut().frame = Some(frame);
}

/// Rest for as long as the runner has nothing to do. Whatever comes up before
/// that asks for a frame, see [`wake`].
fn schedule_rest(state: &Rc<RefCell<FrameLoop>>, wait: std::time::Duration) {
    let woken = std::mem::take(&mut state.borrow_mut().woken);
    if woken || wait < wake::SHORTEST_REST {
        return schedule_frame(state);
    }
    let mut alarm = None;
    if wait != std::time::Duration::MAX {
        alarm = wake::Alarm::after(wait, Rc::downgrade(state));
        if alarm.is_none() {
            return schedule_frame(state);
        }
    }
    let mut state = state.borrow_mut();
    if !state.pacing.is_paused() && state.frame.is_none() {
        state.alarm = alarm;
    }
}

// Pointer and DOM editing callbacks also drain the runner synchronously. Taking
// the callback out prevents reentrant focus/select events from borrowing it.
fn tick_now(state: &Rc<RefCell<FrameLoop>>) {
    if state.borrow().pacing.is_paused() {
        return;
    }
    let Some(mut tick) = state.borrow_mut().tick.take() else {
        return;
    };
    match tick() {
        Ok(Some(wait)) => {
            state.borrow_mut().tick = Some(tick);
            // A synchronous pause/resume may have cancelled rAF while the
            // callback was taken. Rearm after restoring it; the scheduling
            // guard preserves one loop.
            schedule_rest(state, wait);
        }
        Ok(None) => {
            let mut state = state.borrow_mut();
            state.frame.take();
            state.alarm.take();
        }
        Err(error) => {
            web_sys::console::error_1(&JsValue::from_str(&error.to_string()));
            let mut state = state.borrow_mut();
            state.error = Some(error.to_string());
            state.frame.take();
            state.alarm.take();
        }
    }
}

/// Initialize WebGPU asynchronously, then run one application cycle per animation
/// frame while something changes. A page where nothing does asks for no frames.
/// Supply an explicitly CSS-sized canvas and install an embedded font before calling.
/// Characters that the font does not have are drawn with the fonts of the browser.
/// Additional native windows, popups and file dialogs are not supported yet.
///
/// Full-screen pages use `viewport-fit=cover` and size the canvas to the current
/// viewport (for example `100dvh`). CSS `env(safe-area-inset-*)` values then
/// reserve the interactive content while the backing surface stays full-size.
/// Embedded canvases use run_with_options and SafeAreaMode::Contained when
/// their containing DOM layout already owns safe-area positioning.
/// Native WebView hosts can instead forward their OS API result through
/// [`WebApp::set_safe_area_insets`], including subsequent safe-area changes.
pub async fn run<A: Application + View>(
    canvas: HtmlCanvasElement,
    app: A,
) -> std::result::Result<WebApp, JsValue> {
    run_with_options(canvas, app, WebOptions::default()).await
}

/// Start a canvas application with explicit safe-area layout ownership.
pub async fn run_with_options<A: Application + View>(
    canvas: HtmlCanvasElement,
    app: A,
    options: WebOptions,
) -> std::result::Result<WebApp, JsValue> {
    glyphs::install();
    let size = canvas_size(&canvas);
    let scale = scale_milli();
    update_backing(&canvas, size, scale);
    let gpu = sgfx_backend_wgpu::WindowContext::from_canvas(canvas.clone())
        .await
        .map_err(|e| JsValue::from_str(&format!("WebGPU initialization failed: {e}")))?;
    let menus = Rc::new(RefCell::new(menu::WebMenu::default()));
    let safe_area = Rc::new(safe_area::SafeArea::new(canvas.clone(), options.safe_area)?);
    menus.borrow_mut().set_safe_area_insets(safe_area.insets());
    menus.borrow_mut().resize(size);
    let paint = paint::WebPaint::new(gpu, canvas.width(), canvas.height(), menus.clone())
        .map_err(js_error)?;
    let pacing = Rc::new(frame_pacing::FramePacing::default());
    let state = Rc::new(RefCell::new(FrameLoop {
        tick: None,
        frame: None,
        alarm: None,
        woken: false,
        error: None,
        pacing: pacing.clone(),
        text_input: std::rc::Weak::new(),
    }));
    let waking = Rc::downgrade(&state);
    safe_area.on_change(move || wake::wake(&waking));
    let window = WebWindow::new_canvas(
        canvas,
        size,
        scale,
        Box::new(paint),
        menus,
        Rc::downgrade(&state),
        safe_area.clone(),
        pacing,
    )?;
    state.borrow_mut().text_input = Rc::downgrade(&window.text_input);
    let tick = ApplicationRunner::new(Box::new(WebBackend(Some(window))))
        .into_tick(app)
        .map_err(js_error)?;
    state.borrow_mut().tick = Some(Box::new(tick));
    schedule_frame(&state);
    Ok(WebApp { state, safe_area })
}

fn js_error(error: Error) -> JsValue {
    JsValue::from_str(&error.to_string())
}
/// What went wrong, as the browser puts it.
fn describe(error: &JsValue) -> String {
    match error.dyn_ref::<js_sys::Error>() {
        Some(error) => error.message().into(),
        None => format!("{error:?}"),
    }
}
fn scale_milli() -> u32 {
    (web_sys::window().unwrap().device_pixel_ratio() * 1000.0)
        .round()
        .max(1.0) as u32
}
fn canvas_size(canvas: &HtmlCanvasElement) -> Size {
    Size::new(
        canvas.client_width().max(1) as f32,
        canvas.client_height().max(1) as f32,
    )
}
fn backing_size(size: Size, scale: u32) -> (u32, u32) {
    let physical = |length: f32| (length * scale as f32 / 1000.0).ceil().max(1.0) as u32;
    (physical(size.width), physical(size.height))
}
fn update_backing(canvas: &HtmlCanvasElement, size: Size, scale: u32) {
    let (w, h) = backing_size(size, scale);
    if canvas.width() != w {
        canvas.set_width(w);
    }
    if canvas.height() != h {
        canvas.set_height(h);
    }
}
struct WebBackend(Option<WebWindow>);
impl PlatformBackend for WebBackend {
    fn window_defaults(&mut self) -> PlatformWindowDefaults {
        PlatformWindowDefaults::new(false).with_decoration(WindowDecoration::NONE)
    }
    fn output_scale_milli(&mut self) -> u32 {
        scale_milli()
    }
    fn create_window(&mut self, _: WindowCreateRequest) -> Result<Box<dyn PlatformWindow>> {
        self.0
            .take()
            .map(|w| Box::new(w) as Box<dyn PlatformWindow>)
            .ok_or(Error::WindowCreationFailed)
    }
    fn show_notification(
        &mut self,
        notification: scarlet_ui_core::notification::Notification,
        receipt: scarlet_ui_core::notification::NotificationHandle,
    ) {
        notification::show(notification, receipt);
    }
}

/// Marks the title of a page that asks for attention.
const ATTENTION: &str = "\u{25cf} ";

struct WebWindow {
    canvas: HtmlCanvasElement,
    size: Size,
    scale: u32,
    events: Rc<RefCell<VecDeque<Event>>>,
    file_drops: file_drop::FileDrops,
    /// Whether the title is marked. The application may use the same mark.
    attention: Rc<Cell<bool>>,
    pacing: Rc<frame_pacing::FramePacing>,
    paint: Option<Box<dyn PaintBackend>>,
    listeners: Vec<(&'static str, Closure<dyn FnMut(PointerEvent)>)>,
    input_listeners: Vec<(&'static str, Closure<dyn FnMut(web_sys::Event)>)>,
    lifecycle_listeners: Vec<(
        web_sys::EventTarget,
        &'static str,
        Closure<dyn FnMut(web_sys::Event)>,
    )>,
    original_tab_index: Option<String>,
    menus: Rc<RefCell<menu::WebMenu>>,
    context_menu_open: Rc<Cell<bool>>,
    context_menu_restore_editor: bool,
    hover_handoff: menu::HoverHandoff,
    menu_touch: touch::MenuTouchRouting,
    text_input: Rc<text_input::TextInput>,
    safe_area: Rc<safe_area::SafeArea>,
    applied_safe_area: EdgeInsets,
    watch: wake::CanvasWatch,
}
impl WebWindow {
    fn new_canvas(
        canvas: HtmlCanvasElement,
        size: Size,
        scale: u32,
        paint: Box<dyn PaintBackend>,
        menus: Rc<RefCell<menu::WebMenu>>,
        runner: std::rc::Weak<RefCell<FrameLoop>>,
        safe_area: Rc<safe_area::SafeArea>,
        pacing: Rc<frame_pacing::FramePacing>,
    ) -> std::result::Result<Self, JsValue> {
        let original_tab_index = canvas.get_attribute("tabindex");
        canvas.set_tab_index(0);
        let events = Rc::default();
        let text_input =
            text_input::TextInput::new(canvas.clone(), Rc::clone(&events), runner.clone())?;
        let watch = wake::CanvasWatch::new(&canvas, runner.clone())?;
        let mut window = Self {
            canvas,
            size,
            scale,
            events,
            file_drops: file_drop::FileDrops::default(),
            attention: Rc::default(),
            pacing,
            text_input,
            paint: Some(paint),
            listeners: Vec::new(),
            input_listeners: Vec::new(),
            lifecycle_listeners: Vec::new(),
            original_tab_index,
            menus,
            context_menu_open: Rc::new(Cell::new(false)),
            context_menu_restore_editor: false,
            hover_handoff: menu::HoverHandoff::default(),
            menu_touch: touch::MenuTouchRouting::default(),
            applied_safe_area: safe_area.insets(),
            safe_area,
            watch,
        };
        let pressed = Rc::new(Cell::new(None));
        let clicks = Rc::new(Cell::new(clicks::Clicks::default()));
        let touches = Rc::new(RefCell::new(touch::TouchContacts::default()));
        let tap = Rc::new(Cell::new(None::<(i32, f32, f32)>));
        for kind in [
            "pointermove",
            "pointerdown",
            "pointerup",
            "pointercancel",
            "pointerleave",
            "lostpointercapture",
        ] {
            let canvas = window.canvas.clone();
            let events = window.events.clone();
            let pressed = pressed.clone();
            let clicks = clicks.clone();
            let touches = touches.clone();
            let runner = runner.clone();
            let text_input = window.text_input.clone();
            let tap = tap.clone();
            let menus = window.menus.clone();
            let context_menu_open = window.context_menu_open.clone();
            let waking = runner.clone();
            let handle = move |e: PointerEvent| {
                if e.pointer_type() != "touch" && !e.is_primary() {
                    return;
                }
                let Some((x, y)) = place_in_canvas(&canvas, &e) else {
                    return;
                };
                if kind == "pointerdown" {
                    e.prevent_default(); // DOM focus must follow resolved ScarletUI focus.
                    // Finish pending DOM text before core can switch the focused field.
                    text_input.commit_dom();
                    if e.is_primary() && e.button() == 0 && menus.borrow().owns_pointer(y) {
                        // Menu keyboard navigation belongs to the canvas, not
                        // to the hidden editor. Internal blur retains selection.
                        text_input.focus_canvas();
                    }
                    if e.is_primary()
                        && e.button() == 0
                        && !menus.borrow().owns_pointer(y)
                        && !context_menu_open.get()
                    {
                        tap.set(Some((e.pointer_id(), x, y)));
                    } else {
                        tap.set(None);
                    }
                }
                if let Some((id, start_x, start_y)) = tap.get() {
                    if id != e.pointer_id()
                        || text_edit::tap_moved(start_x, start_y, x, y)
                        || matches!(kind, "pointercancel" | "lostpointercapture")
                    {
                        tap.set(None);
                    }
                }
                let finish_tap = || {
                    if kind == "pointerup" && tap.take().is_some() {
                        text_input.begin_tap();
                        if let Some(runner) = runner.upgrade() {
                            tick_now(&runner);
                        }
                        if !context_menu_open.get() {
                            text_input.finish_tap(x, y);
                        }
                    }
                };
                if e.pointer_type() == "touch" {
                    if kind == "pointerdown" {
                        if !text_input.focused() {
                            text_input.focus_canvas();
                        }
                        let _ = canvas.set_pointer_capture(e.pointer_id());
                    }
                    let frame =
                        touches
                            .borrow_mut()
                            .pointer(kind, e.pointer_id(), x, y, e.time_stamp());
                    if let Some(frame) = frame {
                        events.borrow_mut().push_back(Event::TouchFrame(frame));
                    }
                    if matches!(kind, "pointerup" | "pointercancel") {
                        let _ = canvas.release_pointer_capture(e.pointer_id());
                    }
                    finish_tap();
                    return;
                }
                let button = match e.button() {
                    1 => MouseButton::Middle,
                    2 => MouseButton::Right,
                    _ => MouseButton::Left,
                };
                let event = match kind {
                    "pointerdown" => {
                        if !text_input.focused() {
                            text_input.focus_canvas();
                        }
                        pressed.set(Some(button));
                        let _ = canvas.set_pointer_capture(e.pointer_id());
                        let mut counted = clicks.get();
                        let click_count = counted.press(e.button(), x, y, e.time_stamp());
                        clicks.set(counted);
                        MouseEvent::ButtonPressed {
                            button,
                            x,
                            y,
                            click_count,
                        }
                    }
                    "pointerup" => {
                        pressed.set(None);
                        let _ = canvas.release_pointer_capture(e.pointer_id());
                        MouseEvent::ButtonReleased {
                            button,
                            x,
                            y,
                            click_count: clicks.get().release(e.button()),
                        }
                    }
                    "pointercancel" | "lostpointercapture" => {
                        let Some(button) = pressed.take() else {
                            return;
                        };
                        let mut counted = clicks.get();
                        counted.cancel();
                        clicks.set(counted);
                        MouseEvent::ButtonCancelled { button, x, y }
                    }
                    "pointerleave" => MouseEvent::Exited { x, y },
                    _ => MouseEvent::Moved { x, y },
                };
                events.borrow_mut().push_back(Event::Mouse(event));
                if kind == "pointerdown" && button == MouseButton::Right {
                    if let Some(runner) = runner.upgrade() {
                        tick_now(&runner);
                    }
                }
                finish_tap();
            };
            let callback = Closure::wrap(Box::new(move |e| {
                handle(e);
                wake::wake(&waking);
            }) as Box<dyn FnMut(PointerEvent)>);
            window
                .canvas
                .add_event_listener_with_callback(kind, callback.as_ref().unchecked_ref())?;
            window.listeners.push((kind, callback));
        }
        // Only replace browser context menus when a shared popup actually opened.
        let context_menu_open = window.context_menu_open.clone();
        window.listen("contextmenu", move |event| {
            if context_menu_open.get() {
                event.prevent_default();
            }
        })?;
        // WebKit can dispatch a compatibility mousedown after touch pointerup,
        // even when pointerdown was cancelled. By then focus_at may have focused
        // the editor; the canvas's native mousedown focus would immediately blur
        // it and dismiss the keyboard. Keep Scarlet's resolved focus authoritative
        // without stopping event propagation or browser-owned secondary actions.
        let editor = window.text_input.clone();
        window.listen("mousedown", move |event| {
            if editor.focused()
                && event
                    .dyn_ref::<web_sys::MouseEvent>()
                    .is_some_and(|mouse| mouse.button() == 0)
            {
                event.prevent_default();
            }
        })?;
        let events = window.events.clone();
        let blur_touches = touches.clone();
        let editor = window.text_input.clone();
        window.listen("blur", move |event| {
            if editor.canvas_blur_is_internal(&event) {
                return;
            }
            if let Some(frame) = blur_touches.borrow_mut().cancel_all(event.time_stamp()) {
                events.borrow_mut().push_back(Event::TouchFrame(frame));
            }
        })?;
        for kind in file_drop::EVENTS {
            let (drops, canvas) = (window.file_drops.clone(), window.canvas.clone());
            window.listen(kind, move |event| {
                file_drop::handle(&drops, &canvas, kind, &event)
            })?;
        }
        if let Some(browser) = web_sys::window() {
            for (target, kind, read) in system::watch(&browser) {
                window.listen_lifecycle(target, kind, move |_| read())?;
            }
            for kind in ["dragover", "drop"] {
                window.listen_lifecycle(browser.clone().into(), kind, |event| {
                    file_drop::keep_page(&event)
                })?;
            }
            let attention = window.attention.clone();
            window.listen_lifecycle(browser.clone().into(), "focus", move |_| {
                clear_attention(&attention)
            })?;
            for kind in ["resize", "orientationchange"] {
                let safe_area = window.safe_area.clone();
                window.listen_lifecycle(browser.clone().into(), kind, move |_| {
                    safe_area.invalidate()
                })?;
            }
            if let Some(viewport) = browser.visual_viewport() {
                let safe_area = window.safe_area.clone();
                window
                    .listen_lifecycle(viewport.into(), "resize", move |_| safe_area.invalidate())?;
            }
            if let Some(document) = browser.document() {
                let safe_area = window.safe_area.clone();
                window.listen_lifecycle(document.into(), "fullscreenchange", move |_| {
                    safe_area.invalidate()
                })?;
            }
            for kind in ["blur", "pagehide"] {
                let events = window.events.clone();
                let contacts = touches.clone();
                window.listen_lifecycle(browser.clone().into(), kind, move |event| {
                    // Queue cancellation even while RAF is paused. On resume it
                    // precedes new contacts, so the arena cannot retain a drag.
                    if let Some(frame) = contacts.borrow_mut().cancel_all(event.time_stamp()) {
                        events.borrow_mut().push_back(Event::TouchFrame(frame));
                    }
                })?;
            }
            if let Some(document) = browser.document() {
                let events = window.events.clone();
                let attention = window.attention.clone();
                window.listen_lifecycle(
                    document.clone().into(),
                    "visibilitychange",
                    move |event| {
                        if !document.hidden() {
                            clear_attention(&attention);
                        }
                        if document.hidden() {
                            if let Some(frame) = touches.borrow_mut().cancel_all(event.time_stamp())
                            {
                                events.borrow_mut().push_back(Event::TouchFrame(frame));
                            }
                        }
                    },
                )?;
            }
        }
        window.install_keyboard_and_wheel()?;
        Ok(window)
    }

    fn listen_lifecycle(
        &mut self,
        target: web_sys::EventTarget,
        kind: &'static str,
        callback: impl FnMut(web_sys::Event) + 'static,
    ) -> std::result::Result<(), JsValue> {
        let callback = self.waking(callback);
        target.add_event_listener_with_callback(kind, callback.as_ref().unchecked_ref())?;
        self.lifecycle_listeners.push((target, kind, callback));
        Ok(())
    }

    /// Every listener wakes the page, as each may leave work for the runner.
    fn waking(
        &self,
        mut callback: impl FnMut(web_sys::Event) + 'static,
    ) -> Closure<dyn FnMut(web_sys::Event)> {
        let runner = self.watch.runner.clone();
        Closure::wrap(Box::new(move |event| {
            callback(event);
            wake::wake(&runner);
        }) as Box<dyn FnMut(web_sys::Event)>)
    }

    fn listen(
        &mut self,
        kind: &'static str,
        callback: impl FnMut(web_sys::Event) + 'static,
    ) -> std::result::Result<(), JsValue> {
        let callback = self.waking(callback);
        let options = AddEventListenerOptions::new();
        // Wheel listeners must be non-passive for canvas-local scroll handling.
        options.set_passive(false);
        self.canvas
            .add_event_listener_with_callback_and_add_event_listener_options(
                kind,
                callback.as_ref().unchecked_ref(),
                &options,
            )?;
        self.input_listeners.push((kind, callback));
        Ok(())
    }

    fn install_keyboard_and_wheel(&mut self) -> std::result::Result<(), JsValue> {
        let held_keys: Rc<RefCell<Vec<(String, KeyCode)>>> = Rc::default();
        for kind in ["keydown", "keyup"] {
            let events = self.events.clone();
            let held_keys = held_keys.clone();
            let text_input = self.text_input.clone();
            let menus = self.menus.clone();
            let context_menu_open = self.context_menu_open.clone();
            self.listen(kind, move |event| {
                let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
                    return;
                };
                // Canvas has no editable DOM/IME context. Never synthesize text
                // from an in-progress composition or browser shortcut.
                if key.is_composing() || key.key() == "Dead" || key.key() == "Process" {
                    return;
                }
                let keycode = map_key(&key.key());
                let modifiers = KeyModifiers {
                    shift: key.shift_key(),
                    control: key.ctrl_key(),
                    alt: key.alt_key(),
                    super_key: key.meta_key(),
                };
                let alt_graph = key.get_modifier_state("AltGraph");
                let text_allowed =
                    alt_graph || (!modifiers.control && !modifiers.super_key && !modifiers.alt);
                let down = kind == "keydown";
                let menu_was_open = menus.borrow().is_open() || context_menu_open.get();
                let mut events = events.borrow_mut();
                let mut held = held_keys.borrow_mut();
                if down {
                    if !held.iter().any(|(code, _)| *code == key.code()) {
                        held.push((key.code(), keycode));
                    }
                    events.push_back(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
                    if text_allowed && matches!(keycode, KeyCode::Char(_) | KeyCode::Space) {
                        for c in key.key().chars().filter(|c| !c.is_control()) {
                            events.push_back(Event::Keyboard(KeyEvent::Char { c }));
                        }
                    }
                } else {
                    // Use the pressed logical value if Shift changed while held.
                    let released = held
                        .iter()
                        .position(|(code, _)| *code == key.code())
                        .map(|index| held.remove(index).1)
                        .unwrap_or(keycode);
                    events.push_back(Event::Keyboard(KeyEvent::Released {
                        keycode: released,
                        modifiers,
                    }));
                }
                // Keep browser shortcuts (reload, address bar, find, devtools,
                // zoom, etc.) intact, except for those that a view has as its
                // own. Ordinary canvas navigation belongs to UI.
                let navigation = matches!(
                    keycode,
                    KeyCode::Tab
                        | KeyCode::Enter
                        | KeyCode::Space
                        | KeyCode::Backspace
                        | KeyCode::Delete
                        | KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::Home
                        | KeyCode::End
                        | KeyCode::PageUp
                        | KeyCode::PageDown
                );
                let select_all = modifiers.control
                    && !modifiers.alt
                    && !modifiers.super_key
                    && matches!(keycode, KeyCode::Char('a' | 'A'));
                if (text_allowed && (navigation || matches!(keycode, KeyCode::Char(_))))
                    || select_all
                    || shortcut_is_registered(keycode, modifiers, false)
                {
                    key.prevent_default();
                }
                drop(held);
                drop(events);
                if down && text_allowed {
                    text_input.keyboard_focus(|| {
                        !menu_was_open && !menus.borrow().is_open() && !context_menu_open.get()
                    });
                }
            })?;
        }
        for kind in ["focus", "blur"] {
            let events = self.events.clone();
            let held_keys = held_keys.clone();
            let editor = self.text_input.clone();
            self.listen(kind, move |event| {
                let internal = kind == "blur" && editor.canvas_blur_is_internal(&event);
                let mut events = events.borrow_mut();
                if kind == "blur" {
                    for (_, keycode) in held_keys.borrow_mut().drain(..) {
                        events.push_back(Event::Keyboard(KeyEvent::Released {
                            keycode,
                            modifiers: KeyModifiers::empty(),
                        }));
                    }
                }
                if internal {
                    return;
                }
                events.push_back(Event::Focus(if kind == "focus" {
                    FocusEvent::Gained
                } else {
                    FocusEvent::Lost
                }));
            })?;
        }
        let events = self.events.clone();
        let canvas = self.canvas.clone();
        let mut gestures = wheel::WheelGestures::default();
        self.listen("wheel", move |event| {
            let Some(wheel) = event.dyn_ref::<WheelEvent>() else {
                return;
            };
            // Ctrl-wheel includes trackpad pinch-to-zoom; let the browser own it.
            if wheel.ctrl_key() || wheel.meta_key() {
                return;
            }
            let mode = wheel.delta_mode();
            let unit = match mode {
                // Lines of text. The browsers that count in them have three for a
                // notch by default, which is as far as one goes everywhere else.
                WheelEvent::DOM_DELTA_LINE => [f64::from(WHEEL_LINE / 3.0); 2],
                WheelEvent::DOM_DELTA_PAGE => [
                    canvas.client_width().max(1) as f64,
                    canvas.client_height().max(1) as f64,
                ],
                // DOM pixel deltas already use CSS pixels: do NOT divide by DPR.
                _ => [1.0, 1.0],
            };
            // DOM deltas describe scroll-offset motion (positive = down/right).
            // ScarletUI, like winit, describes content motion: scrolling down
            // moves the content up, so negate both axes exactly once.
            let mut delta = [-wheel.delta_x() * unit[0], -wheel.delta_y() * unit[1]];
            if wheel.shift_key() && delta[0] == 0.0 {
                delta.swap(0, 1);
            }
            // An axis without a finite distance does not move.
            let logical = delta
                .map(|distance| distance as f32)
                .map(|distance| if distance.is_finite() { distance } else { 0.0 });
            wheel.prevent_default();
            if logical == [0.0, 0.0] {
                return;
            }
            let Some((x, y)) = place_in_canvas(&canvas, wheel) else {
                return;
            };
            // The time of the event, as this can be called late.
            let phase = gestures.phase(x, y, wheel.time_stamp());
            let turned = wheel.unchecked_ref::<TurnedWheelEvent>();
            let source = if mode != WheelEvent::DOM_DELTA_PIXEL {
                ScrollSource::Wheel
            } else if gestures.is_notched(
                [wheel.delta_x(), wheel.delta_y()],
                [turned.turned_x(), turned.turned_y()],
            ) {
                ScrollSource::Notches
            } else {
                // Browser wheel events do not reliably identify a trackpad or
                // expose gesture boundaries; do not invent captured gestures.
                ScrollSource::Unknown
            };
            events
                .borrow_mut()
                .push_back(Event::Mouse(MouseEvent::Wheel {
                    delta_x: logical[0],
                    delta_y: logical[1],
                    x,
                    y,
                    phase,
                    source,
                }));
        })?;
        Ok(())
    }
}

#[wasm_bindgen]
extern "C" {
    /// A mouse event whose place has fractions. `web_sys` cuts them off.
    #[wasm_bindgen(extends = web_sys::MouseEvent)]
    type PlacedMouseEvent;

    #[wasm_bindgen(method, getter, structural, js_name = clientX)]
    fn place_x(this: &PlacedMouseEvent) -> f64;

    #[wasm_bindgen(method, getter, structural, js_name = clientY)]
    fn place_y(this: &PlacedMouseEvent) -> f64;

    /// A wheel event with how far the wheel turned, which `web_sys` leaves out. It
    /// is NaN where a browser does not have it.
    #[wasm_bindgen(extends = WheelEvent)]
    type TurnedWheelEvent;

    #[wasm_bindgen(method, getter, structural, js_name = wheelDeltaX)]
    fn turned_x(this: &TurnedWheelEvent) -> f64;

    #[wasm_bindgen(method, getter, structural, js_name = wheelDeltaY)]
    fn turned_y(this: &TurnedWheelEvent) -> f64;
}

/// Where a mouse event is in the canvas, in logical pixels, if it is anywhere.
fn place_in_canvas(canvas: &HtmlCanvasElement, event: &web_sys::MouseEvent) -> Option<(f32, f32)> {
    let event = event.unchecked_ref::<PlacedMouseEvent>();
    let rect = canvas.get_bounding_client_rect();
    let x = (event.place_x() - rect.left()) * canvas.client_width() as f64 / rect.width().max(1.0);
    let y = (event.place_y() - rect.top()) * canvas.client_height() as f64 / rect.height().max(1.0);
    let (x, y) = (x as f32, y as f32);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn map_key(key: &str) -> KeyCode {
    match key {
        "Escape" => KeyCode::Escape,
        "Enter" => KeyCode::Enter,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        " " => KeyCode::Space,
        "ArrowLeft" => KeyCode::Left,
        "ArrowRight" => KeyCode::Right,
        "ArrowUp" => KeyCode::Up,
        "ArrowDown" => KeyCode::Down,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Insert" => KeyCode::Insert,
        "Delete" => KeyCode::Delete,
        _ => {
            if let Some(number) = key
                .strip_prefix('F')
                .and_then(|n| n.parse::<u8>().ok())
                .filter(|n| (1..=24).contains(n))
            {
                KeyCode::F(number)
            } else {
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_control() => KeyCode::Char(c),
                    _ => KeyCode::Unknown,
                }
            }
        }
    }
}

fn clear_attention(marked: &Cell<bool>) {
    if !marked.take() {
        return;
    }
    let document = web_sys::window().and_then(|window| window.document());
    if let Some(document) = document
        && let Some(title) = document.title().strip_prefix(ATTENTION)
    {
        document.set_title(title);
    }
}

impl Drop for WebWindow {
    fn drop(&mut self) {
        clear_attention(&self.attention);
        for (target, kind, listener) in &self.lifecycle_listeners {
            let _ =
                target.remove_event_listener_with_callback(kind, listener.as_ref().unchecked_ref());
        }
        for (kind, listener) in &self.input_listeners {
            let _ = self
                .canvas
                .remove_event_listener_with_callback(kind, listener.as_ref().unchecked_ref());
        }
        if let Some(value) = &self.original_tab_index {
            let _ = self.canvas.set_attribute("tabindex", value);
        } else {
            let _ = self.canvas.remove_attribute("tabindex");
        }
        for (kind, listener) in &self.listeners {
            let _ = self
                .canvas
                .remove_event_listener_with_callback(kind, listener.as_ref().unchecked_ref());
        }
    }
}
impl PlatformWindow for WebWindow {
    fn new(_: &str, _: &str, _: Size) -> Result<Self> {
        Err(Error::WindowCreationFailed)
    }
    fn poll_event(&mut self) -> Option<Event> {
        // Display readiness must not sit behind the bounded input batch. This
        // does not reorder input or synthesize a grant on synchronous ticks.
        if let Some(presentation_time_ns) = self.pacing.take_ready() {
            return Some(Event::FrameReady {
                presentation_time_ns,
            });
        }
        let canvas_size = canvas_size(&self.canvas);
        let scale = scale_milli();
        let changed = canvas_size != self.size || scale != self.scale;
        if changed {
            self.safe_area.invalidate();
        }
        let insets = self.safe_area.insets();
        if insets != self.applied_safe_area {
            self.applied_safe_area = insets;
            self.menus.borrow_mut().set_safe_area_insets(insets);
            self.events
                .borrow_mut()
                .push_front(Event::SafeAreaChanged { insets });
        }
        if changed {
            if scale != self.scale {
                self.watch.watch_scale();
            }
            self.size = canvas_size;
            self.scale = scale;
            update_backing(&self.canvas, canvas_size, scale);
            self.menus.borrow_mut().resize(canvas_size);
        }
        let dirty = self.menus.borrow_mut().take_dirty();
        if changed || dirty {
            let size = self.size();
            return Some(Event::Resize {
                width: size.width as u32,
                height: size.height as u32,
            });
        }
        loop {
            let mut event = self.events.borrow_mut().pop_front()?;
            let (consumed, action) = if let Event::TouchFrame(frame) = &mut event {
                let mut menus = self.menus.borrow_mut();
                let action = self.menu_touch.route(frame, |event| menus.handle(event));
                (frame.changes.is_empty(), action)
            } else {
                self.menus.borrow_mut().handle(&event)
            };
            if let Event::Mouse(mouse) = &event {
                let offset = self.menus.borrow().height();
                if let Some(exit) = self.hover_handoff.route(mouse, consumed, offset) {
                    // Keep the menu's dirty flag intact: the next poll schedules
                    // its full repaint, after the scene has cleared old hover.
                    return Some(Event::Mouse(exit));
                }
            }
            if let Some(menu_item_id) = action {
                return Some(Event::MenuItemActivated {
                    window_id: self.surface_id(),
                    menu_item_id,
                });
            }
            if consumed {
                if self.menus.borrow_mut().take_dirty() {
                    let size = self.size();
                    return Some(Event::Resize {
                        width: size.width as u32,
                        height: size.height as u32,
                    });
                }
                continue;
            }
            let offset = self.menus.borrow().height();
            if let Event::Mouse(ref mut mouse) = event {
                match mouse {
                    MouseEvent::Moved { y, .. }
                    | MouseEvent::Entered { y, .. }
                    | MouseEvent::Exited { y, .. }
                    | MouseEvent::ButtonPressed { y, .. }
                    | MouseEvent::ButtonReleased { y, .. }
                    | MouseEvent::ButtonCancelled { y, .. }
                    | MouseEvent::Wheel { y, .. } => *y -= offset,
                    _ => {}
                }
            }
            if let Event::TouchFrame(ref mut frame) = event {
                for change in &mut frame.changes {
                    change.y -= offset;
                }
            }
            return Some(event);
        }
    }
    fn sync_context_menu(&mut self, open: bool) {
        let was_open = self.context_menu_open.replace(open);
        if open && !was_open {
            self.context_menu_restore_editor = self.text_input.focused();
            self.text_input.focus_canvas();
        }
    }
    fn request_software_keyboard(&mut self) {
        self.text_input.request_keyboard();
    }
    fn sync_text_input(&mut self, state: Option<&scarlet_ui_core::element::TextInputElementState>) {
        self.text_input.sync(state, self.menus.borrow().height());
        if !self.context_menu_open.get() && core::mem::take(&mut self.context_menu_restore_editor) {
            let canvas_focused = self
                .canvas
                .owner_document()
                .and_then(|doc| doc.active_element())
                .is_some_and(|active| active == self.canvas.clone().into());
            if canvas_focused && !self.menus.borrow().is_open() {
                self.text_input.keyboard_focus(|| true);
            }
        }
    }
    fn wait_for_event(&mut self, _: std::time::Duration) {}
    fn waker(&self) -> Option<scarlet_ui_core::ApplicationWaker> {
        wake::waker(&self.watch.runner)
    }
    /// What came up after the runner asked for events, such as by a change of
    /// the DOM focus or a new menu bar.
    fn has_pending_work(&self) -> bool {
        !self.events.borrow().is_empty()
            || !self.file_drops.borrow().is_empty()
            || self.menus.borrow().is_dirty()
            || self.safe_area.is_pending()
    }
    fn frame_callbacks_supported(&self) -> bool {
        true
    }
    fn request_frame(&mut self) -> Result<()> {
        self.pacing.request();
        Ok(())
    }
    fn output_scale_milli(&self) -> u32 {
        self.scale
    }
    fn renderer_backend(&self) -> RendererBackendKind {
        RendererBackendKind::Sgfx
    }
    fn take_paint_backend(&mut self) -> Result<Option<Box<dyn PaintBackend>>> {
        Ok(self.paint.take())
    }
    fn present(&mut self, _: &Buffer) {
        unreachable!("Web platform requires SGFX paint backend")
    }
    fn set_title(&mut self, title: &str) {
        if let Some(doc) = self.canvas.owner_document() {
            // Keep the mark until the page is looked at.
            if self.attention.get() {
                doc.set_title(&format!("{ATTENTION}{title}"));
            } else {
                doc.set_title(title);
            }
        }
    }
    fn request_attention(&mut self) -> bool {
        let Some(document) = self.canvas.owner_document() else {
            return false;
        };
        if !document.has_focus().unwrap_or(false) && !self.attention.replace(true) {
            document.set_title(&format!("{ATTENTION}{}", document.title()));
        }
        true
    }
    fn poll_file_drag(&mut self) -> Option<scarlet_ui_core::file_drop::FileDrag> {
        use scarlet_ui_core::file_drop::FileDrag;
        let mut drag = self.file_drops.borrow_mut().pop_front()?;
        if let FileDrag::Moved { at, .. } | FileDrag::Dropped { at, .. } = &mut drag {
            at.y -= self.menus.borrow().height();
        }
        Some(drag)
    }
    fn size(&self) -> Size {
        self.menus.borrow().content_size(self.size)
    }
    fn safe_area_insets(&self) -> EdgeInsets {
        self.safe_area.insets()
    }
    fn resize(&mut self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        self.events.borrow_mut().push_back(Event::Quit);
        Ok(())
    }
    fn minimize(&mut self) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn maximize(&mut self) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn set_fullscreen(&mut self, _: bool) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn restore(&mut self) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn request_move(&mut self) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn create_popup(&mut self, _: Point, _: Size) -> Result<u32> {
        Err(Error::WindowCreationFailed)
    }
    fn destroy_popup(&mut self, _: u32) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn set_workarea(&mut self, _: i32, _: i32, _: u32, _: u32) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn create_window_with_type(&mut self, _: &str, _: &str, _: Size, _: u32) -> Result<Self> {
        Err(Error::WindowCreationFailed)
    }
    fn move_window(&mut self, _: i32, _: i32) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn set_window_type(&mut self, _: u32, _: u32) -> Result<()> {
        Err(Error::EventDispatchError)
    }
    fn get_screen_size(&mut self) -> Result<(u32, u32)> {
        Ok((self.size.width as u32, self.size.height as u32))
    }
    fn surface_id(&self) -> u32 {
        1
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn set_resizable(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
    fn set_opaque(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
    fn set_palette(&mut self, palette: &scarlet_ui_core::color::ColorPalette) {
        self.menus.borrow_mut().set_palette(palette);
        // Lets the page color what it shows around the canvas.
        let scheme = match palette.scheme() {
            scarlet_ui_core::color::ColorScheme::Light => "light",
            scarlet_ui_core::color::ColorScheme::Dark => "dark",
        };
        let _ = self.canvas.set_attribute("data-color-scheme", scheme);
    }
    fn set_menu_model(&mut self, model: &scarlet_ui_core::menu_model::MenuBarModel) -> Result<()> {
        self.menus.borrow_mut().set_model(model);
        Ok(())
    }
    fn wants_menu_model_updates(&self) -> bool {
        true
    }
    fn set_menu_titles(&mut self, titles: &str) -> Result<()> {
        if titles.is_empty() {
            Ok(())
        } else {
            Err(Error::EventDispatchError)
        }
    }
}
