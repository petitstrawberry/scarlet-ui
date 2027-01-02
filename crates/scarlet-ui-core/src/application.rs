//! Application entry point and multi-window runner for ScarletUI applications.

use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::marker::PhantomData;
use core::time::Duration;

use crate::clock::Instant;
use crate::color::ColorPalette;
use crate::command::{self, ApplicationCommand};
use crate::element::{Element, ElementId, LayoutConstraints, UpdateResult, WindowSizeLimits};
use crate::error::{Error, RenderFailure, RenderFailureKind, Result};
use crate::event::{Event, MouseEvent, ScrollSource, WheelPhase};
use crate::geometry::{Point, Rect, Size};
use crate::input_environment::{
    InputEnvironment, current_input_environment, install_input_environment,
};
use crate::menu_model;
use crate::pipeline::{MountContext, PipelineId, RenderingPipeline};
use crate::platform::{PlatformBackend, PlatformWindow, WindowCreateRequest};
use crate::renderer::PresentedFrame;
use crate::scene::{
    Scene, SceneBuilder, SceneWindowKey, WindowContext, WindowDeclaration, WindowId,
};
use crate::state::{InvalidationKind, Listenable, StateId, SubscriptionId};
use crate::view::View;

const MAX_EVENTS_PER_WINDOW_PER_TICK: usize = 64;
const PRESENT_INTERVAL: Duration = Duration::from_micros(16_667);
/// Cycle period while nothing happens but something may still need polling.
const IDLE_TICK: Duration = Duration::from_millis(16);
/// Longest wait of a runner that is woken for everything it has to do.
const PARKED_WAIT: Duration = Duration::from_secs(30);
/// Shortest wait for a timer. One that is due already was started this cycle,
/// and events come first.
const MIN_TIMER_WAIT: Duration = Duration::from_millis(1);

fn wheel_log_env_enabled() -> bool {
    std::env::var("SCARLET_UI_WHEEL_LOG")
        .is_ok_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
}

fn app_wheel_coalesce_env_enabled() -> bool {
    let value = std::env::var("SCARLET_UI_APP_WHEEL_COALESCE").ok();
    app_wheel_coalesce_setting(value.as_deref())
}

fn app_wheel_coalesce_setting(value: Option<&str>) -> bool {
    value.is_none_or(env_flag_enabled)
}

fn env_flag_enabled(value: &str) -> bool {
    matches!(value, "1" | "true" | "TRUE" | "yes" | "YES" | "on" | "ON")
}

/// The states that an application depends on.
///
/// The windows of the application are described again when one of them changes.
/// `#[derive(ApplicationState)]` of the prelude lists every `State`,
/// `Binding` and `FocusState` field. Write it by hand where the states are
/// elsewhere:
///
/// ```rust
/// use scarlet_ui_core::ApplicationState;
/// use scarlet_ui_core::prelude::*;
/// use scarlet_ui_core::state::Listenable;
///
/// #[derive(Clone)]
/// struct Document {
///     title: State<String>,
/// }
///
/// #[derive(Clone)]
/// struct Editor {
///     document: Document,
/// }
///
/// impl ApplicationState for Editor {
///     fn states(&self) -> Vec<&dyn Listenable> {
///         vec![&self.document.title]
///     }
/// }
///
/// impl Application for Editor {
///     fn scenes(&self) -> impl Scene {
///         let title = self.document.title.get();
///         WindowGroup::new("main", Window::new(title, Text::new("Hello")))
///     }
/// }
/// ```
///
/// A [`View`] has it already, with its [`listenables`](View::listenables).
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not say which states it depends on",
    label = "needs `ApplicationState`",
    note = "add `#[derive(ApplicationState)]`, which is in `scarlet_ui::prelude`"
)]
pub trait ApplicationState {
    /// The states whose changes describe the windows again.
    fn states(&self) -> Vec<&dyn Listenable>;
}

impl<V: View> ApplicationState for V {
    fn states(&self) -> Vec<&dyn Listenable> {
        self.listenables()
    }
}

/// Application trait - main entry point for ScarletUI apps.
///
/// Applications declare top-level windows via `scenes()`. An application is not
/// a [`View`]: what its windows show is.
pub trait Application: ApplicationState + Clone + 'static {
    /// Native gamepad input not consumed by a focused element.
    fn on_gamepad(&mut self, _ctx: &WindowContext, _event: crate::event::GamepadEvent) {}
    /// Returns the scene graph of top-level application windows.
    ///
    /// # Arguments
    ///
    /// * `self` - Application snapshot; shared `State` survives cloned snapshots.
    ///
    /// # Returns
    ///
    /// Declarations with unique scene keys. Only the first launch-eligible
    /// declaration is opened automatically; further instances use window commands.
    fn scenes(&self) -> impl Scene;

    /// Construct the current view for one open scene.
    ///
    /// The runner calls this on reactive root rebuilds. Override it to build
    /// only the requested window when constructing all of `scenes()` is costly.
    /// Read current shared state on each call; caching a declaration here would
    /// prevent reactive updates. The returned view must describe the same window
    /// as the corresponding declaration in `scenes()`, including its metadata.
    ///
    /// `scenes()` remains the source of declaration keys, launch policy, and
    /// validation when opening windows. Return `None` if this key no longer has
    /// a view; this removes its content without closing the platform window.
    /// The default resolves the key from fresh declarations for compatibility.
    fn scene_view(&self, key: &SceneWindowKey) -> Option<Box<dyn View>> {
        resolve_scene_view(self, key)
    }

    /// Select the application states that rebuild one scene's root.
    ///
    /// Return `None` to observe every application state, as usual. An explicit
    /// list avoids repainting unrelated windows when, for example, a clock in
    /// a separate status window changes. Descendant views retain their own
    /// subscriptions. The chosen list must stay stable while the scene is open.
    ///
    /// # Arguments
    ///
    /// * `_scene_key` - Declaration key of the window being mounted.
    ///
    /// # Returns
    ///
    /// An optional stable subset of application state dependencies.
    fn scene_listenables(&self, _scene_key: &SceneWindowKey) -> Option<Vec<&dyn Listenable>> {
        None
    }

    /// Return the process-live input environment used by built-in views.
    ///
    /// # Returns
    ///
    /// The most recently installed platform snapshot.
    fn input_environment(&self) -> InputEnvironment {
        current_input_environment()
    }

    /// Handle a runtime input-environment transition.
    ///
    /// The new snapshot is installed before this hook runs and before open
    /// pipelines are rebuilt, relaid out, and repainted.
    ///
    /// # Arguments
    ///
    /// * `_environment` - Newly installed platform snapshot
    fn on_input_environment_changed(&mut self, _environment: InputEnvironment) {}

    /// The settings of the operating system or browser changed, or became known.
    ///
    /// Open windows are described again after this, so an application that
    /// only reads [`SystemPreferences::current`](crate::SystemPreferences::current)
    /// for its content does not need it.
    ///
    /// # Arguments
    ///
    /// * `_preferences` - All that is known now
    fn on_system_preferences_changed(&mut self, _preferences: &crate::SystemPreferences) {}

    /// Handle focus change event from window server.
    fn on_focus_changed(&mut self, _window_id: u32, _app_name: &str, _menu_titles: &str) {}

    /// Handle active application change event from window server.
    fn on_active_app_changed(&mut self, _window_id: u32, _app_name: &str, _menu_titles: &str) {}

    /// Handle focus metadata, including the live document/window title.
    ///
    /// The application name remains separate from the title. The default keeps
    /// existing applications' `on_focus_changed` callbacks working unchanged.
    fn on_focus_changed_with_title(
        &mut self,
        window_id: u32,
        app_name: &str,
        _title: &str,
        menu_titles: &str,
    ) {
        self.on_focus_changed(window_id, app_name, menu_titles);
    }

    /// Handle active-window metadata, also sent when its title or menus change.
    ///
    /// The default forwards to the original active-application callback.
    fn on_active_app_changed_with_title(
        &mut self,
        window_id: u32,
        app_name: &str,
        _title: &str,
        menu_titles: &str,
    ) {
        self.on_active_app_changed(window_id, app_name, menu_titles);
    }

    /// Configure a created platform window before its first presentation.
    ///
    /// This also runs for windows opened by commands after the main loop starts.
    ///
    /// # Arguments
    ///
    /// * `_ctx` - Newly assigned runtime window identity.
    /// * `_window` - Created platform window after size/paint-backend negotiation.
    ///
    /// # Returns
    ///
    /// Nothing. The default leaves the platform window unchanged.
    fn on_window_created(&mut self, _ctx: &WindowContext, _window: &mut dyn PlatformWindow) {}

    /// Handle a user request to close a window.
    ///
    /// Return `true` to allow the runner to close the window, or `false` to
    /// keep it open. Programmatic dismissal through [`crate::dismiss_window`]
    /// does not invoke this hook.
    ///
    /// # Arguments
    ///
    /// * `_ctx` - Runtime instance receiving the close request.
    ///
    /// # Returns
    ///
    /// Whether to close this instance; the default allows closing.
    fn on_window_close_requested(&mut self, _ctx: &WindowContext) -> bool {
        true
    }

    /// Synchronize application-managed window state. A size change made here
    /// is applied to the rendering pipeline before the next presentation.
    ///
    /// The runner calls this for each window in every cycle, and sleeps while
    /// there is nothing to do. A [`State`](crate::State) change starts a cycle.
    /// Call [`wake_application`](crate::wake_application) after changing
    /// anything else that this hook reads.
    fn on_window_sync(&mut self, _ctx: &WindowContext, _window: &mut dyn PlatformWindow) {}

    /// Handle a platform fullscreen state change.
    fn on_window_fullscreen_changed(&mut self, _ctx: &WindowContext, _fullscreen: bool) {}

    /// Handle a compositor presentation-suspension transition.
    ///
    /// Suspended windows retain their latest scene state, but the runner does
    /// not render new frames until the compositor presents them again.
    ///
    /// # Arguments
    ///
    /// * `_ctx` - Context for the window whose presentation state changed
    /// * `_suspended` - `true` while the compositor is withholding presentation
    fn on_window_suspended_changed(&mut self, _ctx: &WindowContext, _suspended: bool) {}

    /// Handle a platform pointer-lock state change.
    ///
    /// This reports the state confirmed by the backend, including forced
    /// release after focus loss or an OS revocation.
    ///
    /// # Arguments
    ///
    /// * `_ctx` - Context for the window whose state changed
    /// * `_locked` - Pointer-lock state confirmed by the platform
    fn on_window_pointer_lock_changed(&mut self, _ctx: &WindowContext, _locked: bool) {}

    /// Handle committed text from an input method.
    fn on_text_input_commit(
        &mut self,
        _ctx: &WindowContext,
        _context_id: u32,
        _serial: u32,
        _text: &str,
    ) {
    }

    /// Blur an application-managed editor after an explicit keyboard close.
    fn on_text_input_dismissed(&mut self, _ctx: &WindowContext, _context_id: u32, _serial: u32) {}

    /// Handle preedit text from an input method.
    fn on_text_input_preedit(
        &mut self,
        _ctx: &WindowContext,
        _context_id: u32,
        _serial: u32,
        _cursor_byte: u32,
        _anchor_byte: u32,
        _text: &str,
        _spans: &[u8],
    ) {
    }

    /// Handle a request to delete text around the cursor from an input method.
    fn on_text_input_delete_surrounding_text(
        &mut self,
        _ctx: &WindowContext,
        _context_id: u32,
        _serial: u32,
        _before_bytes: u32,
        _after_bytes: u32,
    ) {
    }

    /// Handle window resize event.
    fn on_window_resize(&mut self, _ctx: &WindowContext, _width: u32, _height: u32) {}

    /// The platform's reserved edges changed independently of surface size.
    fn on_window_safe_area_changed(
        &mut self,
        _ctx: &WindowContext,
        _insets: crate::geometry::EdgeInsets,
    ) {
    }

    /// Handle display size change event.
    fn on_screen_size_changed(&mut self, _width: u32, _height: u32) -> Option<Size> {
        None
    }

    /// Register all State instances used by this Application.
    fn register_states(&self) -> Vec<StateId> {
        Vec::new()
    }

    /// Initialize the application.
    fn init(&mut self) {}

    /// Receive a handle that ends the runner's wait from any thread.
    ///
    /// Called on the main thread when the runner starts waiting on a platform
    /// window or, while it has no window, on the backend, and again if that
    /// window is replaced. An application that hands its results to
    /// [`run_on_ui_thread`](crate::run_on_ui_thread) does not need it.
    ///
    /// # Arguments
    ///
    /// * `_waker` - Replaces any handle passed before. It may outlive its
    ///   window, in which case waking has no effect.
    fn on_waker_changed(&mut self, _waker: ApplicationWaker) {}

    /// A standard text widget clipboard operation failed. No destructive edit
    /// has been applied. Override to display an application-specific message.
    fn on_clipboard_error(
        &mut self,
        _ctx: &WindowContext,
        _error: crate::clipboard::ClipboardError,
    ) {
    }

    /// Observe a frame accepted by its renderer/platform presentation path.
    ///
    /// This is called only when a CPU or external paint backend actually
    /// submitted a frame for the window. Content that changes every frame can
    /// set its next [`State`](crate::State) value here.
    ///
    /// It is not a scanout timestamp, a GPU completion receipt, or permission
    /// to reuse an externally leased buffer. Discarded frames never reach it.
    ///
    /// # Arguments
    ///
    /// * `_ctx` - Window whose complete frame was submitted for presentation.
    ///
    /// # Returns
    ///
    /// Nothing. The default does not perform any work.
    fn on_frame_presented(&mut self, _ctx: &WindowContext) {}

    /// Observe a frame that was not presented, without treating it as success.
    ///
    /// # Arguments
    ///
    /// * `_ctx` - Window whose frame failed; its previous display is retained for
    ///   recoverable failures.
    /// * `failure` - Recovery classification and renderer diagnostic. Busy retries
    ///   on a later event-loop tick. Rejected frames wait for scene invalidation;
    ///   this hook can change application state (for example, reduce scene load).
    ///   RecoveryRequired ends the runner with the error after this notification.
    ///
    /// # Returns
    ///
    /// Nothing. This is not a GPU completion or permission to replay commands.
    /// The default logs non-transient failures and never calls on_frame_presented.
    /// It logs the first of several rejections in a row, so that an animated scene
    /// does not repeat the message with each frame.
    fn on_render_error(&mut self, _ctx: &WindowContext, failure: &RenderFailure) {
        if failure.kind != RenderFailureKind::Busy
            && !REPEATED_REJECTION.load(core::sync::atomic::Ordering::Relaxed)
        {
            crate::logln!("[ScarletUI] {failure}");
        }
    }

    /// Exit when all windows are closed.
    fn exit_when_all_windows_closed(&self) -> bool {
        true
    }

    /// Enable or disable debug logging for this application.
    fn debug_logging(&self) -> bool {
        false
    }

    /// Notify the application that its last window has been closed and the
    /// runner is about to shut down.
    fn on_shutdown(&mut self) {}
}

/// Backend-independent application runner.
pub struct ApplicationRunner {
    backend: Box<dyn PlatformBackend>,
}

impl ApplicationRunner {
    /// Create a runner backed by the supplied platform backend.
    ///
    /// # Arguments
    ///
    /// * `backend` - Platform backend used to create and drive windows
    ///
    /// # Returns
    ///
    /// A backend-independent application runner.
    pub fn new(backend: Box<dyn PlatformBackend>) -> Self {
        Self { backend }
    }

    /// Run an application using this runner's platform backend.
    ///
    /// # Arguments
    ///
    /// * `app` - Application instance to run
    ///
    /// # Returns
    ///
    /// `Ok(())` when the application exits normally.
    pub fn run<A: Application>(&mut self, app: &mut A) -> Result<()> {
        let _dialog_guard = crate::file_dialog::RunnerDialogGuard;
        crate::debug::set_enabled(app.debug_logging());
        crate::debug::set_wheel_log_enabled(wheel_log_env_enabled());
        crate::platform::install_platform_window_defaults(self.backend.window_defaults());
        install_input_environment(self.backend.initial_input_environment());
        app.init();

        let declarations = collect_scene_declarations(app)?;
        let declarations = declarations
            .into_iter()
            .find(|declaration| declaration.opens_at_launch)
            .into_iter()
            .collect();
        // Creating a window can tell the platform more.
        let preferences = crate::system_preferences::generation();
        let mut slots = self.create_slots(app, declarations)?;

        if slots.is_empty() && app.exit_when_all_windows_closed() {
            app.on_shutdown();
            return Ok(());
        }

        let mut state = RunnerLoopState::new();
        state.applied_preferences = preferences;
        let driven = self.backend.run_event_loop(&mut |backend| {
            let delay = Self::run_cycle(backend, app, &mut slots, &mut state)?;
            Ok(delay.map(|delay| state.rest().unwrap_or(delay)))
        })?;
        if driven {
            return Ok(());
        }
        self.run_loop(app, &mut slots, state)
    }

    /// Own an application and prepare a non-blocking tick callback.
    ///
    /// Event-driven platforms call it once per frame and stop on `None` or error.
    /// A window with a [`waker`](PlatformWindow::waker) lets them rest instead:
    /// the callback returns how long nothing is due unless that waker is called
    /// or the platform has an event. That is `Duration::MAX` if nothing is, and
    /// zero while something waits for the next frame.
    /// Initialization and scene subscriptions match [`Self::run`], but this path
    /// never enters the backend's blocking event loop. The callback owns the
    /// application, windows, and dialog cleanup guard until it is dropped.
    /// Calls after termination return `None` without invoking application hooks.
    pub fn into_tick<A: Application>(
        mut self,
        mut app: A,
    ) -> Result<impl FnMut() -> Result<Option<Duration>> + 'static> {
        let guard = crate::file_dialog::RunnerDialogGuard;
        crate::debug::set_enabled(app.debug_logging());
        crate::debug::set_wheel_log_enabled(wheel_log_env_enabled());
        crate::platform::install_platform_window_defaults(self.backend.window_defaults());
        install_input_environment(self.backend.initial_input_environment());
        app.init();
        let declarations = collect_scene_declarations(&app)?
            .into_iter()
            .find(|declaration| declaration.opens_at_launch)
            .into_iter()
            .collect();
        // Creating a window can tell the platform more.
        let preferences = crate::system_preferences::generation();
        let mut slots = self.create_slots(&mut app, declarations)?;
        let mut state = RunnerLoopState::new();
        state.applied_preferences = preferences;
        let mut finished = false;
        Ok(move || {
            let _ = &guard;
            if finished {
                return Ok(None);
            }
            let result = Self::run_cycle(self.backend.as_mut(), &mut app, &mut slots, &mut state);
            finished = !matches!(result, Ok(Some(_)));
            let Some(rest) = state.rest() else {
                return result;
            };
            if slots.iter().any(WindowSlot::wants_frame) {
                return Ok(Some(Duration::ZERO));
            }
            Ok(Some(rest))
        })
    }

    fn create_slots<A: Application>(
        &mut self,
        app: &mut A,
        declarations: Vec<WindowDeclaration>,
    ) -> Result<Vec<WindowSlot<A>>> {
        let mut slots = Vec::new();

        for (index, declaration) in declarations.into_iter().enumerate() {
            slots.push(self.create_slot(app, declaration, index == 0)?);
        }

        Ok(slots)
    }

    fn create_slot<A: Application>(
        &mut self,
        app: &mut A,
        declaration: WindowDeclaration,
        is_primary: bool,
    ) -> Result<WindowSlot<A>> {
        Self::create_slot_with_backend(self.backend.as_mut(), app, declaration, is_primary)
    }

    fn create_slot_with_backend<A: Application>(
        backend: &mut dyn PlatformBackend,
        app: &mut A,
        declaration: WindowDeclaration,
        is_primary: bool,
    ) -> Result<WindowSlot<A>> {
        let window_id = WindowId::generate();
        let pipeline_id = PipelineId::generate();
        let mut pipeline = RenderingPipeline::with_pipeline_id(pipeline_id);

        let root = Box::new(SceneWindowRootElement::new(
            app.clone(),
            declaration.key.clone(),
            pipeline_id,
            declaration.view,
        ));
        pipeline.set_root(root);

        let window_info = pipeline.layout_initial();
        let limits = pipeline
            .element_tree()
            .root()
            .and_then(find_window_size_limits)
            .unwrap_or_default();
        let mut request = WindowCreateRequest::from_window(&window_info);
        request.size_limits = limits;
        let has_menu = !request.menu_titles.is_empty();

        let remembered = pipeline
            .element_tree()
            .root()
            .and_then(find_remembered_frame);
        let mut window = match remembered {
            Some(key) => backend.create_remembered_window(request, &key)?,
            None => backend.create_window(request)?,
        };
        sync_output_scale(&mut pipeline, window.as_ref());
        pipeline.set_safe_area_insets(window.safe_area_insets());
        let negotiated_size = window.size();
        if negotiated_size != window_info.size {
            pipeline.resize(negotiated_size);
        }
        if let Some(paint_backend) = window.take_paint_backend()? {
            pipeline.set_paint_backend(paint_backend);
        }

        let mut menu_sync = WindowMenuSync {
            published_json: (!has_menu).then(String::new),
            ..WindowMenuSync::default()
        };
        menu_sync.show_palette(window.as_mut(), &window_info.palette);
        menu_sync.refresh(window.as_mut(), window_info.menu_bar.as_ref());

        if !limits.resizable {
            let _ = window.set_resizable(false);
        }

        let context = WindowContext {
            window_id,
            scene_key: declaration.key,
            pipeline_id,
            platform_window_id: window.platform_window_id(),
            is_primary,
        };

        pipeline.set_text_clipboard(window.text_clipboard().ok());
        app.on_window_created(&context, window.as_mut());
        sync_text_input(window.as_mut(), &mut pipeline);
        let frame_pacing_enabled =
            window.frame_callbacks_supported() && window.request_frame().is_ok();

        Ok(WindowSlot {
            context,
            pipeline,
            window,
            menu_sync,
            file_dialog: None,
            presented_this_cycle: false,
            frame_pacing_enabled,
            frame_ready: !frame_pacing_enabled,
            frame_request_outstanding: frame_pacing_enabled,
            suspended: false,
            retry_render: false,
            rejected: false,
            accessibility_stale: true,
            animation_tick: Instant::now(),
            visual_animation_tick: Instant::now(),
            _app: PhantomData,
        })
    }

    fn run_loop<A: Application>(
        &mut self,
        app: &mut A,
        slots: &mut Vec<WindowSlot<A>>,
        mut state: RunnerLoopState,
    ) -> Result<()> {
        while let Some(delay) = Self::run_cycle(self.backend.as_mut(), app, slots, &mut state)? {
            if !delay.is_zero() {
                wait_for_next_event(slots, delay);
            }
        }
        Ok(())
    }

    fn run_cycle<A: Application>(
        backend: &mut dyn PlatformBackend,
        app: &mut A,
        slots: &mut Vec<WindowSlot<A>>,
        state: &mut RunnerLoopState,
    ) -> Result<Option<Duration>> {
        let cycle_started = Instant::now();
        let mut any_event = false;
        let mut only_grants = true;
        let mut any_presented = false;
        let mut application_paced_present = false;
        let mut close_ids = Vec::new();
        let was_parked = state.parked.take().is_some();

        for slot in slots.iter_mut() {
            slot.presented_this_cycle = false;
            if was_parked && (slot.suspended || !slot.pipeline.has_interaction_animation()) {
                // Motion started by this cycle's events begins now. The long
                // wait for them is not part of it.
                slot.animation_tick = cycle_started;
            }
            if was_parked && !slot.pipeline.has_visual_animation() {
                slot.visual_animation_tick = cycle_started;
            }
            let mut pending_mouse_motion = None;
            let mut slot_closing = false;
            for _ in 0..MAX_EVENTS_PER_WINDOW_PER_TICK {
                let Some(event) = slot.window.poll_event() else {
                    break;
                };
                any_event = true;
                only_grants &= matches!(event, Event::FrameReady { .. });
                let Some(event) = coalesce_trackpad_moved_for_batch(
                    &mut pending_mouse_motion,
                    event,
                    state.app_wheel_coalesce_enabled,
                ) else {
                    continue;
                };
                let Some(event) =
                    coalesce_relative_motion_for_batch(&mut pending_mouse_motion, event)
                else {
                    continue;
                };
                if let Some(pending) = pending_mouse_motion.take() {
                    if handle_window_event(app, slot, pending, &mut close_ids)? {
                        slot_closing = true;
                        break;
                    }
                }
                if handle_window_event(app, slot, event, &mut close_ids)? {
                    slot_closing = true;
                    break;
                }
            }
            if !slot_closing && let Some(pending) = pending_mouse_motion.take() {
                slot_closing = handle_window_event(app, slot, pending, &mut close_ids)?;
            }
            while !slot_closing && let Some(drag) = slot.window.poll_file_drag() {
                any_event = true;
                only_grants = false;
                slot.pipeline.handle_file_drag(drag);
                slot_closing = handle_emitted_window_events(app, slot, &mut close_ids)?;
                sync_after_event(slot)?;
            }
            while !slot_closing && let Some(request) = slot.window.poll_accessibility_action() {
                any_event = true;
                only_grants = false;
                slot.pipeline.perform_accessibility_action(&request);
                slot.accessibility_stale = true;
                slot_closing = handle_emitted_window_events(app, slot, &mut close_ids)?;
                sync_after_event(slot)?;
            }
        }

        let events_us = state
            .timing_enabled
            .then(|| cycle_started.elapsed().as_micros());
        let current_environment = current_input_environment();
        if current_environment != state.applied_environment {
            for slot in slots.iter_mut() {
                slot.pipeline.invalidate_input_environment();
            }
            state.applied_environment = current_environment;
        }
        let preferences = crate::system_preferences::generation();
        if core::mem::replace(&mut state.applied_preferences, preferences) != preferences {
            app.on_system_preferences_changed(&crate::SystemPreferences::current());
            for slot in slots.iter_mut() {
                slot.pipeline.invalidate_descriptions();
            }
        }

        remove_closed_slots(slots, &close_ids);
        handle_file_dialog_requests(slots);
        if slots.is_empty() && app.exit_when_all_windows_closed() {
            app.on_shutdown();
            return Ok(None);
        }

        if let Some(slot) = slots.first()
            && state.waker_window != Some(slot.context.window_id)
        {
            state.waker_window = Some(slot.context.window_id);
            state.waker = slot.window.waker();
            if let Some(waker) = state.waker.clone() {
                app.on_waker_changed(ApplicationWaker::new(move || {
                    crate::activity::wake_application();
                    waker.wake();
                }));
            }
        }

        if slots.is_empty()
            && !state.backend_waker_told
            && let Some(waker) = backend.waker()
        {
            state.backend_waker_told = true;
            app.on_waker_changed(ApplicationWaker::new(move || {
                crate::activity::wake_application();
                waker.wake();
            }));
        }

        poll_file_dialogs(slots);
        crate::schedule::run_due();
        handle_file_dialog_requests(slots);
        Self::handle_application_commands_with_backend(backend, app, slots)?;
        for key in command::take_attention_requests() {
            for slot in slots
                .iter_mut()
                .filter(|slot| slot.context.scene_key == key)
            {
                slot.window.request_attention();
            }
        }
        for (notification, receipt) in crate::notification::take_requests() {
            backend.show_notification(notification, receipt);
        }
        if slots.is_empty() && app.exit_when_all_windows_closed() {
            app.on_shutdown();
            return Ok(None);
        }

        let idle_us = state.timing_enabled.then(|| {
            cycle_started
                .elapsed()
                .as_micros()
                .saturating_sub(events_us.unwrap_or_default())
        });
        for slot in slots.iter_mut() {
            sync_application_window(app, slot);
            slot.pipeline.poll_text_clipboard();
            if let Some(error) = slot.pipeline.take_text_clipboard_error() {
                app.on_clipboard_error(&slot.context, error);
                crate::activity::wake_application();
            }
            // Publish input changes before rendering; present_window refreshes
            // any caret/clip changes caused by the subsequent layout.
            sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
            let elapsed = slot.animation_tick.elapsed();
            slot.animation_tick = Instant::now();
            if !slot.suspended && slot.pipeline.has_active_animation() {
                // Interaction deadlines (including held-button repeats) are
                // independent of the platform's next display opportunity.
                slot.pipeline.advance_interaction_animations(elapsed);
            }
            let frame_granted = !slot.frame_pacing_enabled || slot.frame_ready;
            if !slot.pipeline.has_visual_animation() || slot.suspended {
                slot.visual_animation_tick = Instant::now();
            } else if frame_granted
                && !slot.presented_this_cycle
                && (slot.frame_pacing_enabled
                    || slot.visual_animation_tick.elapsed() >= Duration::from_millis(16))
            {
                let elapsed = slot.visual_animation_tick.elapsed();
                slot.visual_animation_tick = Instant::now();
                slot.pipeline.advance_visual_animations(elapsed);
            }
            if (slot.pipeline.has_dirty() || slot.retry_render)
                && !slot.presented_this_cycle
                && !slot.suspended
                && frame_granted
            {
                let presentation = present_window(app, slot)?;
                // present_window already synchronized the final layout state.
                match presentation {
                    Presentation::Cpu => {
                        slot.presented_this_cycle = true;
                        any_presented = true;
                        request_next_frame(slot);
                        application_paced_present |= !slot.frame_pacing_enabled;
                        app.on_frame_presented(&slot.context);
                    }
                    Presentation::External => {
                        slot.presented_this_cycle = true;
                        any_presented = true;
                        request_next_frame(slot);
                        app.on_frame_presented(&slot.context);
                    }
                    Presentation::Idle => {
                        if slot.pipeline.has_visual_animation() && slot.frame_ready {
                            request_next_frame(slot);
                        }
                    }
                }
            } else {
                // A failed metadata update must not depend on another frame,
                // animation, or input event to get a retry.
                slot.menu_sync.publish(slot.window.as_mut());
            }
            sync_accessibility(slot);
            // Quantized properties can produce no damage on an intermediate
            // sample. Consume/rearm the grant so an active track cannot stall.
            if frame_granted
                && !slot.presented_this_cycle
                && !slot.suspended
                && slot.pipeline.has_visual_animation()
                && slot.frame_ready
            {
                request_next_frame(slot);
            }
        }

        if state.timing_enabled && (any_event || any_presented) {
            crate::logln!(
                "[ScrollCycle] events_us={} idle_us={} cycle_us={} presented={any_presented}",
                events_us.unwrap_or_default(),
                idle_us.unwrap_or_default(),
                cycle_started.elapsed().as_micros()
            );
        }
        // A change since the last cycle ended gets one more cycle on the normal
        // tick. It may have come after this cycle read the data, and a steady
        // stream of changes must not run the loop faster than the tick.
        let generation = crate::activity::generation();
        let changed = core::mem::replace(&mut state.activity, generation) != generation;
        // A frame that was granted and not needed is no reason to look again.
        if only_grants
            && !any_presented
            && !changed
            && !slots.iter().any(WindowSlot::has_pending_work)
        {
            state.parked = state
                .waker_for(slots)
                .or_else(|| backend.waker())
                .and_then(|waker| crate::activity::park(waker, generation));
        }
        let delay = if state.parked.is_some() {
            state.spin_without_present = 0;
            PARKED_WAIT
        } else if !any_event && !any_presented {
            state.spin_without_present = 0;
            IDLE_TICK
        } else if application_paced_present {
            state.spin_without_present = 0;
            PRESENT_INTERVAL.saturating_sub(cycle_started.elapsed())
        } else if any_presented {
            // External presentation owns GPU/compositor backpressure.
            state.spin_without_present = 0;
            Duration::ZERO
        } else {
            state.spin_without_present = state.spin_without_present.saturating_add(1);
            let backoff_ms = if state.spin_without_present <= 3 {
                1u64
            } else {
                (1u64 << (state.spin_without_present - 4).min(4)).min(16)
            };
            Duration::from_millis(backoff_ms)
        };
        // A timer started after `generation` was read refuses the wait above.
        let delay = match crate::schedule::next_due() {
            Some(due) => delay.min(due.max(MIN_TIMER_WAIT)),
            None => delay,
        };
        Ok(Some(delay))
    }

    #[cfg(test)]
    fn handle_application_commands<A: Application>(
        &mut self,
        app: &mut A,
        slots: &mut Vec<WindowSlot<A>>,
    ) -> Result<()> {
        Self::handle_application_commands_with_backend(self.backend.as_mut(), app, slots)
    }

    fn handle_application_commands_with_backend<A: Application>(
        backend: &mut dyn PlatformBackend,
        app: &mut A,
        slots: &mut Vec<WindowSlot<A>>,
    ) -> Result<()> {
        for command in command::take_application_commands() {
            // on_window_sync may read what the command changes.
            crate::activity::wake_application();
            match command {
                ApplicationCommand::OpenWindow(key) => {
                    if slots.iter().any(|slot| slot.context.scene_key == key) {
                        continue;
                    }
                    if let Some(declaration) = collect_scene_declarations(app)?
                        .into_iter()
                        .find(|declaration| declaration.key == key)
                    {
                        slots.push(Self::create_slot_with_backend(
                            backend,
                            app,
                            declaration,
                            slots.is_empty(),
                        )?);
                    }
                }
                ApplicationCommand::OpenNewWindow(key) => {
                    if let Some(declaration) = collect_scene_declarations(app)?
                        .into_iter()
                        .find(|declaration| declaration.key == key)
                    {
                        slots.push(Self::create_slot_with_backend(
                            backend,
                            app,
                            declaration,
                            slots.is_empty(),
                        )?);
                    }
                }
                ApplicationCommand::DismissWindow(key) => {
                    let close_ids = slots
                        .iter()
                        .filter(|slot| slot.context.scene_key == key)
                        .map(|slot| slot.context.window_id)
                        .collect::<Vec<_>>();
                    for slot in slots.iter_mut() {
                        if close_ids.contains(&slot.context.window_id) {
                            slot.file_dialog = None;
                            let _ = slot.window.close();
                        }
                    }
                    remove_closed_slots(slots, &close_ids);
                }
            }
        }

        Ok(())
    }
}

/// Wakes an application's event loop from any thread.
#[derive(Clone)]
pub struct ApplicationWaker(Arc<dyn Fn() + Send + Sync>);

impl ApplicationWaker {
    /// Wrap a platform notification. It must be callable from any thread and
    /// remain pending until the event loop observes it.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(wake))
    }

    /// Request one prompt event-loop turn. Requests may be coalesced.
    pub fn wake(&self) {
        (self.0)();
    }
}

impl core::fmt::Debug for ApplicationWaker {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ApplicationWaker")
    }
}

struct RunnerLoopState {
    app_wheel_coalesce_enabled: bool,
    timing_enabled: bool,
    applied_environment: InputEnvironment,
    /// Generation of the system preferences that the windows show.
    applied_preferences: usize,
    spin_without_present: u32,
    /// Window whose waker the application holds: the one the loop waits on.
    waker_window: Option<WindowId>,
    /// The platform waker of `waker_window`.
    waker: Option<ApplicationWaker>,
    /// The backend's waker was told to the application while it had no window.
    backend_waker_told: bool,
    /// Activity generation when the last cycle ended.
    activity: usize,
    /// Registration for a wake during a long wait.
    parked: Option<crate::activity::Parked>,
}

impl RunnerLoopState {
    fn new() -> Self {
        Self {
            app_wheel_coalesce_enabled: app_wheel_coalesce_env_enabled(),
            timing_enabled: crate::debug::frame_log_enabled(),
            applied_environment: current_input_environment(),
            applied_preferences: crate::system_preferences::generation(),
            spin_without_present: 0,
            waker_window: None,
            waker: None,
            backend_waker_told: false,
            // Different from the current one, so the first cycle never parks.
            activity: crate::activity::generation().wrapping_sub(1),
            parked: None,
        }
    }

    /// How long nothing is due, if the last cycle left a runner that is woken for
    /// everything else.
    fn rest(&self) -> Option<Duration> {
        self.parked.as_ref()?;
        let due = crate::schedule::next_due();
        Some(due.map_or(Duration::MAX, |due| due.max(MIN_TIMER_WAIT)))
    }

    /// Waker of the window that the loop waits on, unless that window has been
    /// replaced since the waker was taken.
    fn waker_for<A: Application>(&self, slots: &[WindowSlot<A>]) -> Option<ApplicationWaker> {
        let first = slots.first()?.context.window_id;
        self.waker
            .clone()
            .filter(|_| self.waker_window == Some(first))
    }
}

struct WindowSlot<A: Application> {
    context: WindowContext,
    pipeline: RenderingPipeline,
    file_dialog: Option<crate::file_dialog::ActiveDialog>,
    window: Box<dyn PlatformWindow>,
    menu_sync: WindowMenuSync,
    presented_this_cycle: bool,
    frame_pacing_enabled: bool,
    frame_ready: bool,
    frame_request_outstanding: bool,
    suspended: bool,
    retry_render: bool,
    // The last frame was rejected and none was shown since.
    rejected: bool,
    // The published accessibility tree may differ from the content.
    accessibility_stale: bool,
    animation_tick: Instant,
    visual_animation_tick: Instant,
    _app: PhantomData<A>,
}

impl<A: Application> WindowSlot<A> {
    /// Whether this window needs another cycle that no event will announce.
    ///
    /// Rendering that waits for the compositor does not count: resuming the
    /// window and granting a frame are events.
    fn has_pending_work(&self) -> bool {
        let is_granted = !self.frame_pacing_enabled || self.frame_ready;
        self.file_dialog.is_some()
            || self.menu_sync.needs_publish()
            || self.pipeline.has_pending_text_clipboard()
            || self.window.has_pending_work()
            || (!self.suspended && self.pipeline.has_interaction_animation())
            || (is_granted && self.wants_frame())
    }

    /// Whether this window has something to draw as soon as it may.
    fn wants_frame(&self) -> bool {
        !self.suspended
            && (self.retry_render
                || self.pipeline.has_dirty()
                || self.pipeline.has_visual_animation())
    }
}

#[derive(Default)]
struct WindowMenuSync {
    desired_json: String,
    desired_model: Option<menu_model::MenuBarModel>,
    published_json: Option<String>,
    published_palette: Option<ColorPalette>,
}

impl WindowMenuSync {
    /// Tell the window its colors, unless it knows them.
    fn show_palette(&mut self, window: &mut dyn PlatformWindow, palette: &ColorPalette) {
        if self.published_palette.as_ref() != Some(palette) {
            window.set_palette(palette);
            self.published_palette = Some(palette.clone());
        }
    }

    fn refresh(
        &mut self,
        window: &mut dyn PlatformWindow,
        menu: Option<&menu_model::MenuBarModel>,
    ) {
        // Closures can capture a new document/state snapshot while serializing
        // to identical JSON. Always refresh them from the rebuilt model.
        if let Some(menu) = menu {
            menu_model::register_menu_callbacks(window.surface_id(), menu);
            self.desired_json = menu.to_json();
        } else {
            menu_model::unregister_menu_callbacks(window.surface_id());
            self.desired_json.clear();
        }
        self.desired_model = menu.cloned();
        if window.wants_menu_model_updates() {
            self.published_json = None;
        }
        self.publish(window);
    }

    fn needs_publish(&self) -> bool {
        self.published_json.as_deref() != Some(self.desired_json.as_str())
    }

    fn publish(&mut self, window: &mut dyn PlatformWindow) {
        if self.needs_publish() {
            // Failure leaves the remote state unknown: it may have applied the
            // update before the reply was lost. Even reverting to the previous
            // model must therefore be published again.
            let result = if window.wants_menu_model_updates() {
                window.set_menu_model(
                    self.desired_model
                        .as_ref()
                        .unwrap_or(&menu_model::MenuBarModel::default()),
                )
            } else {
                window.set_menu_titles(&self.desired_json)
            };
            self.published_json = result.ok().map(|()| self.desired_json.clone());
        }
    }
}

fn request_next_frame<A: Application>(slot: &mut WindowSlot<A>) {
    if !slot.frame_pacing_enabled {
        return;
    }
    slot.frame_ready = false;
    slot.frame_request_outstanding = false;
    if slot.window.request_frame().is_ok() {
        slot.frame_request_outstanding = true;
    } else {
        // Preserve compatibility if a negotiated compositor disappears or
        // rejects pacing at runtime: resume the established timer path.
        slot.frame_pacing_enabled = false;
        slot.frame_ready = true;
    }
}

fn collect_scene_declarations<A: Application>(app: &A) -> Result<Vec<WindowDeclaration>> {
    let mut builder = SceneBuilder::new();
    app.scenes().build(&mut builder);
    let declarations = builder.into_declarations();
    let mut keys = BTreeSet::new();
    for declaration in &declarations {
        if !keys.insert(declaration.key.clone()) {
            return Err(Error::DuplicateSceneWindowKey);
        }
    }
    Ok(declarations)
}

fn resolve_scene_view<A: Application>(
    app: &A,
    target_key: &SceneWindowKey,
) -> Option<Box<dyn View>> {
    collect_scene_declarations(app)
        .ok()?
        .into_iter()
        .find(|declaration| &declaration.key == target_key)
        .map(|declaration| declaration.view)
}

fn find_window_size_limits(element: &dyn Element) -> Option<WindowSizeLimits> {
    if let Some(limits) = element.get_window_size_limits() {
        return Some(limits);
    }
    for child in element.children() {
        if let Some(limits) = find_window_size_limits(child.as_ref()) {
            return Some(limits);
        }
    }
    None
}

fn find_remembered_frame(element: &dyn Element) -> Option<String> {
    element.remembered_frame().or_else(|| {
        element
            .children()
            .iter()
            .find_map(|child| find_remembered_frame(child.as_ref()))
    })
}

fn sync_text_input(window: &mut dyn PlatformWindow, pipeline: &mut RenderingPipeline) {
    window.sync_context_menu(pipeline.context_menu_is_open());
    let state = pipeline.focused_text_input_state();
    if pipeline.take_requested_focus()
        && let Some(state) = &state
        && state.automatic_software_keyboard
    {
        window.request_software_keyboard();
    }
    window.sync_text_input(state.as_ref());
}

/// Publish what the window shows now. Without assistive technology this only
/// asks whether there is any.
fn sync_accessibility<A: Application>(slot: &mut WindowSlot<A>) {
    if !slot.window.accessibility_active() {
        slot.accessibility_stale = true;
    } else if slot.accessibility_stale {
        slot.accessibility_stale = false;
        slot.window
            .sync_accessibility(slot.pipeline.accessibility_tree());
    }
}

pub(crate) fn find_window_info(element: &dyn Element) -> Option<crate::views::WindowInfo> {
    element.get_window_info().or_else(|| {
        element
            .children()
            .iter()
            .find_map(|child| find_window_info(child.as_ref()))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presentation {
    Cpu,
    External,
    Idle,
}

/// Whether the failure being reported follows another rejected frame of the same
/// window, for the default of [`Application::on_render_error`].
static REPEATED_REJECTION: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

fn present_window<A: Application>(app: &mut A, slot: &mut WindowSlot<A>) -> Result<Presentation> {
    slot.retry_render = false;
    slot.accessibility_stale = true;
    let result = present_pipeline(&mut slot.pipeline, slot.window.as_mut());
    // Only now: the rows and the damage of this frame are for where it was. The
    // next one shows it.
    slot.pipeline.reveal_tab_stop();
    // Layout may reveal the focused caret above an input-panel overlay. Publish
    // its final position before waiting so IME candidates follow the same frame.
    sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
    // render_for_present flushes scene rebuilds even when there is no pixel
    // damage (or the renderer rejects a frame). Read the resulting WindowInfo,
    // not the creation-time declaration or a separately rebuilt app snapshot.
    let info = slot
        .pipeline
        .element_tree()
        .root()
        .and_then(find_window_info);
    if let Some(info) = &info {
        slot.menu_sync
            .show_palette(slot.window.as_mut(), &info.palette);
    }
    slot.menu_sync.refresh(
        slot.window.as_mut(),
        info.as_ref().and_then(|info| info.menu_bar.as_ref()),
    );
    match result {
        Ok(presentation) => {
            slot.rejected &= presentation == Presentation::Idle;
            Ok(presentation)
        }
        Err(Error::RenderDeferred) => {
            slot.retry_render = true;
            // Consume this opportunity; the occupied pool needs a later credit,
            // not repeated attempts against the same ready grant.
            request_next_frame(slot);
            Ok(Presentation::Idle)
        }
        Err(Error::RenderFailure(failure)) => {
            let rejected = failure.kind == RenderFailureKind::Rejected;
            REPEATED_REJECTION.store(
                slot.rejected && rejected,
                core::sync::atomic::Ordering::Relaxed,
            );
            app.on_render_error(&slot.context, &failure);
            REPEATED_REJECTION.store(false, core::sync::atomic::Ordering::Relaxed);
            slot.rejected |= rejected;
            crate::activity::wake_application();
            match failure.kind {
                RenderFailureKind::Busy => slot.retry_render = true,
                RenderFailureKind::Rejected => {}
                RenderFailureKind::RecoveryRequired => return Err(Error::RenderFailure(failure)),
            }
            Ok(Presentation::Idle)
        }
        Err(error) => Err(error),
    }
}

fn present_pipeline(
    pipeline: &mut RenderingPipeline,
    window: &mut dyn PlatformWindow,
) -> Result<Presentation> {
    match pipeline.render_for_present()? {
        PresentedFrame::Cpu { buffer, damage } => {
            window.present_with_damage(buffer, damage);
            Ok(Presentation::Cpu)
        }
        PresentedFrame::External => Ok(Presentation::External),
        PresentedFrame::Idle => Ok(Presentation::Idle),
    }
}

fn wait_for_next_event<A: Application>(slots: &mut [WindowSlot<A>], timeout: Duration) {
    if let Some(slot) = slots.first_mut() {
        slot.window.wait_for_event(timeout);
    } else {
        std::thread::sleep(timeout);
    }
}

fn coalesce_trackpad_moved_for_batch(
    pending: &mut Option<Event>,
    event: Event,
    enabled: bool,
) -> Option<Event> {
    if !enabled {
        return Some(event);
    }

    let Event::Mouse(MouseEvent::Wheel {
        delta_x,
        delta_y,
        x,
        y,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    }) = event
    else {
        return Some(event);
    };

    if let Some(Event::Mouse(MouseEvent::Wheel {
        delta_x: pending_delta_x,
        delta_y: pending_delta_y,
        x: pending_x,
        y: pending_y,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    })) = pending.as_mut()
    {
        *pending_delta_x += delta_x;
        *pending_delta_y += delta_y;
        *pending_x = x;
        *pending_y = y;
        if crate::debug::wheel_log_enabled() {
            crate::logln!(
                "[Wheel] app coalesced trackpad moved delta=({}, {}) cursor=({}, {})",
                *pending_delta_x,
                *pending_delta_y,
                x,
                y
            );
        }
    } else {
        if pending.is_some() {
            return Some(event);
        }
        *pending = Some(Event::Mouse(MouseEvent::Wheel {
            delta_x,
            delta_y,
            x,
            y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
    }

    None
}

fn coalesce_relative_motion_for_batch(pending: &mut Option<Event>, event: Event) -> Option<Event> {
    let Event::Mouse(MouseEvent::RelativeMotion { dx, dy }) = event else {
        return Some(event);
    };

    if let Some(Event::Mouse(MouseEvent::RelativeMotion {
        dx: pending_dx,
        dy: pending_dy,
    })) = pending.as_mut()
    {
        *pending_dx += dx;
        *pending_dy += dy;
    } else if pending.is_some() {
        return Some(event);
    } else {
        *pending = Some(Event::Mouse(MouseEvent::RelativeMotion { dx, dy }));
    }

    None
}

fn sync_output_scale(pipeline: &mut RenderingPipeline, window: &dyn PlatformWindow) {
    let scale_milli = window.output_scale_milli();
    if pipeline.scale_milli() != scale_milli {
        pipeline.set_scale_milli(scale_milli);
    }
}

fn sync_application_window<A: Application>(app: &mut A, slot: &mut WindowSlot<A>) {
    app.on_window_sync(&slot.context, slot.window.as_mut());
    let size = slot.window.size();
    sync_output_scale(&mut slot.pipeline, slot.window.as_ref());
    if slot
        .pipeline
        .set_safe_area_insets(slot.window.safe_area_insets())
    {
        slot.frame_ready = true;
        app.on_window_safe_area_changed(&slot.context, slot.pipeline.safe_area_insets());
        crate::activity::wake_application();
    }
    if size.width > 0.0 && size.height > 0.0 && size != slot.pipeline.window_size() {
        // Compare with the rendered extent, not two native size reads around
        // the application hook. The native surface may have changed before
        // this tick (including AppKit live resize and window restoration),
        // even when no configure notification is available to the runner.
        if crate::debug::frame_log_enabled() {
            crate::logln!(
                "[WindowSize] reconcile rendered={:?} native={:?}",
                slot.pipeline.window_size(),
                size
            );
        }
        slot.pipeline.resize(size);
        slot.frame_ready = true;
        app.on_window_resize(&slot.context, size.width as u32, size.height as u32);
        crate::activity::wake_application();
    }
}

fn handle_window_event<A: Application>(
    app: &mut A,
    slot: &mut WindowSlot<A>,
    event: Event,
    close_ids: &mut Vec<WindowId>,
) -> Result<bool> {
    match event {
        Event::Quit => {
            slot.file_dialog = None;
            let _ = slot.window.close();
            close_ids.push(slot.context.window_id);
            return Ok(true);
        }
        Event::InputEnvironmentChanged(environment) => {
            if install_input_environment(environment) {
                app.on_input_environment_changed(environment);
            }
        }
        Event::Gamepad(gamepad) => {
            if !slot.pipeline.handle_event(&Event::Gamepad(gamepad)) {
                app.on_gamepad(&slot.context, gamepad);
            }
            sync_after_event(slot)?;
        }
        Event::Window(crate::event::WindowEvent::CloseRequested) => {
            return Ok(handle_window_close_request(app, slot, close_ids));
        }
        Event::FullscreenConfigure {
            width,
            height,
            fullscreen,
        } => {
            // One event keeps the CSD rebuild and extent indivisible even at
            // the per-tick event limit. Resize permits a replacement frame
            // without cancelling the outstanding callback for the old frame.
            app.on_window_fullscreen_changed(&slot.context, fullscreen);
            return handle_window_event(app, slot, Event::Resize { width, height }, close_ids);
        }
        Event::Resize { width, height } => {
            if crate::debug::frame_log_enabled() {
                crate::logln!("[WindowSize] configure {}x{}", width, height);
            }
            let new_size = Size::new(width as f32, height as f32);
            if slot.window.apply_resize(width, height).is_ok() {
                sync_output_scale(&mut slot.pipeline, slot.window.as_ref());
                slot.pipeline.resize(new_size);
                // A configure replaces the backing buffer. Permit one redraw
                // to populate it even if a frame grant for the old extent is
                // still pending; subsequent frames return to normal pacing.
                slot.frame_ready = true;
                app.on_window_resize(&slot.context, width, height);
                sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
            }
        }
        Event::SafeAreaChanged { insets } => {
            if slot.pipeline.set_safe_area_insets(insets) {
                slot.frame_ready = true;
                app.on_window_safe_area_changed(&slot.context, slot.pipeline.safe_area_insets());
            }
        }
        Event::FullscreenChanged { fullscreen } => {
            app.on_window_fullscreen_changed(&slot.context, fullscreen);
        }
        Event::FrameReady {
            presentation_time_ns,
        } => {
            let _ = presentation_time_ns;
            if slot.frame_pacing_enabled && slot.frame_request_outstanding {
                slot.frame_request_outstanding = false;
                slot.frame_ready = true;
            }
        }
        Event::WindowSuspendedChanged { suspended } => {
            slot.pipeline
                .handle_event(&Event::WindowSuspendedChanged { suspended });
            sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
            if slot.suspended != suspended {
                slot.suspended = suspended;
                if suspended {
                    slot.pipeline.cancel_animations();
                }
                if !suspended {
                    slot.pipeline.request_redraw();
                }
                app.on_window_suspended_changed(&slot.context, suspended);
            }
        }
        Event::Exposed => {
            // The pipeline requests the repaint itself for this event.
            slot.pipeline.handle_event(&Event::Exposed);
            sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
        }
        Event::PointerLockChanged { locked } => {
            let _ = slot
                .pipeline
                .handle_event(&Event::PointerLockChanged { locked });
            notify_pointer_lock_changed(app, &slot.context, locked);
        }
        Event::ScreenSizeChanged { width, height } => {
            let resize_to = app.on_screen_size_changed(width, height);
            if let Some(new_size) = resize_to {
                let new_width = new_size.width.max(1.0) as u32;
                let new_height = new_size.height.max(1.0) as u32;
                if slot.window.resize(new_width, new_height).is_ok() {
                    sync_output_scale(&mut slot.pipeline, slot.window.as_ref());
                    slot.pipeline.resize(new_size);
                    sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
                }
            }
        }
        Event::MenuItemActivated {
            window_id,
            menu_item_id,
        } => {
            let _ = menu_model::invoke_menu_callback(window_id, &menu_item_id);
        }
        Event::TextInputSelection { .. } => {
            slot.pipeline.handle_event(&event);
            sync_after_event(slot)?;
        }
        Event::TextInputCommit {
            context_id,
            serial,
            text,
        } => {
            let event = Event::TextInputCommit {
                context_id,
                serial,
                text,
            };
            if !slot.pipeline.handle_event(&event)
                && let Event::TextInputCommit {
                    context_id,
                    serial,
                    text,
                } = &event
            {
                app.on_text_input_commit(&slot.context, *context_id, *serial, text);
            }
            sync_after_event(slot)?;
        }
        Event::TextInputPreedit {
            context_id,
            serial,
            cursor_byte,
            anchor_byte,
            text,
            spans,
        } => {
            let event = Event::TextInputPreedit {
                context_id,
                serial,
                cursor_byte,
                anchor_byte,
                text,
                spans,
            };
            if !slot.pipeline.handle_event(&event)
                && let Event::TextInputPreedit {
                    context_id,
                    serial,
                    cursor_byte,
                    anchor_byte,
                    text,
                    spans,
                } = &event
            {
                app.on_text_input_preedit(
                    &slot.context,
                    *context_id,
                    *serial,
                    *cursor_byte,
                    *anchor_byte,
                    text,
                    spans,
                );
            }
            sync_after_event(slot)?;
        }
        Event::TextInputDeleteSurroundingText {
            context_id,
            serial,
            before_bytes,
            after_bytes,
        } => {
            let event = Event::TextInputDeleteSurroundingText {
                context_id,
                serial,
                before_bytes,
                after_bytes,
            };
            if !slot.pipeline.handle_event(&event)
                && let Event::TextInputDeleteSurroundingText {
                    context_id,
                    serial,
                    before_bytes,
                    after_bytes,
                } = event
            {
                app.on_text_input_delete_surrounding_text(
                    &slot.context,
                    context_id,
                    serial,
                    before_bytes,
                    after_bytes,
                );
            }
            sync_after_event(slot)?;
        }
        Event::TextInputDone { context_id, serial } => {
            let event = Event::TextInputDone { context_id, serial };
            let _ = slot.pipeline.handle_event(&event);
        }
        Event::TextInputDismissed { context_id, serial } => {
            let event = Event::TextInputDismissed { context_id, serial };
            if !slot.pipeline.handle_event(&event) {
                app.on_text_input_dismissed(&slot.context, context_id, serial);
            }
            sync_after_event(slot)?;
        }
        Event::Custom { event_type, data } if event_type == 0xF0C0F => {
            if let Some((window_id, app_name, title, menu_titles)) =
                decode_app_change_payload(&data)
            {
                app.on_focus_changed_with_title(window_id, &app_name, &title, &menu_titles);
                sync_after_event(slot)?;
            }
        }
        Event::Custom { event_type, data } if event_type == 0xF0C0A => {
            if let Some((window_id, app_name, title, menu_titles)) =
                decode_app_change_payload(&data)
            {
                app.on_active_app_changed_with_title(window_id, &app_name, &title, &menu_titles);
                sync_after_event(slot)?;
            }
        }
        _ => {
            let _ = slot.pipeline.handle_event(&event);
            let closing = handle_emitted_window_events(app, slot, close_ids)?;
            if closing {
                return Ok(true);
            }
            // All motion samples have reached the controls and velocity tracker.
            // Publish caret/context-menu metadata once at the end of this event
            // batch; contact/button/key boundaries still synchronize immediately.
            if !event.is_continuous_motion() {
                sync_after_event(slot)?;
            }
        }
    }
    Ok(false)
}

fn notify_pointer_lock_changed<A: Application>(app: &mut A, context: &WindowContext, locked: bool) {
    app.on_window_pointer_lock_changed(context, locked);
}

fn handle_window_close_request<A: Application>(
    app: &mut A,
    slot: &mut WindowSlot<A>,
    close_ids: &mut Vec<WindowId>,
) -> bool {
    if !app.on_window_close_requested(&slot.context) {
        return false;
    }

    slot.file_dialog = None;
    let _ = slot.window.close();
    close_ids.push(slot.context.window_id);
    true
}

fn sync_after_event<A: Application>(slot: &mut WindowSlot<A>) -> Result<()> {
    // Focus can move without anything being drawn.
    slot.accessibility_stale = true;
    sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
    Ok(())
}

fn handle_emitted_window_events<A: Application>(
    app: &mut A,
    slot: &mut WindowSlot<A>,
    close_ids: &mut Vec<WindowId>,
) -> Result<bool> {
    for emitted_event in slot.pipeline.take_emitted_events() {
        match emitted_event {
            Event::Window(crate::event::WindowEvent::CloseRequested) => {
                if handle_window_close_request(app, slot, close_ids) {
                    return Ok(true);
                }
            }
            Event::Window(crate::event::WindowEvent::MaximizeRequested) => {
                let _ = slot.window.maximize();
            }
            Event::Window(crate::event::WindowEvent::RestoreRequested) => {
                let _ = slot.window.restore();
            }
            Event::Window(crate::event::WindowEvent::MinimizeRequested) => {
                let _ = slot.window.minimize();
            }
            Event::Window(crate::event::WindowEvent::MoveRequested) => {
                let _ = slot.window.request_move();
            }
            _ => {}
        }
    }
    Ok(false)
}

fn remove_closed_slots<A: Application>(slots: &mut Vec<WindowSlot<A>>, close_ids: &[WindowId]) {
    if close_ids.is_empty() {
        return;
    }
    let mut retained = Vec::new();
    for mut slot in core::mem::take(slots) {
        if close_ids.contains(&slot.context.window_id) {
            menu_model::unregister_menu_callbacks(slot.window.surface_id());
            slot.pipeline.teardown();
        } else {
            retained.push(slot);
        }
    }
    *slots = retained;
}

fn decode_app_change_payload(data: &[u8]) -> Option<(u32, String, String, String)> {
    if data.len() < 4 {
        return None;
    }
    let window_id = u32::from_le_bytes(data[0..4].try_into().ok()?);
    let mut offset = 4;

    let read_str = |data: &[u8], offset: &mut usize| -> Option<String> {
        if *offset + 4 > data.len() {
            return None;
        }
        let len = u32::from_le_bytes(data[*offset..*offset + 4].try_into().ok()?) as usize;
        *offset += 4;
        if *offset + len > data.len() {
            return None;
        }
        let s = core::str::from_utf8(&data[*offset..*offset + len]).ok()?;
        *offset += len;
        Some(String::from(s))
    };

    let _app_id = read_str(data, &mut offset)?;
    let app_name = read_str(data, &mut offset)?;
    let title = read_str(data, &mut offset)?;
    let menu_titles = read_str(data, &mut offset)?;
    Some((window_id, app_name, title, menu_titles))
}

struct SceneWindowRootElement<A: Application> {
    id: ElementId,
    app: A,
    scene_key: SceneWindowKey,
    pipeline_id: PipelineId,
    child: Option<Box<dyn Element>>,
    size: Size,
    layout_reuse: bool,
    position: Point,
    subscriptions: Vec<SubscriptionId>,
}

impl<A: Application> SceneWindowRootElement<A> {
    fn new(
        app: A,
        scene_key: SceneWindowKey,
        pipeline_id: PipelineId,
        view: Box<dyn View>,
    ) -> Self {
        let id = ElementId::generate();
        // Opening already collected and validated this declaration. Do not
        // construct every scene again before mounting this one. Mount still
        // queues a fresh rebuild to catch state changes before subscription.
        let child = Some(view.create_element());
        Self {
            id,
            app,
            scene_key,
            pipeline_id,
            child,
            size: Size::ZERO,
            layout_reuse: false,
            position: Point::ZERO,
            subscriptions: Vec::new(),
        }
    }
}

impl<A: Application> crate::element::Sealed for SceneWindowRootElement<A> {}

impl<A: Application> Element for SceneWindowRootElement<A> {
    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "SceneWindowRootElement"
    }

    fn type_name_debug(&self) -> String {
        alloc::format!("SceneWindowRootElement<{}>", core::any::type_name::<A>())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn children(&self) -> &[Box<dyn Element>] {
        match &self.child {
            Some(child) => core::slice::from_ref(child),
            None => &[],
        }
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        match &mut self.child {
            Some(child) => core::slice::from_mut(child),
            None => &mut [],
        }
    }

    fn update(&mut self, _new_view: &dyn View) -> UpdateResult {
        UpdateResult::NoChange
    }

    fn rebuild(&mut self) -> UpdateResult {
        let new_view = self.app.scene_view(&self.scene_key);
        crate::element::update_child(
            &mut self.child,
            new_view.as_deref(),
            Some(MountContext::new(self.pipeline_id)),
        )
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.pipeline_id = ctx.pipeline_id();
        let listenables = self
            .app
            .scene_listenables(&self.scene_key)
            .unwrap_or_else(|| self.app.states());
        for listenable in listenables {
            let element_id = self.id;
            let pipeline_id = self.pipeline_id;
            let invalidation_kind = listenable.invalidation_kind();
            let callback = alloc::sync::Arc::new(move || match invalidation_kind {
                InvalidationKind::Build => {
                    crate::pipeline::mark_element_dirty(pipeline_id, element_id)
                }
                InvalidationKind::Paint | InvalidationKind::SelfPaint => {
                    crate::pipeline::mark_element_needs_paint(pipeline_id, element_id)
                }
            });
            self.subscriptions.push(listenable.subscribe_any(callback));
        }
        // State can change after scene construction but before subscriptions
        // exist (notably the shell's first workspace snapshot). Reconcile once
        // after subscribing so its first frame cannot retain the old scene.
        crate::pipeline::mark_element_dirty(self.pipeline_id, self.id);
        if let Some(ref mut child) = self.child {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        if let Some(ref mut child) = self.child {
            child.unmount();
        }
        let listenables = self
            .app
            .scene_listenables(&self.scene_key)
            .unwrap_or_else(|| self.app.states());
        for (listenable, subscription_id) in listenables.iter().zip(self.subscriptions.iter()) {
            listenable.unsubscribe(*subscription_id);
        }
        self.subscriptions.clear();
    }

    fn set_layout_reuse(&mut self, reuse: bool) {
        self.layout_reuse = reuse;
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        if let Some(ref mut child) = self.child {
            child.set_layout_reuse(self.layout_reuse);
            child.begin_layout();
            self.size = child.layout(constraints);
        } else {
            self.size = Size::ZERO;
        }
        self.size
    }

    fn position(&self) -> Point {
        self.position
    }

    fn set_position(&mut self, position: Point) {
        self.position = position;
        if let Some(ref mut child) = self.child {
            child.set_position(position);
        }
    }

    fn bounds(&self) -> Rect {
        Rect {
            origin: self.position,
            size: self.size,
        }
    }

    fn hit_test(&self, point: Point) -> bool {
        self.child
            .as_ref()
            .is_some_and(|child| child.hit_test(point))
            || self.bounds().contains(point)
    }

    fn handle_event(&mut self, event: &Event, phase: crate::event::Phase) -> bool {
        if phase == crate::event::Phase::Capture {
            return false;
        }
        self.child
            .as_mut()
            .is_some_and(|child| child.handle_event(event, phase))
    }

    fn take_window_action(&mut self) -> Option<crate::event::WindowEvent> {
        self.child
            .as_mut()
            .and_then(|child| child.take_window_action())
    }
}

#[cfg(test)]
mod tests {
    include!("application_animation_tests.rs");
    include!("application_scene_tests.rs");
    use super::*;
    use alloc::rc::Rc;
    use core::cell::{Cell, RefCell};

    use crate::input_environment::install_test_input_environment;
    use crate::views::{Text, Window};

    #[test]
    fn app_change_payload_preserves_identity_and_live_document_titles() {
        for title in [
            "fixture.txt — Notepad",
            "保存.txt — Notepad",
            "Untitled — Notepad",
            "",
        ] {
            let mut payload = 42u32.to_le_bytes().to_vec();
            for field in ["org.scarlet-os.notepad", "Notepad", title, "File|Edit"] {
                payload.extend_from_slice(&(field.len() as u32).to_le_bytes());
                payload.extend_from_slice(field.as_bytes());
            }
            assert_eq!(
                decode_app_change_payload(&payload),
                Some((42, "Notepad".into(), title.into(), "File|Edit".into()))
            );
            payload.pop();
            assert!(decode_app_change_payload(&payload).is_none());
        }
    }

    #[test]
    fn title_aware_callbacks_preserve_legacy_application_hooks() {
        #[derive(Clone, Default)]
        struct LegacyApp {
            calls: Vec<(u32, String, String)>,
        }
        impl ApplicationState for LegacyApp {
            fn states(&self) -> Vec<&dyn Listenable> {
                Vec::new()
            }
        }
        impl Application for LegacyApp {
            fn scenes(&self) -> impl Scene {
                Window::new("Probe", Text::new(""))
            }
            fn on_focus_changed(&mut self, id: u32, name: &str, menu: &str) {
                self.calls.push((id, name.into(), menu.into()));
            }
            fn on_active_app_changed(&mut self, id: u32, name: &str, menu: &str) {
                self.calls.push((id, name.into(), menu.into()));
            }
        }
        let mut app = LegacyApp::default();
        app.on_focus_changed_with_title(7, "Editor", "document.txt", "File");
        app.on_active_app_changed_with_title(8, "Editor", "saved.txt", "File|Edit");
        assert_eq!(
            app.calls,
            vec![
                (7, "Editor".into(), "File".into()),
                (8, "Editor".into(), "File|Edit".into()),
            ]
        );
    }

    #[derive(Clone)]
    struct CaptureSceneApp {
        text: crate::state::State<String>,
        captures: Rc<Cell<u32>>,
        bubbles: Rc<Cell<u32>>,
    }

    impl CaptureSceneApp {
        fn content(&self) -> impl View + Clone {
            use crate::view::ViewExt;
            let captures = self.captures.clone();
            let bubbles = self.bubbles.clone();
            crate::views::TextField::new(self.text.clone())
                .autofocus(true)
                .on_event(move |_| {
                    bubbles.set(bubbles.get() + 1);
                    true
                })
                .on_event_capture(move |event| {
                    captures.set(captures.get() + 1);
                    matches!(
                        event,
                        Event::Keyboard(crate::event::KeyEvent::Char { c: 'r' })
                            | Event::Keyboard(crate::event::KeyEvent::Pressed {
                                keycode: crate::event::KeyCode::Left,
                                ..
                            })
                    )
                })
        }
    }

    impl View for CaptureSceneApp {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                |app| Box::new(app.content()),
            ))
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.text]
        }
    }

    impl Application for CaptureSceneApp {
        fn scenes(&self) -> impl Scene {
            Window::new("Capture", self.clone())
        }
    }

    #[test]
    fn scene_window_component_routes_capture_once_before_focused_control() {
        use crate::event::{KeyCode, KeyEvent, KeyModifiers};
        let app = CaptureSceneApp {
            text: crate::state::State::new("address".into()),
            captures: Rc::new(Cell::new(0)),
            bubbles: Rc::new(Cell::new(0)),
        };
        let mut pipeline = RenderingPipeline::new();
        let root = SceneWindowRootElement::new(
            app.clone(),
            SceneWindowKey::main(),
            pipeline.pipeline_id(),
            app.scene_view(&SceneWindowKey::main()).unwrap(),
        );
        pipeline.set_root(Box::new(root));
        pipeline.layout_initial();

        for (index, event, expected_text) in [
            (0, KeyEvent::Char { c: 'a' }, "addressa"),
            (1, KeyEvent::Char { c: 'r' }, "addressa"),
            (
                2,
                KeyEvent::Pressed {
                    keycode: KeyCode::Left,
                    modifiers: KeyModifiers::default(),
                },
                "addressa",
            ),
            (3, KeyEvent::Char { c: 'b' }, "addressab"),
            (
                4,
                KeyEvent::Released {
                    keycode: KeyCode::Char('b'),
                    modifiers: KeyModifiers::default(),
                },
                "addressab",
            ),
        ] {
            assert!(pipeline.handle_event(&Event::Keyboard(event)));
            assert_eq!(app.text.get(), expected_text);
            assert_eq!(app.captures.get(), index + 1);
            assert_eq!(app.bubbles.get(), u32::from(index == 4));
        }
    }

    #[derive(Clone)]
    struct ScopedSceneApp {
        clock: crate::state::State<u32>,
        content: crate::state::State<u32>,
        built: Rc<RefCell<Vec<u32>>>,
    }

    impl View for ScopedSceneApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("scenes").create_element()
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.clock, &self.content]
        }
    }

    impl Application for ScopedSceneApp {
        fn scenes(&self) -> impl Scene {
            self.built.borrow_mut().push(self.content.get());
            (
                Window::new("Status", Text::new(alloc::format!("{}", self.clock.get())))
                    .size(Size::new(100.0, 30.0)),
                Window::new("Home", Text::new(alloc::format!("{}", self.content.get())))
                    .scene_key("home")
                    .size(Size::new(100.0, 100.0)),
            )
        }
        fn scene_listenables(&self, key: &SceneWindowKey) -> Option<Vec<&dyn Listenable>> {
            (key.as_str() == "home").then(|| vec![&self.content as &dyn Listenable])
        }
    }

    #[test]
    fn scoped_scene_ignores_unrelated_updates_and_unsubscribes_on_teardown() {
        let app = ScopedSceneApp {
            clock: crate::state::State::new(0),
            content: crate::state::State::new(0),
            built: Rc::new(RefCell::new(Vec::new())),
        };
        let create = |key: SceneWindowKey| {
            let mut pipeline = RenderingPipeline::new();
            let view = app.scene_view(&key).unwrap();
            let root = SceneWindowRootElement::new(app.clone(), key, pipeline.pipeline_id(), view);
            pipeline.set_root(Box::new(root));
            pipeline.layout_initial();
            pipeline.render().unwrap();
            pipeline
        };
        let mut status = create(SceneWindowKey::main());
        let mut home = create("home".into());
        assert!(!home.has_dirty() && !status.has_dirty());
        app.clock.set(1);
        assert!(
            status.has_dirty(),
            "the default still observes every app state"
        );
        assert!(
            !home.has_dirty(),
            "clock updates must not repaint another scene"
        );
        status.render().unwrap();
        app.content.set(1);
        assert!(home.has_dirty() && status.has_dirty());
        home.render().unwrap();
        home.teardown();
        app.content.set(2);
        assert!(
            !home.has_dirty(),
            "teardown must remove the scoped subscriptions"
        );
        status.teardown();
    }

    #[test]
    fn scoped_scene_reads_updates_between_construction_and_subscription() {
        let app = ScopedSceneApp {
            clock: crate::state::State::new(0),
            content: crate::state::State::new(0),
            built: Rc::new(RefCell::new(Vec::new())),
        };
        let mut pipeline = RenderingPipeline::new();
        let root = SceneWindowRootElement::new(
            app.clone(),
            "home".into(),
            pipeline.pipeline_id(),
            app.scene_view(&"home".into()).unwrap(),
        );
        assert_eq!(app.built.borrow().last(), Some(&0));
        // Simulate a shell workspace event arriving before the root subscribes.
        app.content.set(7);
        pipeline.set_root(Box::new(root));
        pipeline.layout_initial();
        pipeline.render().unwrap();
        assert_eq!(
            app.built.borrow().last(),
            Some(&7),
            "first frame must use the current state without another event"
        );
        assert!(!pipeline.has_dirty());
        pipeline.teardown();
    }

    #[derive(Clone)]
    struct RenderFailureApp(Rc<RefCell<Vec<RenderFailure>>>);

    impl Application for RenderFailureApp {
        fn scenes(&self) -> impl Scene {
            Window::new("Render failure", Text::new("frame")).size(Size::new(64.0, 64.0))
        }
        fn on_render_error(&mut self, _: &WindowContext, failure: &RenderFailure) {
            self.0.borrow_mut().push(failure.clone());
        }
    }

    impl View for RenderFailureApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("frame").create_element()
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[derive(Default)]
    struct RenderProbe {
        fail_next: Option<RenderFailureKind>,
        defer_next: bool,
        attempts: usize,
        presented: usize,
        full_damage: Vec<bool>,
    }

    struct FailingPaintBackend(Rc<RefCell<RenderProbe>>);

    impl crate::renderer::PaintBackend for FailingPaintBackend {
        fn resize(&mut self, _: Size, _: u32) {}
        fn render<'a>(
            &'a mut self,
            _: &crate::renderer::PaintContext<'_>,
            _: crate::color::Color,
            _: Option<&[Rect]>,
            damage: Option<&[crate::platform::DamageRect]>,
        ) -> Result<crate::renderer::BackendFrame<'a>> {
            let mut probe = self.0.borrow_mut();
            probe.attempts += 1;
            probe.full_damage.push(damage.is_none());
            if core::mem::take(&mut probe.defer_next) {
                return Err(Error::RenderDeferred);
            }
            if let Some(kind) = probe.fail_next.take() {
                return Err(Error::RenderFailure(RenderFailure {
                    kind,
                    reason: "injected limit or device failure".into(),
                }));
            }
            probe.presented += 1;
            Ok(crate::renderer::BackendFrame::External)
        }
    }

    #[test]
    fn application_holds_the_waker_of_the_window_the_loop_waits_on() {
        #[derive(Clone)]
        struct WakerApp(Vec<ApplicationWaker>);
        impl View for WakerApp {
            fn create_element(&self) -> Box<dyn Element> {
                Text::new("waker").create_element()
            }
            fn listenables(&self) -> Vec<&dyn Listenable> {
                vec![]
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
        impl Application for WakerApp {
            fn scenes(&self) -> impl Scene {
                (
                    Window::new("first", Text::new("first")).scene_key("first"),
                    Window::new("second", Text::new("second")).scene_key("second"),
                )
            }
            fn on_waker_changed(&mut self, waker: ApplicationWaker) {
                self.0.push(waker);
            }
        }

        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = WakerApp(Vec::new());
        let platform = Rc::new(RefCell::new(EnvironmentRunnerProbe {
            quit_emitted: [true; 2],
            ..Default::default()
        }));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: platform.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let mut slots: Vec<_> = collect_scene_declarations(&app)
            .unwrap()
            .into_iter()
            .map(|declaration| runner.create_slot(&mut app, declaration, false).unwrap())
            .collect();
        let mut state = RunnerLoopState::new();
        for _ in 0..2 {
            ApplicationRunner::run_cycle(runner.backend.as_mut(), &mut app, &mut slots, &mut state)
                .unwrap();
        }
        assert_eq!(app.0.len(), 1, "one waker per waited-on window");
        app.0[0].wake();
        assert_eq!(platform.borrow().wakes.lock().unwrap().as_slice(), [0]);

        slots.remove(0);
        ApplicationRunner::run_cycle(runner.backend.as_mut(), &mut app, &mut slots, &mut state)
            .unwrap();
        assert_eq!(app.0.len(), 2, "the surviving window is waited on now");
        app.0[1].clone().wake();
        assert_eq!(platform.borrow().wakes.lock().unwrap().as_slice(), [0, 1]);
    }

    #[test]
    fn clean_render_deferral_rearms_pacing_without_render_failure_notification() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let platform = Rc::new(RefCell::new(EnvironmentRunnerProbe {
            frame_pacing: true,
            ..Default::default()
        }));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: platform.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        let probe = Rc::new(RefCell::new(RenderProbe {
            defer_next: true,
            ..Default::default()
        }));
        slot.pipeline
            .set_paint_backend(Box::new(FailingPaintBackend(probe.clone())));
        slot.frame_ready = true;
        slot.frame_request_outstanding = false;
        let requests = platform.borrow().frame_requests[0];
        assert_eq!(
            present_window(&mut app, &mut slot).unwrap(),
            Presentation::Idle
        );
        assert!(slot.retry_render);
        assert!(!slot.frame_ready);
        assert!(slot.frame_request_outstanding);
        assert_eq!(platform.borrow().frame_requests[0], requests + 1);
        assert!(app.0.borrow().is_empty());
        assert_eq!(probe.borrow().attempts, 1);
        assert_eq!(probe.borrow().presented, 0);
    }

    fn assert_render_failure_policy(kind: RenderFailureKind) {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: Rc::new(RefCell::new(EnvironmentRunnerProbe::default())),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        let probe = Rc::new(RefCell::new(RenderProbe::default()));
        slot.pipeline
            .set_paint_backend(Box::new(FailingPaintBackend(probe.clone())));
        assert_eq!(
            present_window(&mut app, &mut slot).unwrap(),
            Presentation::External
        );
        assert_eq!(probe.borrow().presented, 1);
        let root = slot.pipeline.element_tree().root().unwrap().id();
        slot.pipeline.pipeline_owner_mut().mark_needs_paint(root);
        probe.borrow_mut().fail_next = Some(kind);
        let result = present_window(&mut app, &mut slot);
        assert_eq!(
            probe.borrow().presented,
            1,
            "failed frame must preserve the front image"
        );
        assert_eq!(probe.borrow().attempts, 2, "never replay in the same call");
        assert_eq!(app.0.borrow().len(), 1);
        assert_eq!(app.0.borrow()[0].kind, kind);
        assert_eq!(slot.retry_render, kind == RenderFailureKind::Busy);
        assert!(
            !slot.pipeline.has_dirty(),
            "unchanged rejected input must not auto-retry"
        );
        if kind == RenderFailureKind::RecoveryRequired {
            assert!(matches!(result, Err(Error::RenderFailure(_))));
            return;
        }
        assert_eq!(result.unwrap(), Presentation::Idle);
        if kind == RenderFailureKind::Rejected {
            // A new scene invalidation, not a blind replay, permits another attempt.
            slot.pipeline.pipeline_owner_mut().mark_needs_paint(root);
        }
        assert_eq!(
            present_window(&mut app, &mut slot).unwrap(),
            Presentation::External
        );
        assert_eq!(probe.borrow().presented, 2);
        assert_eq!(probe.borrow().full_damage.last(), Some(&true));
        assert!(!slot.retry_render);
    }

    #[test]
    fn render_busy_preserves_display_notifies_and_retries_on_a_later_tick() {
        assert_render_failure_policy(RenderFailureKind::Busy);
    }

    #[test]
    fn render_rejection_preserves_display_and_requires_a_new_invalidation() {
        assert_render_failure_policy(RenderFailureKind::Rejected);
    }

    #[test]
    fn repeated_rejections_are_told_apart_until_a_frame_is_shown() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: Rc::new(RefCell::new(EnvironmentRunnerProbe::default())),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        let probe = Rc::new(RefCell::new(RenderProbe::default()));
        slot.pipeline
            .set_paint_backend(Box::new(FailingPaintBackend(probe.clone())));
        let mut rejected = Vec::new();
        for fail in [true, true, false, true] {
            let root = slot.pipeline.element_tree().root().unwrap().id();
            slot.pipeline.pipeline_owner_mut().mark_needs_paint(root);
            probe.borrow_mut().fail_next = fail.then_some(RenderFailureKind::Rejected);
            present_window(&mut app, &mut slot).unwrap();
            rejected.push(slot.rejected);
        }
        assert_eq!(rejected, [true, true, false, true]);
        assert_eq!(app.0.borrow().len(), 3, "the hook hears of each");
    }

    #[test]
    fn render_device_failure_notifies_then_ends_the_runner_without_reuse() {
        assert_render_failure_policy(RenderFailureKind::RecoveryRequired);
    }

    #[derive(Clone)]
    struct PointerLockLifecycleApp {
        observed: Rc<Cell<Option<bool>>>,
    }

    impl ApplicationState for PointerLockLifecycleApp {
        fn states(&self) -> Vec<&dyn Listenable> {
            Vec::new()
        }
    }
    impl Application for PointerLockLifecycleApp {
        fn scenes(&self) -> impl Scene {}

        fn on_window_pointer_lock_changed(&mut self, _ctx: &WindowContext, locked: bool) {
            self.observed.set(Some(locked));
        }
    }

    #[test]
    fn pointer_lock_changed_reaches_application_lifecycle() {
        let observed = Rc::new(Cell::new(None));
        let mut app = PointerLockLifecycleApp {
            observed: observed.clone(),
        };
        let context = WindowContext {
            window_id: WindowId::generate(),
            scene_key: SceneWindowKey::main(),
            pipeline_id: PipelineId::generate(),
            platform_window_id: 42,
            is_primary: true,
        };

        notify_pointer_lock_changed(&mut app, &context, true);

        assert_eq!(observed.get(), Some(true));
    }

    #[test]
    fn accessibility_is_published_only_while_something_reads_it() {
        use crate::accessibility::{
            AccessibilityAction, AccessibilityActionRequest, AccessibilityRole,
        };
        #[derive(Clone)]
        struct App(crate::state::State<bool>);
        impl Application for App {
            fn scenes(&self) -> impl Scene {
                Window::new("One", crate::views::Toggle::new(self.0.clone()))
                    .scene_key("one")
                    .size(Size::new(180.0, 120.0))
            }
        }
        impl View for App {
            fn create_element(&self) -> Box<dyn Element> {
                Text::new("App").create_element()
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
        let on = crate::state::State::new(false);
        let mut app = App(on.clone());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe {
            quit_emitted: [true; 2],
            ..Default::default()
        }));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slots = vec![runner.create_slot(&mut app, declaration, false).unwrap()];
        let mut state = RunnerLoopState::new();
        // Animated controls take several frames to settle.
        let mut settle = |runner: &mut ApplicationRunner, app: &mut App| {
            for _ in 0..40 {
                ApplicationRunner::run_cycle(runner.backend.as_mut(), app, &mut slots, &mut state)
                    .unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            core::mem::take(&mut probe.borrow_mut().accessibility_trees)
        };
        assert!(settle(&mut runner, &mut app).is_empty());

        probe.borrow_mut().accessibility = true;
        let trees = settle(&mut runner, &mut app);
        assert_eq!(trees.len(), 1, "an idle window is described once");
        let toggle = trees[0]
            .nodes
            .iter()
            .find(|node| node.properties.role == AccessibilityRole::Switch)
            .unwrap();
        assert_eq!(toggle.properties.toggled, Some(false));

        probe.borrow_mut().accessibility_action = Some(AccessibilityActionRequest {
            target: toggle.id,
            action: AccessibilityAction::Activate,
        });
        let trees = settle(&mut runner, &mut app);
        assert!(on.get());
        let last = trees.last().expect("the change is published");
        assert_eq!(last.node(toggle.id).unwrap().properties.toggled, Some(true));

        // A new reader gets the tree although nothing changed.
        probe.borrow_mut().accessibility = false;
        assert!(settle(&mut runner, &mut app).is_empty());
        probe.borrow_mut().accessibility = true;
        assert_eq!(settle(&mut runner, &mut app).len(), 1);
    }

    #[test]
    fn a_change_of_the_system_describes_the_windows_once_and_calls_the_hook() {
        #[derive(Clone)]
        struct Reader(Rc<RefCell<Vec<Option<bool>>>>);
        impl View for Reader {
            fn create_element(&self) -> Box<dyn Element> {
                Box::new(crate::ComponentElement::new_with_builder(
                    self.clone(),
                    |view| {
                        let preferences = crate::SystemPreferences::current();
                        view.0.borrow_mut().push(preferences.uses_24_hour_clock);
                        Box::new(Text::new("Time"))
                    },
                ))
            }
            fn is_unchanged_from(&self, _previous: &dyn View) -> bool {
                true
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
        #[derive(Clone)]
        struct App {
            read: Rc<RefCell<Vec<Option<bool>>>>,
            told: Rc<Cell<usize>>,
        }
        impl Application for App {
            fn scenes(&self) -> impl Scene {
                Window::new("One", Reader(self.read.clone())).scene_key("one")
            }
            fn on_system_preferences_changed(&mut self, preferences: &crate::SystemPreferences) {
                assert_eq!(preferences, &crate::SystemPreferences::current());
                self.told.set(self.told.get() + 1);
            }
        }
        impl View for App {
            fn create_element(&self) -> Box<dyn Element> {
                Text::new("App").create_element()
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        let mut app = App {
            read: Rc::default(),
            told: Rc::default(),
        };
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe {
            quit_emitted: [true; 2],
            ..Default::default()
        }));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slots = vec![runner.create_slot(&mut app, declaration, false).unwrap()];
        let mut state = RunnerLoopState::new();
        let mut run = |app: &mut App| {
            for _ in 0..5 {
                ApplicationRunner::run_cycle(runner.backend.as_mut(), app, &mut slots, &mut state)
                    .unwrap();
            }
        };
        run(&mut app);
        assert!(app.read.borrow_mut().drain(..).all(|read| read.is_none()));
        run(&mut app);
        assert!(app.read.borrow().is_empty(), "nothing to do when idle");

        crate::update_system_preferences(|preferences| {
            preferences.uses_24_hour_clock = Some(true);
        });
        crate::update_system_preferences(|preferences| preferences.first_weekday = Some(0));
        run(&mut app);
        assert_eq!(app.told.get(), 1, "both at once");
        assert_eq!(*app.read.borrow(), [Some(true)]);
        run(&mut app);
        assert_eq!(app.read.borrow().len(), 1);
    }

    #[derive(Default)]
    struct EnvironmentRunnerProbe {
        palettes: Vec<ColorPalette>,
        presents: [Vec<InputEnvironment>; 2],
        present_sizes: [Vec<(u32, u32)>; 2],
        resize_requests: [Vec<(u32, u32)>; 2],
        safe_areas: [crate::geometry::EdgeInsets; 2],
        applied_resizes: [Vec<(u32, u32)>; 2],
        native_drive: bool,
        native_ticks: usize,
        /// What the last tick told the native loop.
        native_delay: Option<Duration>,
        in_native_tick: bool,
        native_created: Vec<usize>,
        wait_calls: usize,
        wakes: Arc<std::sync::Mutex<Vec<usize>>>,
        environment_emitted: bool,
        quit_emitted: [bool; 2],
        poll_calls: [usize; 2],
        text_input_syncs: [usize; 2],
        frame_pacing: bool,
        frame_requests: [usize; 2],
        frame_ready_emitted: [bool; 2],
        suspended_emitted: [bool; 2],
        resumed_emitted: [bool; 2],
        pacing_waits: usize,
        dialog_starts: Vec<(usize, crate::file_dialog::FileDialogMode)>,
        dialog_results: [Option<crate::file_dialog::FileDialogResult>; 2],
        dialog_cancels: Vec<usize>,
        dialog_focuses: Vec<usize>,
        menu_updates: [Vec<String>; 2],
        model_updates: [Vec<String>; 2],
        use_menu_models: bool,
        menu_failures_remaining: [usize; 2],
        menu_surface_id_offset: u32,
        queued_events: std::collections::VecDeque<Event>,
        no_waker: bool,
        backend_waker: bool,
        pending_work: bool,
        accessibility: bool,
        accessibility_trees: Vec<crate::accessibility::AccessibilityTree>,
        accessibility_action: Option<crate::accessibility::AccessibilityActionRequest>,
        remembered: Vec<String>,
        file_drags: std::collections::VecDeque<crate::file_drop::FileDrag>,
        attention: Vec<usize>,
    }

    struct EnvironmentTestBackend {
        probe: Rc<RefCell<EnvironmentRunnerProbe>>,
        next_window: usize,
        negotiated_size: Option<Size>,
    }

    impl PlatformBackend for EnvironmentTestBackend {
        fn initial_input_environment(&mut self) -> InputEnvironment {
            InputEnvironment::desktop()
        }

        fn output_scale_milli(&mut self) -> u32 {
            1000
        }

        fn create_window(
            &mut self,
            request: WindowCreateRequest,
        ) -> Result<Box<dyn PlatformWindow>> {
            let index = self.next_window;
            self.next_window += 1;
            if self.probe.borrow().in_native_tick {
                self.probe.borrow_mut().native_created.push(index);
            }
            Ok(Box::new(EnvironmentTestWindow {
                index,
                size: self.negotiated_size.unwrap_or(request.size),
                probe: self.probe.clone(),
            }))
        }

        fn create_remembered_window(
            &mut self,
            request: WindowCreateRequest,
            key: &str,
        ) -> Result<Box<dyn PlatformWindow>> {
            self.probe.borrow_mut().remembered.push(key.into());
            self.create_window(request)
        }

        fn waker(&self) -> Option<ApplicationWaker> {
            if !self.probe.borrow().backend_waker {
                return None;
            }
            let wakes = Arc::clone(&self.probe.borrow().wakes);
            Some(ApplicationWaker::new(move || {
                wakes.lock().unwrap().push(usize::MAX);
            }))
        }

        fn run_event_loop(
            &mut self,
            tick: &mut dyn FnMut(&mut dyn PlatformBackend) -> Result<Option<Duration>>,
        ) -> Result<bool> {
            if !self.probe.borrow().native_drive {
                return Ok(false);
            }
            for _ in 0..200 {
                self.probe.borrow_mut().native_ticks += 1;
                self.probe.borrow_mut().in_native_tick = true;
                let result = tick(self);
                self.probe.borrow_mut().in_native_tick = false;
                let delay = result?;
                self.probe.borrow_mut().native_delay = delay;
                if delay.is_none() {
                    return Ok(true);
                }
            }
            Err(Error::EventDispatchError)
        }
    }

    struct EnvironmentTestWindow {
        index: usize,
        size: Size,
        probe: Rc<RefCell<EnvironmentRunnerProbe>>,
    }

    struct TestDialogSession {
        index: usize,
        probe: Rc<RefCell<EnvironmentRunnerProbe>>,
    }
    impl crate::file_dialog::FileDialogSession for TestDialogSession {
        fn poll(&mut self) -> Option<crate::file_dialog::FileDialogResult> {
            self.probe.borrow_mut().dialog_results[self.index].take()
        }
        fn cancel(&mut self) {
            self.probe.borrow_mut().dialog_cancels.push(self.index);
        }
    }
    impl PlatformWindow for EnvironmentTestWindow {
        fn poll_file_drag(&mut self) -> Option<crate::file_drop::FileDrag> {
            self.probe.borrow_mut().file_drags.pop_front()
        }
        fn request_attention(&mut self) -> bool {
            self.probe.borrow_mut().attention.push(self.index);
            true
        }
        fn focus(&mut self) -> Result<()> {
            self.probe.borrow_mut().dialog_focuses.push(self.index);
            Ok(())
        }
        fn begin_file_dialog(
            &mut self,
            options: &crate::file_dialog::FileDialog,
        ) -> core::result::Result<
            Box<dyn crate::file_dialog::FileDialogSession>,
            crate::file_dialog::FileDialogError,
        > {
            self.probe
                .borrow_mut()
                .dialog_starts
                .push((self.index, options.mode));
            Ok(Box::new(TestDialogSession {
                index: self.index,
                probe: self.probe.clone(),
            }))
        }


        fn accessibility_active(&mut self) -> bool {
            self.index == 0 && self.probe.borrow().accessibility
        }

        fn sync_accessibility(&mut self, tree: crate::accessibility::AccessibilityTree) {
            assert_eq!(self.index, 0, "nothing reads the other window");
            self.probe.borrow_mut().accessibility_trees.push(tree);
        }

        fn poll_accessibility_action(
            &mut self,
        ) -> Option<crate::accessibility::AccessibilityActionRequest> {
            if self.index != 0 {
                return None;
            }
            self.probe.borrow_mut().accessibility_action.take()
        }

        fn poll_event(&mut self) -> Option<Event> {
            let mut probe = self.probe.borrow_mut();
            if let Some(event) = probe.queued_events.pop_front() {
                return Some(event);
            }
            probe.poll_calls[self.index] += 1;
            if probe.frame_pacing {
                if !probe.frame_ready_emitted[self.index] {
                    probe.frame_ready_emitted[self.index] = true;
                    return Some(Event::FrameReady {
                        presentation_time_ns: 1,
                    });
                }
                if !probe.suspended_emitted[self.index] {
                    probe.suspended_emitted[self.index] = true;
                    return Some(Event::WindowSuspendedChanged { suspended: true });
                }
                if probe.pacing_waits == 0 {
                    return None;
                }
                if !probe.resumed_emitted[self.index] {
                    probe.resumed_emitted[self.index] = true;
                    return Some(Event::WindowSuspendedChanged { suspended: false });
                }
                if !probe.presents[self.index].is_empty() && !probe.quit_emitted[self.index] {
                    probe.quit_emitted[self.index] = true;
                    return Some(Event::Quit);
                }
                return None;
            }
            let both_presented_initially =
                probe.presents.iter().all(|presents| !presents.is_empty());
            if self.index == 0 && both_presented_initially && !probe.environment_emitted {
                probe.environment_emitted = true;
                return Some(Event::InputEnvironmentChanged(InputEnvironment::new(
                    1,
                    Some(true),
                    None,
                    true,
                    false,
                    false,
                    false,
                )));
            }

            let both_presented_touch = probe.presents.iter().all(|presents| {
                presents.iter().any(|environment| {
                    environment.interaction_mode() == crate::InteractionMode::Touch
                })
            });
            if both_presented_touch && !probe.quit_emitted[self.index] {
                probe.quit_emitted[self.index] = true;
                return Some(Event::Quit);
            }
            if probe.poll_calls[self.index] > 200 && !probe.quit_emitted[self.index] {
                probe.quit_emitted[self.index] = true;
                return Some(Event::Quit);
            }
            None
        }

        fn waker(&self) -> Option<ApplicationWaker> {
            if self.probe.borrow().no_waker {
                return None;
            }
            let (index, wakes) = (self.index, Arc::clone(&self.probe.borrow().wakes));
            Some(ApplicationWaker::new(move || {
                wakes.lock().unwrap().push(index);
            }))
        }

        fn has_pending_work(&self) -> bool {
            self.probe.borrow().pending_work
        }

        fn sync_text_input(&mut self, _state: Option<&crate::element::TextInputElementState>) {
            self.probe.borrow_mut().text_input_syncs[self.index] += 1;
        }

        fn wait_for_event(&mut self, _timeout: Duration) {
            let mut probe = self.probe.borrow_mut();
            probe.wait_calls += 1;
            if probe.frame_pacing {
                probe.pacing_waits += 1;
            }
        }

        fn frame_callbacks_supported(&self) -> bool {
            self.probe.borrow().frame_pacing
        }

        fn request_frame(&mut self) -> Result<()> {
            self.probe.borrow_mut().frame_requests[self.index] += 1;
            Ok(())
        }

        fn present(&mut self, buffer: &crate::Buffer) {
            let mut probe = self.probe.borrow_mut();
            probe.presents[self.index].push(current_input_environment());
            probe.present_sizes[self.index].push((buffer.logical_width(), buffer.logical_height()));
        }

        fn set_title(&mut self, _title: &str) {}

        fn size(&self) -> Size {
            self.size
        }

        fn safe_area_insets(&self) -> crate::geometry::EdgeInsets {
            self.probe.borrow().safe_areas[self.index]
        }

        fn resize(&mut self, width: u32, height: u32) -> Result<()> {
            self.probe.borrow_mut().resize_requests[self.index].push((width, height));
            self.size = Size::new(width as f32, height as f32);
            Ok(())
        }

        fn apply_resize(&mut self, width: u32, height: u32) -> Result<()> {
            if width == 0 || height == 0 {
                return Err(crate::Error::InvalidSize { width, height });
            }
            self.probe.borrow_mut().applied_resizes[self.index].push((width, height));
            self.size = Size::new(width as f32, height as f32);
            Ok(())
        }

        fn close(&mut self) -> Result<()> {
            Ok(())
        }













        fn surface_id(&self) -> u32 {
            self.probe.borrow().menu_surface_id_offset + self.index as u32 + 1
        }

        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }



        fn set_palette(&mut self, palette: &ColorPalette) {
            self.probe.borrow_mut().palettes.push(palette.clone());
        }

        fn wants_menu_model_updates(&self) -> bool {
            self.probe.borrow().use_menu_models
        }

        fn set_menu_model(&mut self, model: &menu_model::MenuBarModel) -> Result<()> {
            if !self.wants_menu_model_updates() {
                return self.set_menu_titles(&model.to_json());
            }
            let mut probe = self.probe.borrow_mut();
            probe.model_updates[self.index].push(model.to_json());
            if probe.menu_failures_remaining[self.index] > 0 {
                probe.menu_failures_remaining[self.index] -= 1;
                Err(Error::ConnectionFailed)
            } else {
                Ok(())
            }
        }

        fn set_menu_titles(&mut self, menu_titles: &str) -> Result<()> {
            let mut probe = self.probe.borrow_mut();
            probe.menu_updates[self.index].push(menu_titles.into());
            if probe.menu_failures_remaining[self.index] > 0 {
                probe.menu_failures_remaining[self.index] -= 1;
                Err(Error::ConnectionFailed)
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn web_menu_models_refresh_retry_and_clear_without_the_native_json_bridge() {
        use crate::menu_model::{MenuBarModel, MenuItemModel};
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        probe.borrow_mut().use_menu_models = true;
        probe.borrow_mut().menu_failures_remaining[0] = 1;
        let mut window = EnvironmentTestWindow {
            index: 0,
            size: Size::new(120.0, 80.0),
            probe: probe.clone(),
        };
        let model = MenuBarModel::new(vec![MenuItemModel::new("file", "File")]);
        let mut sync = WindowMenuSync::default();
        sync.refresh(&mut window, Some(&model));
        assert!(sync.published_json.is_none());
        sync.publish(&mut window);
        assert!(sync.published_json.is_some());
        // Same JSON still refreshes the backend's retained model, as main requires.
        sync.refresh(&mut window, Some(&model));
        sync.refresh(&mut window, None);
        assert!(probe.borrow().menu_updates[0].is_empty());
        let updates = &probe.borrow().model_updates[0];
        assert_eq!(updates.len(), 4);
        assert_eq!(updates.last().unwrap(), &MenuBarModel::default().to_json());
    }

    #[test]
    fn a_window_tells_its_colors_once_and_after_each_change() {
        use crate::color::ColorScheme;
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut window = EnvironmentTestWindow {
            index: 0,
            size: Size::new(120.0, 80.0),
            probe: probe.clone(),
        };
        let mut sync = WindowMenuSync::default();
        let light = || Window::new("Colors", Text::new("Document"));
        let dark = || light().color_scheme(ColorScheme::Dark);
        for view in [light(), light(), dark(), dark(), light()] {
            sync.show_palette(
                &mut window,
                &view.create_element().get_window_info().unwrap().palette,
            );
        }
        let schemes: Vec<_> = (probe.borrow().palettes.iter())
            .map(|palette| palette.scheme())
            .collect();
        use ColorScheme::{Dark, Light};
        assert_eq!(schemes, [Light, Dark, Light]);
    }

    #[derive(Clone, Default)]
    struct MenuSnapshot {
        removed: bool,
        can_undo: bool,
        revision: usize,
    }

    #[derive(Clone)]
    struct MenuRuntimeApp {
        documents: [crate::state::State<MenuSnapshot>; 2],
        activated: std::sync::mpsc::Sender<(usize, usize)>,
    }

    impl MenuRuntimeApp {
        fn window(&self, index: usize) -> Window<Text> {
            use crate::menu_model::{MenuBarModel, MenuEntry, MenuItemModel};
            let state = self.documents[index].clone();
            let snapshot = state.get();
            let window = Window::new("Menu runtime", Text::new("Document"))
                .scene_key(if index == 0 { "one" } else { "two" })
                .size(Size::new(120.0, 80.0));
            if snapshot.removed {
                return window;
            }
            let rotated = self.activated.clone();
            let undone = self.activated.clone();
            window.menu_bar(MenuBarModel::new(vec![
                MenuItemModel::new("edit", "Edit").children(vec![
                    MenuEntry::Item(MenuItemModel::new("rotate", "Rotate").on_activate(
                        alloc::sync::Arc::new(move || {
                            state.update(|document| {
                                document.can_undo = true;
                                document.revision += 1;
                            });
                            rotated.send((index, state.get().revision)).unwrap();
                        }),
                    )),
                    MenuEntry::Item(
                        MenuItemModel::new("undo", "Undo")
                            .enabled(snapshot.can_undo)
                            .on_activate(alloc::sync::Arc::new(move || {
                                undone.send((index, snapshot.revision)).unwrap();
                            })),
                    ),
                ]),
            ]))
        }
    }

    impl Application for MenuRuntimeApp {
        fn scenes(&self) -> impl Scene {
            (self.window(0), self.window(1))
        }

        fn scene_listenables(&self, key: &SceneWindowKey) -> Option<Vec<&dyn Listenable>> {
            Some(vec![&self.documents[usize::from(key.as_str() == "two")]])
        }
    }

    impl View for MenuRuntimeApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("Menu runtime").create_element()
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn menu_runtime_app() -> (MenuRuntimeApp, std::sync::mpsc::Receiver<(usize, usize)>) {
        let (activated, received) = std::sync::mpsc::channel();
        (
            MenuRuntimeApp {
                documents: [
                    crate::state::State::new(MenuSnapshot::default()),
                    crate::state::State::new(MenuSnapshot::default()),
                ],
                activated,
            },
            received,
        )
    }

    fn menu_runtime_runner(probe: Rc<RefCell<EnvironmentRunnerProbe>>) -> ApplicationRunner {
        // Detached callbacks may finish just after a test closes its windows.
        // Give each fixture its own IDs, as real platform windows receive.
        static NEXT_ID: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(10000);
        probe.borrow_mut().menu_surface_id_offset =
            NEXT_ID.fetch_add(2, core::sync::atomic::Ordering::Relaxed);
        ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe,
            next_window: 0,
            negotiated_size: None,
        }))
    }

    #[derive(Clone)]
    struct IdleApp {
        label: crate::state::State<String>,
        presses: Rc<Cell<u32>>,
        platform_waker: Rc<RefCell<Option<ApplicationWaker>>>,
    }

    impl Application for IdleApp {
        fn scenes(&self) -> impl Scene {
            use crate::view::ViewExt;
            let presses = self.presses.clone();
            Window::new(
                "Idle",
                crate::views::Button::new(self.label.get())
                    .on_click(move || presses.set(presses.get() + 1))
                    .repeat_while_pressed(Duration::from_millis(420), Duration::from_millis(55))
                    .frame(120.0, 80.0),
            )
            .scene_key("idle")
            .size(Size::new(120.0, 80.0))
        }

        fn scene_listenables(&self, _key: &SceneWindowKey) -> Option<Vec<&dyn Listenable>> {
            Some(vec![&self.label])
        }

        fn on_waker_changed(&mut self, waker: ApplicationWaker) {
            *self.platform_waker.borrow_mut() = Some(waker);
        }
    }

    impl View for IdleApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("Idle").create_element()
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct IdleFixture {
        app: IdleApp,
        probe: Rc<RefCell<EnvironmentRunnerProbe>>,
        runner: ApplicationRunner,
        slots: Vec<WindowSlot<IdleApp>>,
        state: RunnerLoopState,
    }

    impl IdleFixture {
        fn new() -> Self {
            let mut app = IdleApp {
                label: crate::state::State::new("one".into()),
                presses: Rc::new(Cell::new(0)),
                platform_waker: Rc::default(),
            };
            let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
            let mut runner = menu_runtime_runner(probe.clone());
            let declarations = collect_scene_declarations(&app).unwrap();
            let slots = runner.create_slots(&mut app, declarations).unwrap();
            Self {
                app,
                probe,
                runner,
                slots,
                state: RunnerLoopState::new(),
            }
        }

        fn cycle(&mut self) -> Duration {
            ApplicationRunner::run_cycle(
                self.runner.backend.as_mut(),
                &mut self.app,
                &mut self.slots,
                &mut self.state,
            )
            .unwrap()
            .expect("the application keeps running")
        }

        /// Run until the runner decides to wait for a wake.
        fn settle(&mut self) {
            for _ in 0..10 {
                if self.cycle() == PARKED_WAIT {
                    return;
                }
            }
            panic!("the runner never became idle");
        }

        fn wakes(&self) -> usize {
            self.probe.borrow().wakes.lock().unwrap().len()
        }

        fn queue(&self, event: Event) {
            self.probe.borrow_mut().queued_events.push_back(event);
        }
    }

    #[test]
    fn idle_runner_waits_for_a_wake() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        assert_eq!(idle.cycle(), PARKED_WAIT, "it stays idle");
        assert_eq!(idle.wakes(), 0);

        // Nothing could end a long wait.
        let mut unwakeable = IdleFixture::new();
        unwakeable.probe.borrow_mut().no_waker = true;
        for _ in 0..10 {
            assert!(unwakeable.cycle() <= PRESENT_INTERVAL);
        }
    }

    #[derive(Clone, Default)]
    struct HeadlessApp {
        wakers: Rc<Cell<usize>>,
    }

    impl ApplicationState for HeadlessApp {
        fn states(&self) -> Vec<&dyn Listenable> {
            Vec::new()
        }
    }

    impl Application for HeadlessApp {
        fn scenes(&self) -> impl Scene {
            ()
        }

        fn exit_when_all_windows_closed(&self) -> bool {
            false
        }

        fn on_waker_changed(&mut self, _waker: ApplicationWaker) {
            self.wakers.set(self.wakers.get() + 1);
        }
    }

    fn headless_cycle(
        runner: &mut ApplicationRunner,
        app: &mut HeadlessApp,
        slots: &mut Vec<WindowSlot<HeadlessApp>>,
        state: &mut RunnerLoopState,
    ) -> Duration {
        ApplicationRunner::run_cycle(runner.backend.as_mut(), app, slots, state)
            .unwrap()
            .expect("the application keeps running")
    }

    #[test]
    fn a_runner_without_a_window_waits_for_a_wake() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let run = |backend_waker: bool| {
            let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe {
                backend_waker,
                ..Default::default()
            }));
            let mut app = HeadlessApp::default();
            let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
                probe: probe.clone(),
                next_window: 0,
                negotiated_size: None,
            }));
            let declarations = collect_scene_declarations(&app).unwrap();
            let slots = runner.create_slots(&mut app, declarations).unwrap();
            assert!(slots.is_empty());
            (probe, app, runner, slots, RunnerLoopState::new())
        };

        // With a waker of its own, the backend ends the wait instead of
        // the runner going round every 16 ms without a window.
        let (probe, mut app, mut runner, mut slots, mut state) = run(true);
        for _ in 0..10 {
            if headless_cycle(&mut runner, &mut app, &mut slots, &mut state) == PARKED_WAIT {
                break;
            }
        }
        assert_eq!(
            headless_cycle(&mut runner, &mut app, &mut slots, &mut state),
            PARKED_WAIT,
            "it stays idle without a window"
        );
        assert!(state.parked.is_some());
        assert_eq!(app.wakers.get(), 1, "its waker is told once");
        assert_eq!(probe.borrow().wakes.lock().unwrap().len(), 0);
        crate::activity::wake_application();
        assert_eq!(
            probe.borrow().wakes.lock().unwrap().as_slice(),
            [usize::MAX],
            "the wake ends the wait"
        );
        headless_cycle(&mut runner, &mut app, &mut slots, &mut state);
        assert_eq!(
            headless_cycle(&mut runner, &mut app, &mut slots, &mut state),
            PARKED_WAIT,
            "it parks again after the wake"
        );
        assert_eq!(
            probe.borrow().wakes.lock().unwrap().len(),
            1,
            "no further wake is needed to stay idle"
        );

        // Without one, nothing could end a long wait, so it keeps ticking.
        let (_probe, mut app, mut runner, mut slots, mut state) = run(false);
        for _ in 0..10 {
            assert_eq!(
                headless_cycle(&mut runner, &mut app, &mut slots, &mut state),
                IDLE_TICK,
                "it goes round every 16 ms"
            );
        }
        assert!(state.parked.is_none());
        assert_eq!(app.wakers.get(), 0);
    }

    #[test]
    fn a_native_loop_is_told_how_long_nothing_is_due() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        // The loop of the test gives up after some ticks.
        let rest = || {
            let mut app = IdleApp {
                label: crate::state::State::new("one".into()),
                presses: Rc::new(Cell::new(0)),
                platform_waker: Rc::default(),
            };
            let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe {
                native_drive: true,
                ..EnvironmentRunnerProbe::default()
            }));
            let mut runner = menu_runtime_runner(probe.clone());
            assert!(runner.run(&mut app).is_err());
            probe.borrow().native_delay.unwrap()
        };
        assert_eq!(rest(), Duration::MAX);

        let minute = Duration::from_secs(60);
        let _timer = crate::after(minute, || {});
        let wait = rest();
        assert!(wait > PARKED_WAIT && wait <= minute, "{wait:?}");
    }

    #[test]
    fn changes_wake_an_idle_runner_and_get_a_follow_up_cycle() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();

        idle.settle();
        let presents = idle.probe.borrow().presents[0].len();
        idle.app.label.set("two".into());
        assert_eq!(idle.wakes(), 1);
        idle.cycle();
        assert_eq!(idle.probe.borrow().presents[0].len(), presents + 1);

        idle.settle();
        crate::activity::wake_application();
        crate::activity::wake_application();
        assert_eq!(idle.wakes(), 2, "one wake ends the wait");
        assert_eq!(idle.cycle(), IDLE_TICK, "the change may be newer");
        assert_eq!(idle.cycle(), PARKED_WAIT);

        command::dismiss_window("missing");
        assert_eq!(idle.wakes(), 3);
        idle.settle();

        // The handle given to the application counts as a change as well.
        let waker = idle.app.platform_waker.borrow().clone().unwrap();
        waker.wake();
        assert_eq!(idle.cycle(), IDLE_TICK);
        assert_eq!(idle.cycle(), PARKED_WAIT);

        struct NoClipboard;
        impl crate::clipboard::ClipboardProvider for NoClipboard {
            fn read_text(
                &self,
            ) -> core::result::Result<Option<String>, crate::clipboard::ClipboardError>
            {
                Ok(None)
            }
            fn write_text(
                &self,
                _: &str,
            ) -> core::result::Result<(), crate::clipboard::ClipboardError> {
                Ok(())
            }
        }
        let clipboard = crate::clipboard::TextClipboard::new(NoClipboard);
        drop(clipboard.write_text("x".repeat(crate::clipboard::MAX_TEXT_BYTES + 1)));
        assert_eq!(idle.cycle(), IDLE_TICK, "a finished handle is reported");
    }

    #[test]
    fn timers_bound_the_wait_and_run_in_the_cycle_that_draws_their_changes() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        let presents = idle.probe.borrow().presents[0].len();

        let label = idle.app.label.clone();
        let interval = Duration::from_millis(60);
        let mut count = 0;
        let timer = crate::every(interval, move || {
            count += 1;
            label.set(alloc::format!("{count}"));
        });
        assert_eq!(idle.wakes(), 1, "a wait in progress is too long");
        assert_eq!(idle.cycle(), IDLE_TICK);
        let wait = idle.cycle();
        assert!(wait <= interval && wait > IDLE_TICK, "{wait:?}");
        assert!(idle.state.parked.is_some(), "events still end the wait");
        assert_eq!(idle.app.label.get(), "one");

        std::thread::sleep(interval);
        idle.cycle();
        assert_eq!(idle.app.label.get(), "1");
        assert_eq!(idle.probe.borrow().presents[0].len(), presents + 1);

        drop(timer);
        idle.settle();
    }

    #[test]
    fn an_owned_tick_tells_how_long_the_page_can_rest() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let app = IdleApp {
            label: crate::state::State::new("one".into()),
            presses: Rc::new(Cell::new(0)),
            platform_waker: Rc::default(),
        };
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let runner = menu_runtime_runner(probe.clone());
        let mut tick = runner.into_tick(app.clone()).unwrap();
        let mut rest = || {
            (0..10)
                .filter_map(|_| tick().unwrap())
                .find(|wait| *wait > PRESENT_INTERVAL)
                .expect("the runner never became idle")
        };
        assert_eq!(rest(), Duration::MAX);

        let minute = Duration::from_secs(60);
        let timer = crate::after(minute, || {});
        let wait = rest();
        assert!(wait > PARKED_WAIT && wait <= minute, "{wait:?}");
        drop(timer);
        assert_eq!(rest(), Duration::MAX);

        let presents = probe.borrow().presents[0].len();
        app.label.set("two".into());
        assert_eq!(rest(), Duration::MAX);
        assert_eq!(probe.borrow().presents[0].len(), presents + 1);
    }

    #[test]
    fn a_granted_frame_that_nothing_needs_ends_no_rest() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        idle.slots[0].frame_pacing_enabled = true;
        idle.slots[0].frame_ready = false;
        idle.slots[0].frame_request_outstanding = true;
        let grant = || Event::FrameReady {
            presentation_time_ns: 1,
        };
        idle.queue(grant());
        assert_eq!(idle.cycle(), PARKED_WAIT);
        assert!(idle.slots[0].frame_ready);

        // One that something waits for draws it.
        idle.slots[0].frame_ready = false;
        idle.slots[0].frame_request_outstanding = true;
        idle.app.label.set("two".into());
        idle.settle();
        assert!(idle.slots[0].wants_frame());
        let presents = idle.probe.borrow().presents[0].len();
        idle.queue(grant());
        idle.cycle();
        assert_eq!(idle.probe.borrow().presents[0].len(), presents + 1);
    }

    #[test]
    fn completion_callbacks_run_on_the_runner() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        let owner = idle.slots[0].context.window_id;
        let dialog = crate::file_dialog::FileDialog::new(crate::file_dialog::FileDialogMode::Open)
            .show(owner);
        let label = idle.app.label.clone();
        dialog.on_complete(move |result| {
            assert_eq!(result, Ok(crate::file_dialog::FileDialogOutcome::Cancelled));
            label.set("cancelled".into());
        });
        idle.cycle();
        assert_eq!(idle.app.label.get(), "one");
        dialog.cancel();
        idle.settle();
        assert_eq!(idle.app.label.get(), "cancelled");
        assert_eq!(dialog.take_result(), None);
    }

    #[test]
    fn unfinished_work_keeps_the_idle_tick() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();

        idle.probe.borrow_mut().pending_work = true;
        assert_eq!(idle.cycle(), IDLE_TICK);
        idle.probe.borrow_mut().pending_work = false;
        assert_eq!(idle.cycle(), PARKED_WAIT);

        idle.slots[0].menu_sync.published_json = Some("stale".into());
        assert!(idle.slots[0].has_pending_work());
        idle.settle();

        let owner = idle.slots[0].context.window_id;
        let dialog = crate::file_dialog::FileDialog::new(crate::file_dialog::FileDialogMode::Open)
            .show(owner);
        assert_eq!(idle.cycle(), IDLE_TICK);
        assert_eq!(idle.cycle(), IDLE_TICK, "the session is polled");
        dialog.cancel();
        idle.settle();
        assert!(dialog.is_finished());
    }

    #[test]
    fn a_suspended_window_with_undrawn_changes_is_idle() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        let presents = idle.probe.borrow().presents[0].len();

        idle.queue(Event::WindowSuspendedChanged { suspended: true });
        idle.cycle();
        idle.app.label.set("hidden".into());
        idle.settle();
        assert!(idle.slots[0].pipeline.has_dirty());
        assert_eq!(idle.probe.borrow().presents[0].len(), presents);

        idle.queue(Event::WindowSuspendedChanged { suspended: false });
        idle.cycle();
        assert_eq!(idle.probe.borrow().presents[0].len(), presents + 1);

        // Neither is one whose frame the compositor has not granted yet.
        idle.settle();
        idle.slots[0].frame_pacing_enabled = true;
        idle.slots[0].frame_ready = false;
        idle.app.label.set("waiting".into());
        idle.settle();
        assert!(idle.slots[0].pipeline.has_dirty());
    }

    #[test]
    fn presenting_again_after_an_expose_repaints_even_without_a_suspension() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        let presents = idle.probe.borrow().presents[0].len();

        // The surface may have lost its contents while it was exposed, so
        // an expose repaints even though nothing was suspended.
        idle.queue(Event::Exposed);
        idle.cycle();
        assert_eq!(idle.probe.borrow().presents[0].len(), presents + 1);
    }

    #[test]
    fn what_begins_to_move_after_a_long_wait_is_not_there_at_once() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        idle.slots[0].visual_animation_tick = Instant::now()
            .checked_sub(Duration::from_secs(5))
            .expect("the monotonic clock started earlier");
        idle.queue(Event::Mouse(MouseEvent::ButtonPressed {
            button: crate::event::MouseButton::Left,
            click_count: 1,
            x: 60.0,
            y: 40.0,
        }));
        idle.cycle();
        assert!(idle.slots[0].pipeline.has_visual_animation());
    }

    #[test]
    fn a_held_button_does_not_repeat_for_the_time_spent_idle() {
        use crate::event::{TouchChange, TouchFrame, TouchPhase};
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        let long_ago = Instant::now()
            .checked_sub(Duration::from_secs(5))
            .expect("the monotonic clock started earlier");
        idle.slots[0].animation_tick = long_ago;

        let touch = |phase| {
            Event::TouchFrame(TouchFrame {
                seat_id: 1,
                serial: 1,
                time_ns: 1,
                changes: vec![TouchChange {
                    seat_id: 1,
                    serial: 1,
                    time_ns: 1,
                    id: 7,
                    phase,
                    x: 60.0,
                    y: 40.0,
                    pressure: None,
                    touch_major: None,
                }],
            })
        };
        idle.queue(touch(TouchPhase::Down));
        idle.cycle();
        assert!(idle.slots[0].pipeline.has_interaction_animation());
        assert_eq!(idle.app.presses.get(), 1, "only the press itself");
        for _ in 0..5 {
            assert!(idle.cycle() <= PRESENT_INTERVAL, "the repeat is timed");
        }

        // Time that passes while it is held still counts.
        idle.slots[0].animation_tick = long_ago;
        idle.cycle();
        assert!(idle.app.presses.get() > 1);
        // The button has time to spring back.
        idle.slots[0].visual_animation_tick = long_ago;
        idle.queue(touch(TouchPhase::Up));
        idle.settle();
    }

    #[test]
    fn motion_metadata_sync_is_batched_but_contact_boundaries_are_immediate() {
        use crate::event::{TouchChange, TouchFrame, TouchPhase};
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let (mut app, _) = menu_runtime_app();
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut runner = menu_runtime_runner(probe.clone());
        let declarations = collect_scene_declarations(&app).unwrap();
        let mut slots = runner.create_slots(&mut app, declarations).unwrap();
        let slot = &mut slots[0];
        let touch = |serial, phase| {
            Event::TouchFrame(TouchFrame {
                seat_id: 0,
                serial,
                time_ns: serial * 1_000_000,
                changes: vec![TouchChange {
                    seat_id: 0,
                    serial,
                    time_ns: serial * 1_000_000,
                    id: 7,
                    phase,
                    x: 10.0,
                    y: 10.0,
                    pressure: None,
                    touch_major: None,
                }],
            })
        };
        let mut expected = probe.borrow().text_input_syncs[0];
        for (event, boundary) in [
            (touch(1, TouchPhase::Down), true),
            (touch(2, TouchPhase::Move), false),
            (touch(3, TouchPhase::Move), false),
            (touch(4, TouchPhase::Up), true),
            (touch(5, TouchPhase::Down), true),
            (touch(6, TouchPhase::Cancel), true),
            (Event::Mouse(MouseEvent::Moved { x: 20.0, y: 10.0 }), false),
            (
                Event::Mouse(MouseEvent::ButtonReleased {
                    button: crate::event::MouseButton::Left,
                    click_count: 1,
                    x: 20.0,
                    y: 10.0,
                }),
                true,
            ),
        ] {
            handle_window_event(&mut app, slot, event, &mut Vec::new()).unwrap();
            expected += usize::from(boundary);
            assert_eq!(probe.borrow().text_input_syncs[0], expected);
        }
        // This is the same refresh the runner performs after draining input.
        sync_text_input(slot.window.as_mut(), &mut slot.pipeline);
        assert_eq!(probe.borrow().text_input_syncs[0], expected + 1);
    }

    #[test]
    fn declarative_menu_sync_updates_enabled_state_and_identical_json_callbacks() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let (mut app, received) = menu_runtime_app();
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut runner = menu_runtime_runner(probe.clone());
        let declarations = collect_scene_declarations(&app).unwrap();
        let mut slots = runner.create_slots(&mut app, declarations).unwrap();
        let render_probe = Rc::new(RefCell::new(RenderProbe::default()));
        slots[0]
            .pipeline
            .set_paint_backend(Box::new(FailingPaintBackend(render_probe.clone())));
        for slot in &mut slots {
            present_window(&mut app, slot).unwrap();
        }
        assert_eq!(probe.borrow().menu_updates[0].len(), 1);
        assert!(probe.borrow().menu_updates[0][0].contains("\"title\":\"Undo\",\"enabled\":false"));

        let window_id = slots[0].window.surface_id();
        handle_window_event(
            &mut app,
            &mut slots[0],
            Event::MenuItemActivated {
                window_id,
                menu_item_id: "rotate".into(),
            },
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            (0, 1)
        );
        assert!(slots[0].pipeline.has_dirty());
        assert!(!slots[1].pipeline.has_dirty());
        assert_eq!(
            present_window(&mut app, &mut slots[0]).unwrap(),
            Presentation::Idle
        );
        assert_eq!(
            render_probe.borrow().presented,
            1,
            "menu-only rebuild needs no frame"
        );
        assert_eq!(probe.borrow().menu_updates[0].len(), 2);
        assert_eq!(probe.borrow().menu_updates[1].len(), 1);
        assert!(probe.borrow().menu_updates[0][1].contains("\"title\":\"Undo\",\"enabled\":true"));

        // Only a captured snapshot changes; the JSON remains byte-for-byte equal.
        app.documents[0].update(|document| document.revision = 7);
        assert_eq!(
            present_window(&mut app, &mut slots[0]).unwrap(),
            Presentation::Idle
        );
        assert_eq!(probe.borrow().menu_updates[0].len(), 2);
        assert!(menu_model::invoke_menu_callback(window_id, "undo"));
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            (0, 7)
        );
        let close_ids = slots
            .iter()
            .map(|slot| slot.context.window_id)
            .collect::<Vec<_>>();
        remove_closed_slots(&mut slots, &close_ids);
    }

    #[test]
    fn declarative_menu_sync_removes_readds_and_isolates_windows() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let (mut app, received) = menu_runtime_app();
        // Main deliberately does not register disabled menu commands.
        for document in &app.documents {
            document.update(|snapshot| snapshot.can_undo = true);
        }
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut runner = menu_runtime_runner(probe.clone());
        let declarations = collect_scene_declarations(&app).unwrap();
        let mut slots = runner.create_slots(&mut app, declarations).unwrap();
        let first = slots[0].window.surface_id();
        let second = slots[1].window.surface_id();
        app.documents[0].update(|document| document.removed = true);
        present_window(&mut app, &mut slots[0]).unwrap();
        assert_eq!(probe.borrow().menu_updates[0].last().unwrap(), "");
        assert_eq!(probe.borrow().menu_updates[1].len(), 1);
        assert!(!menu_model::invoke_menu_callback(first, "undo"));
        assert!(menu_model::invoke_menu_callback(second, "undo"));
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            (1, 0)
        );

        app.documents[0].update(|document| {
            document.removed = false;
            document.revision = 8;
        });
        present_window(&mut app, &mut slots[0]).unwrap();
        assert_eq!(probe.borrow().menu_updates[0].len(), 3);
        assert!(menu_model::invoke_menu_callback(first, "undo"));
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            (0, 8)
        );
        let second_close = slots[1].context.window_id;
        remove_closed_slots(&mut slots, &[second_close]);
        assert!(!menu_model::invoke_menu_callback(second, "undo"));
        assert_eq!(slots.len(), 1);
        let first_close = slots[0].context.window_id;
        remove_closed_slots(&mut slots, &[first_close]);
        assert!(!menu_model::invoke_menu_callback(first, "undo"));
    }

    #[test]
    fn declarative_menu_sync_retries_initial_updates_and_removal_without_dirty_frames() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let (mut app, _received) = menu_runtime_app();
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        probe.borrow_mut().menu_failures_remaining[0] = 2;
        let mut runner = menu_runtime_runner(probe.clone());
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slots = vec![runner.create_slot(&mut app, declaration, true).unwrap()];
        present_window(&mut app, &mut slots[0]).unwrap();
        assert!(!slots[0].pipeline.has_dirty());
        assert_eq!(probe.borrow().menu_updates[0].len(), 2);
        let mut loop_state = RunnerLoopState::new();
        ApplicationRunner::run_cycle(
            runner.backend.as_mut(),
            &mut app,
            &mut slots,
            &mut loop_state,
        )
        .unwrap();
        assert_eq!(probe.borrow().menu_updates[0].len(), 3);
        ApplicationRunner::run_cycle(
            runner.backend.as_mut(),
            &mut app,
            &mut slots,
            &mut loop_state,
        )
        .unwrap();
        assert_eq!(
            probe.borrow().menu_updates[0].len(),
            3,
            "successful retry stops IPC"
        );

        probe.borrow_mut().menu_failures_remaining[0] = 1;
        app.documents[0].update(|document| document.can_undo = true);
        present_window(&mut app, &mut slots[0]).unwrap();
        assert!(!slots[0].pipeline.has_dirty());
        ApplicationRunner::run_cycle(
            runner.backend.as_mut(),
            &mut app,
            &mut slots,
            &mut loop_state,
        )
        .unwrap();
        assert_eq!(probe.borrow().menu_updates[0].len(), 5);
        assert_eq!(
            probe.borrow().menu_updates[0][3],
            probe.borrow().menu_updates[0][4]
        );

        probe.borrow_mut().menu_failures_remaining[0] = 1;
        app.documents[0].update(|document| document.removed = true);
        present_window(&mut app, &mut slots[0]).unwrap();
        assert!(!menu_model::invoke_menu_callback(
            slots[0].window.surface_id(),
            "undo"
        ));
        ApplicationRunner::run_cycle(
            runner.backend.as_mut(),
            &mut app,
            &mut slots,
            &mut loop_state,
        )
        .unwrap();
        assert_eq!(
            &probe.borrow().menu_updates[0][5..],
            &[String::new(), String::new()]
        );
        let close = slots[0].context.window_id;
        remove_closed_slots(&mut slots, &[close]);
    }

    #[test]
    fn declarative_menu_sync_replaces_failed_updates_with_the_latest_model() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let (mut app, _received) = menu_runtime_app();
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        probe.borrow_mut().menu_failures_remaining[0] = 1;
        let mut runner = menu_runtime_runner(probe.clone());
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slots = vec![runner.create_slot(&mut app, declaration, true).unwrap()];
        // Creation included a menu, but its explicit publication failed. A
        // removal before the first successful sync must still reach the server.
        app.documents[0].update(|document| document.removed = true);
        present_window(&mut app, &mut slots[0]).unwrap();
        assert_eq!(probe.borrow().menu_updates[0].len(), 2);
        assert_eq!(probe.borrow().menu_updates[0][1], "");

        app.documents[0].update(|document| document.removed = false);
        present_window(&mut app, &mut slots[0]).unwrap();
        probe.borrow_mut().menu_failures_remaining[0] = 1;
        app.documents[0].update(|document| document.can_undo = true);
        present_window(&mut app, &mut slots[0]).unwrap();
        // Reverting the failed update cannot assume the old menu is still on
        // the server. Publish the current model, not a cached retry payload.
        app.documents[0].update(|document| document.can_undo = false);
        present_window(&mut app, &mut slots[0]).unwrap();
        assert_eq!(probe.borrow().menu_updates[0].len(), 5);
        assert_eq!(
            probe.borrow().menu_updates[0][4],
            probe.borrow().menu_updates[0][2]
        );
        let mut loop_state = RunnerLoopState::new();
        ApplicationRunner::run_cycle(
            runner.backend.as_mut(),
            &mut app,
            &mut slots,
            &mut loop_state,
        )
        .unwrap();
        assert_eq!(probe.borrow().menu_updates[0].len(), 5);
        let close = slots[0].context.window_id;
        remove_closed_slots(&mut slots, &[close]);
    }

    #[derive(Clone)]
    struct EnvironmentRunnerApp {
        hook_count: Rc<Cell<usize>>,
        observed: Rc<Cell<Option<InputEnvironment>>>,
    }

    impl Application for EnvironmentRunnerApp {
        fn scenes(&self) -> impl Scene {
            (
                Window::new("One", Text::new("One"))
                    .scene_key("one")
                    .size(Size::new(180.0, 120.0)),
                Window::new("Two", Text::new("Two"))
                    .scene_key("two")
                    .size(Size::new(180.0, 120.0)),
            )
        }

        fn on_input_environment_changed(&mut self, environment: InputEnvironment) {
            self.hook_count.set(self.hook_count.get() + 1);
            self.observed.set(Some(environment));
        }

        fn init(&mut self) {
            crate::open_window("two");
        }
    }

    impl View for EnvironmentRunnerApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("Runner").create_element()
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[derive(Clone)]
    struct SceneContractApp {
        keys: [&'static str; 2],
        launch: [bool; 2],
        created: Rc<RefCell<Vec<WindowContext>>>,
        close_requests: Rc<Cell<usize>>,
        shutdowns: Rc<Cell<usize>>,
    }

    impl SceneContractApp {
        fn new(launch: [bool; 2]) -> Self {
            Self {
                keys: ["one", "two"],
                launch,
                created: Rc::new(RefCell::new(Vec::new())),
                close_requests: Rc::new(Cell::new(0)),
                shutdowns: Rc::new(Cell::new(0)),
            }
        }
    }

    impl Application for SceneContractApp {
        fn scenes(&self) -> impl Scene {
            (
                Window::new("One", Text::new("One"))
                    .scene_key(self.keys[0])
                    .open_at_launch(self.launch[0]),
                Window::new("Two", Text::new("Two"))
                    .scene_key(self.keys[1])
                    .open_at_launch(self.launch[1]),
            )
        }

        fn on_window_created(&mut self, ctx: &WindowContext, _window: &mut dyn PlatformWindow) {
            self.created.borrow_mut().push(ctx.clone());
            crate::dismiss_window(ctx.scene_key.clone());
        }

        fn on_window_close_requested(&mut self, _ctx: &WindowContext) -> bool {
            self.close_requests.set(self.close_requests.get() + 1);
            false
        }

        fn on_shutdown(&mut self) {
            self.shutdowns.set(self.shutdowns.get() + 1);
        }
    }

    impl View for SceneContractApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("Scene contract").create_element()
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn scene_contract_runner() -> ApplicationRunner {
        ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: Rc::new(RefCell::new(EnvironmentRunnerProbe::default())),
            next_window: 0,
            negotiated_size: None,
        }))
    }

    #[test]
    fn a_window_that_remembers_its_frame_is_created_with_its_key() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = SceneContractApp::new([true, true]);
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut runner = menu_runtime_runner(probe.clone());
        let declare = |window: Window<Text>| WindowDeclaration {
            key: SceneWindowKey::main(),
            view: Box::new(window),
            opens_at_launch: true,
        };
        let window = Window::new("Window", Text::new("Text"));
        let windows = vec![
            declare(window.clone()),
            declare(window.clone().remember_frame("notes")),
        ];
        runner.create_slots(&mut app, windows).unwrap();
        assert_eq!(probe.borrow().remembered, ["notes"]);
    }

    #[test]
    fn attention_and_notifications_reach_the_platform() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        command::request_attention("idle");
        command::request_attention("another");
        let shown = crate::notification::Notification::new("Done").show();
        idle.cycle();
        assert_eq!(idle.probe.borrow().attention, [0]);
        // The test platform has none.
        assert!(matches!(
            shown.take_result(),
            Some(Err(crate::notification::NotificationError::Unsupported(_)))
        ));
        idle.settle();
        assert_eq!(idle.probe.borrow().attention, [0]);
    }

    #[test]
    fn files_from_outside_are_handled_after_the_events() {
        use crate::file_drop::{DroppedFile, DroppedFiles, FileDrag};
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut idle = IdleFixture::new();
        idle.settle();
        let files = DroppedFiles::new([DroppedFile::unnamed("")]);
        let at = crate::geometry::Point::new(5.0, 5.0);
        idle.probe.borrow_mut().file_drags = [
            FileDrag::Moved {
                files: files.clone(),
                at,
            },
            FileDrag::Dropped { files, at },
        ]
        .into();
        assert!(idle.cycle() < PARKED_WAIT);
        assert!(idle.probe.borrow().file_drags.is_empty());
        idle.settle();
    }

    #[test]
    fn scene_contract_launch_opens_only_the_first_eligible_declaration() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        for (launch, expected) in [
            ([true, true], Some("one")),
            ([false, true], Some("two")),
            ([false, false], None),
        ] {
            let mut app = SceneContractApp::new(launch);
            scene_contract_runner()
                .run(&mut app)
                .expect("deterministic scene runner");
            let created = app.created.borrow();
            assert_eq!(created.len(), usize::from(expected.is_some()));
            assert_eq!(created.first().map(|ctx| ctx.scene_key.as_str()), expected);
            assert!(created.iter().all(|ctx| ctx.is_primary));
            assert_eq!(
                app.close_requests.get(),
                0,
                "programmatic dismissal bypasses veto"
            );
            assert_eq!(app.shutdowns.get(), 1);
        }
    }

    #[test]
    fn owned_tick_selects_launch_scene_and_shuts_down_only_once() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        for (launch, expected) in [
            ([true, true], Some("one")),
            ([false, true], Some("two")),
            ([false, false], None),
        ] {
            let app = SceneContractApp::new(launch);
            let observed = app.clone();
            let mut tick = scene_contract_runner().into_tick(app).unwrap();
            assert_eq!(observed.shutdowns.get(), 0);
            assert_eq!(
                observed
                    .created
                    .borrow()
                    .first()
                    .map(|ctx| ctx.scene_key.as_str()),
                expected
            );
            // This application's idle hook dismisses its window; empty scenes
            // terminate on the same first tick without ever blocking.
            assert!(tick().unwrap().is_none());
            assert_eq!(observed.shutdowns.get(), 1);
            assert!(tick().unwrap().is_none());
            assert_eq!(observed.shutdowns.get(), 1);
        }
    }

    #[test]
    fn owned_tick_rejects_duplicate_scenes_before_creating_windows() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = SceneContractApp::new([true, true]);
        app.keys = ["same", "same"];
        let observed = app.clone();
        assert!(matches!(
            scene_contract_runner().into_tick(app),
            Err(Error::DuplicateSceneWindowKey)
        ));
        assert!(observed.created.borrow().is_empty());
        assert_eq!(observed.shutdowns.get(), 0);
    }

    #[test]
    fn scene_contract_duplicate_keys_fail_before_window_creation() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = SceneContractApp::new([true, true]);
        app.keys = ["same", "same"];
        assert!(matches!(
            scene_contract_runner().run(&mut app),
            Err(Error::DuplicateSceneWindowKey)
        ));
        assert!(app.created.borrow().is_empty());
        assert_eq!(
            app.shutdowns.get(),
            0,
            "error return is not normal shutdown"
        );
    }

    #[test]
    fn scene_contract_commands_reuse_create_and_dismiss_all_matching_instances() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = SceneContractApp::new([false, false]);
        let mut runner = scene_contract_runner();
        let mut slots = Vec::new();
        crate::open_window("missing");
        crate::open_new_window("missing");
        runner
            .handle_application_commands(&mut app, &mut slots)
            .expect("unknown keys are no-ops");
        assert!(slots.is_empty());

        crate::open_window("one");
        crate::open_window("one");
        crate::open_new_window("one");
        runner
            .handle_application_commands(&mut app, &mut slots)
            .expect("open instances");
        assert_eq!(slots.len(), 2);
        assert_ne!(slots[0].context.window_id, slots[1].context.window_id);
        assert_ne!(slots[0].context.pipeline_id, slots[1].context.pipeline_id);
        assert!(slots[0].context.is_primary);
        assert!(!slots[1].context.is_primary);

        let mut close_ids = Vec::new();
        assert!(!handle_window_close_request(
            &mut app,
            &mut slots[0],
            &mut close_ids
        ));
        assert!(close_ids.is_empty());
        crate::dismiss_window("one");
        runner
            .handle_application_commands(&mut app, &mut slots)
            .expect("dismiss all instances");
        assert!(slots.is_empty());
        assert_eq!(
            app.close_requests.get(),
            1,
            "dismissal must not call the veto hook"
        );
    }

    #[test]
    fn scene_contract_window_group_owns_key_and_launch_policy() {
        let mut builder = SceneBuilder::new();
        crate::scene::WindowGroup::new(
            "group",
            Window::new("Wrapped", Text::new("Content"))
                .scene_key("ignored")
                .open_at_launch(false),
        )
        .build(&mut builder);
        let declarations = builder.into_declarations();
        assert_eq!(declarations.len(), 1);
        assert_eq!(declarations[0].key.as_str(), "group");
        assert!(declarations[0].opens_at_launch);
    }

    #[test]
    fn input_environment_event_rebuilds_and_presents_both_open_windows() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let hook_count = Rc::new(Cell::new(0));
        let observed = Rc::new(Cell::new(None));
        let mut app = EnvironmentRunnerApp {
            hook_count: hook_count.clone(),
            observed: observed.clone(),
        };
        let backend = EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        };

        ApplicationRunner::new(Box::new(backend))
            .run(&mut app)
            .expect("runner should exit after both deterministic quit events");

        let probe_snapshot = probe.borrow();
        assert_eq!(
            hook_count.get(),
            1,
            "presents={:?} polls={:?} environment_emitted={}",
            [
                probe_snapshot.presents[0].len(),
                probe_snapshot.presents[1].len(),
            ],
            probe_snapshot.poll_calls,
            probe_snapshot.environment_emitted,
        );
        assert_eq!(
            observed.get().map(InputEnvironment::interaction_mode),
            Some(crate::InteractionMode::Touch)
        );
        for presents in &probe_snapshot.presents {
            assert!(presents.len() >= 2);
            assert_eq!(
                presents[0].interaction_mode(),
                crate::InteractionMode::Pointer
            );
            assert!(
                presents
                    .iter()
                    .skip(1)
                    .any(|environment| environment.interaction_mode()
                        == crate::InteractionMode::Touch)
            );
        }
    }

    #[test]
    fn native_driver_renders_and_creates_secondary_windows_inside_callbacks_without_pumping() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe {
            native_drive: true,
            ..Default::default()
        }));
        let hook_count = Rc::new(Cell::new(0));
        let mut app = EnvironmentRunnerApp {
            hook_count: hook_count.clone(),
            observed: Rc::new(Cell::new(None)),
        };
        ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }))
        .run(&mut app)
        .unwrap();
        let probe = probe.borrow();
        assert!(probe.native_ticks >= 3);
        assert_eq!(
            probe.wait_calls, 0,
            "native callbacks must not enter the polling pump"
        );
        assert_eq!(
            probe.native_created,
            [1],
            "scene commands must use the callback's active backend"
        );
        assert_eq!(hook_count.get(), 1);
        assert!(probe.presents.iter().all(|frames| {
            frames
                .iter()
                .any(|environment| environment.interaction_mode() == crate::InteractionMode::Touch)
        }));
    }

    #[test]
    fn negotiated_platform_size_is_used_for_the_first_present() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut app = EnvironmentRunnerApp {
            hook_count: Rc::new(Cell::new(0)),
            observed: Rc::new(Cell::new(None)),
        };
        let backend = EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: Some(Size::new(320.0, 240.0)),
        };

        ApplicationRunner::new(Box::new(backend))
            .run(&mut app)
            .expect("runner should present negotiated windows before quitting");

        let probe = probe.borrow();
        for sizes in &probe.present_sizes {
            assert_eq!(sizes.first().copied(), Some((320, 240)));
        }
    }

    #[derive(Clone)]
    struct SyncResizeApp {
        sizes: Rc<Cell<[Size; 2]>>,
    }

    impl Application for SyncResizeApp {
        fn scenes(&self) -> impl Scene {
            (
                Window::new("Home", Text::new("Home")).scene_key("home"),
                Window::new("Controls", Text::new("WS 1  WS 2  WS 3")).scene_key("controls"),
            )
        }

        fn on_window_sync(&mut self, ctx: &WindowContext, window: &mut dyn PlatformWindow) {
            let index = usize::from(ctx.scene_key.as_str() == "controls");
            let size = self.sizes.get()[index];
            if window.size() != size {
                window
                    .resize(size.width as u32, size.height as u32)
                    .unwrap();
            }
        }
    }

    impl View for SyncResizeApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("Managed windows").create_element()
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn application_resizes_update_each_scene_before_present_without_configure_events() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut app = SyncResizeApp {
            sizes: Rc::new(Cell::new([Size::new(320.0, 240.0), Size::new(320.0, 44.0)])),
        };
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declarations = collect_scene_declarations(&app).unwrap();
        let mut slots = runner.create_slots(&mut app, declarations).unwrap();
        for sizes in [
            [Size::new(320.0, 240.0), Size::new(320.0, 44.0)],
            [Size::new(900.0, 600.0), Size::new(900.0, 68.0)],
            [Size::new(480.0, 320.0), Size::new(480.0, 44.0)],
        ] {
            app.sizes.set(sizes);
            for (index, slot) in slots.iter_mut().enumerate() {
                sync_application_window(&mut app, slot);
                assert_eq!(present_window(&mut app, slot).unwrap(), Presentation::Cpu);
                let expected = (sizes[index].width as u32, sizes[index].height as u32);
                assert_eq!(probe.borrow().present_sizes[index].last(), Some(&expected));
                assert!(!slot.pipeline.has_dirty());
                sync_application_window(&mut app, slot);
                assert!(
                    !slot.pipeline.has_dirty(),
                    "an unchanged surface must retain its caches and remain idle"
                );
            }
        }
    }

    #[derive(Clone)]
    struct FramePacingApp {
        suspended_changes: Rc<RefCell<Vec<bool>>>,
    }

    impl Application for FramePacingApp {
        fn scenes(&self) -> impl Scene {
            Window::new("Paced", Text::new("Paced")).size(Size::new(180.0, 120.0))
        }

        fn on_window_suspended_changed(&mut self, _ctx: &WindowContext, suspended: bool) {
            self.suspended_changes.borrow_mut().push(suspended);
        }
    }

    impl View for FramePacingApp {
        fn create_element(&self) -> Box<dyn Element> {
            Text::new("Paced").create_element()
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn runner_coalesces_text_input_scans_after_layout_or_a_withheld_frame() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = FramePacingApp {
            suspended_changes: Rc::new(RefCell::new(Vec::new())),
        };
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slots = vec![runner.create_slot(&mut app, declaration, true).unwrap()];
        let mut state = RunnerLoopState::new();
        let before = probe.borrow().text_input_syncs[0];
        ApplicationRunner::run_cycle(runner.backend.as_mut(), &mut app, &mut slots, &mut state)
            .unwrap();
        assert_eq!(
            probe.borrow().text_input_syncs[0],
            before + 2,
            "input and final layout snapshots must not repeat the same post-layout query"
        );
        let root = slots[0].pipeline.element_tree().root().unwrap().id();
        slots[0]
            .pipeline
            .pipeline_owner_mut()
            .mark_needs_paint(root);
        slots[0].frame_pacing_enabled = true;
        slots[0].frame_ready = false;
        let before = probe.borrow().text_input_syncs[0];
        ApplicationRunner::run_cycle(runner.backend.as_mut(), &mut app, &mut slots, &mut state)
            .unwrap();
        assert!(
            slots[0].pipeline.has_dirty(),
            "withheld frame must not paint"
        );
        assert_eq!(
            probe.borrow().text_input_syncs[0],
            before + 1,
            "input metadata must still publish when paint is withheld"
        );
        let mut close = Vec::new();
        let before = probe.borrow().text_input_syncs[0];
        handle_window_event(
            &mut app,
            &mut slots[0],
            Event::Keyboard(crate::event::KeyEvent::Pressed {
                keycode: crate::event::KeyCode::Tab,
                modifiers: crate::event::KeyModifiers::default(),
            }),
            &mut close,
        )
        .unwrap();
        assert_eq!(
            probe.borrow().text_input_syncs[0],
            before + 1,
            "discrete focus/selection boundaries still synchronize immediately"
        );
    }

    #[test]
    fn fullscreen_configure_confirms_csd_and_resizes_with_one_frame_grant() {
        #[derive(Clone)]
        struct FullscreenApp {
            confirmed: bool,
            resizes: Vec<(bool, u32, u32)>,
        }
        impl Application for FullscreenApp {
            fn scenes(&self) -> impl Scene {
                Window::new("Fullscreen", Text::new("Content")).decorated(!self.confirmed)
            }
            fn on_window_fullscreen_changed(&mut self, _: &WindowContext, fullscreen: bool) {
                self.confirmed = fullscreen;
            }
            fn on_window_resize(&mut self, _: &WindowContext, width: u32, height: u32) {
                self.resizes.push((self.confirmed, width, height));
            }
        }
        impl View for FullscreenApp {
            fn create_element(&self) -> Box<dyn Element> {
                Text::new("Content").create_element()
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = FullscreenApp {
            confirmed: false,
            resizes: Vec::new(),
        };
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: Rc::new(RefCell::new(EnvironmentRunnerProbe::default())),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        for (fullscreen, width, height) in [(true, 1920, 1200), (false, 800, 600), (true, 800, 600)]
        {
            slot.frame_pacing_enabled = true;
            slot.frame_ready = false;
            slot.frame_request_outstanding = true;
            handle_window_event(
                &mut app,
                &mut slot,
                Event::FullscreenConfigure {
                    width,
                    height,
                    fullscreen,
                },
                &mut Vec::new(),
            )
            .unwrap();
            assert_eq!(app.resizes.last(), Some(&(fullscreen, width, height)));
            assert_eq!(
                slot.pipeline.window_size(),
                Size::new(width as f32, height as f32)
            );
            assert!(slot.frame_ready);
            assert!(slot.frame_request_outstanding);
            request_next_frame(&mut slot);
            assert!(!slot.frame_ready);
        }
    }

    #[test]
    fn resize_populates_new_backing_while_an_old_frame_grant_is_pending() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: Rc::new(RefCell::new(EnvironmentRunnerProbe::default())),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        slot.frame_pacing_enabled = true;
        slot.frame_ready = false;
        slot.frame_request_outstanding = true;
        handle_window_event(
            &mut app,
            &mut slot,
            Event::Resize {
                width: 600,
                height: 800,
            },
            &mut Vec::new(),
        )
        .unwrap();
        assert!(slot.frame_ready);
        assert!(slot.frame_request_outstanding);
        assert!(slot.pipeline.has_dirty());
        request_next_frame(&mut slot);
        assert!(!slot.frame_ready, "resize grant must only permit one frame");
    }

    #[test]
    fn native_resize_notifications_update_layout_without_requesting_window_size() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        let mut closed = Vec::new();
        // Drag smaller/larger, then zoom and restore. Several notifications
        // may have been queued before the runner gets control again.
        let sizes = [(500, 300), (780, 640), (640, 480), (1200, 800), (640, 480)];
        for (width, height) in sizes {
            handle_window_event(
                &mut app,
                &mut slot,
                Event::Resize { width, height },
                &mut closed,
            )
            .unwrap();
            assert_eq!(
                present_window(&mut app, &mut slot).unwrap(),
                Presentation::Cpu
            );
            assert_eq!(
                probe.borrow().present_sizes[0].last(),
                Some(&(width, height))
            );
            assert!(!slot.pipeline.has_dirty());
        }
        assert_eq!(probe.borrow().applied_resizes[0], sizes);
        assert!(
            probe.borrow().resize_requests[0].is_empty(),
            "native notifications must not be echoed to the OS"
        );

        handle_window_event(
            &mut app,
            &mut slot,
            Event::Resize {
                width: 0,
                height: 0,
            },
            &mut closed,
        )
        .unwrap();
        assert!(
            !slot.pipeline.has_dirty(),
            "zero-sized minimized windows must not replace the usable layout"
        );

        // An explicit application request still uses the native request path.
        slot.window.resize(900, 600).unwrap();
        assert_eq!(probe.borrow().resize_requests[0], [(900, 600)]);
    }

    #[test]
    fn safe_area_notifications_and_queries_relayout_without_requesting_resize() {
        use crate::geometry::EdgeInsets;
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        probe.borrow_mut().safe_areas[0] = EdgeInsets::only_top(39.);
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        assert_eq!(slot.pipeline.safe_area_insets(), EdgeInsets::only_top(39.));
        let original_size = slot.pipeline.window_size();
        let changed = EdgeInsets::new(47., 0., 49., 21.);
        probe.borrow_mut().safe_areas[0] = changed;
        slot.frame_ready = false;
        handle_window_event(
            &mut app,
            &mut slot,
            Event::SafeAreaChanged { insets: changed },
            &mut Vec::new(),
        )
        .unwrap();
        assert!(slot.frame_ready);
        assert_eq!(slot.pipeline.safe_area_insets(), changed);
        assert_eq!(slot.pipeline.window_size(), original_size);
        probe.borrow_mut().safe_areas[0] = EdgeInsets::ZERO;
        sync_application_window(&mut app, &mut slot);
        assert_eq!(slot.pipeline.safe_area_insets(), EdgeInsets::ZERO);
        assert!(probe.borrow().resize_requests[0].is_empty());
    }

    #[test]
    fn native_size_changes_before_sync_update_rendered_extent_without_an_event() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        present_window(&mut app, &mut slot).unwrap();
        for (width, height) in [(900, 600), (740, 800), (1200, 650), (740, 600)] {
            // Simulate an OS resize before on_window_sync; deliberately do
            // not deliver Event::Resize and do not change size in the hook.
            slot.window.apply_resize(width, height).unwrap();
            slot.frame_ready = false;
            sync_application_window(&mut app, &mut slot);
            assert_eq!(
                slot.pipeline.window_size(),
                Size::new(width as f32, height as f32)
            );
            assert!(slot.frame_ready);
            assert_eq!(
                present_window(&mut app, &mut slot).unwrap(),
                Presentation::Cpu
            );
            assert_eq!(
                probe.borrow().present_sizes[0].last(),
                Some(&(width, height))
            );
            sync_application_window(&mut app, &mut slot);
            assert!(
                !slot.pipeline.has_dirty(),
                "unchanged native size must stay idle"
            );
        }
        assert!(probe.borrow().resize_requests[0].is_empty());
    }

    #[test]
    fn unchanged_scene_resumes_with_a_frame_without_waiting_for_input() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let mut app = RenderFailureApp(Rc::new(RefCell::new(Vec::new())));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: Rc::new(RefCell::new(EnvironmentRunnerProbe::default())),
            next_window: 0,
            negotiated_size: None,
        }));
        let declaration = collect_scene_declarations(&app).unwrap().remove(0);
        let mut slot = runner.create_slot(&mut app, declaration, true).unwrap();
        let probe = Rc::new(RefCell::new(RenderProbe::default()));
        slot.pipeline
            .set_paint_backend(Box::new(FailingPaintBackend(probe.clone())));
        present_window(&mut app, &mut slot).unwrap();
        assert!(!slot.pipeline.has_dirty());
        let mut closed = Vec::new();
        for _ in 0..3 {
            handle_window_event(
                &mut app,
                &mut slot,
                Event::WindowSuspendedChanged { suspended: true },
                &mut closed,
            )
            .unwrap();
            assert!(slot.suspended);
            assert!(!slot.pipeline.has_dirty());
            handle_window_event(
                &mut app,
                &mut slot,
                Event::WindowSuspendedChanged { suspended: false },
                &mut closed,
            )
            .unwrap();
            assert!(!slot.suspended);
            assert!(
                slot.pipeline.has_dirty(),
                "resume must schedule presentation without user input"
            );
            assert_eq!(
                present_window(&mut app, &mut slot).unwrap(),
                Presentation::External
            );
            assert!(!slot.pipeline.has_dirty());
            handle_window_event(
                &mut app,
                &mut slot,
                Event::WindowSuspendedChanged { suspended: false },
                &mut closed,
            )
            .unwrap();
            assert!(
                !slot.pipeline.has_dirty(),
                "duplicate visibility events must remain idle"
            );
        }
        assert_eq!(probe.borrow().presented, 4);
        assert!(probe.borrow().full_damage.iter().all(|full| *full));
    }

    #[test]
    fn compositor_frame_grant_waits_across_suspension_before_presenting() {
        let _environment_guard = install_test_input_environment(InputEnvironment::desktop());
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe {
            frame_pacing: true,
            ..EnvironmentRunnerProbe::default()
        }));
        let suspended_changes = Rc::new(RefCell::new(Vec::new()));
        let mut app = FramePacingApp {
            suspended_changes: suspended_changes.clone(),
        };
        let backend = EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        };

        ApplicationRunner::new(Box::new(backend))
            .run(&mut app)
            .expect("paced runner should resume, present, and quit");

        let probe = probe.borrow();
        assert_eq!(probe.presents[0].len(), 1);
        assert_eq!(probe.frame_requests[0], 2);
        assert!(probe.pacing_waits >= 1);
        assert_eq!(&*suspended_changes.borrow(), &[true, false]);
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

    fn trackpad_moved(delta_x: f32, delta_y: f32, x: f32, y: f32) -> Event {
        Event::Mouse(MouseEvent::Wheel {
            delta_x,
            delta_y,
            x,
            y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        })
    }

    fn relative_motion(dx: f32, dy: f32) -> Event {
        Event::Mouse(MouseEvent::RelativeMotion { dx, dy })
    }

    #[test]
    fn app_loop_coalesces_consecutive_relative_motion_events() {
        let mut pending = None;

        assert!(
            coalesce_relative_motion_for_batch(&mut pending, relative_motion(3.0, -2.0)).is_none()
        );
        assert!(
            coalesce_relative_motion_for_batch(&mut pending, relative_motion(-1.0, 5.0)).is_none()
        );

        assert!(matches!(
            pending.take(),
            Some(Event::Mouse(MouseEvent::RelativeMotion {
                dx: 2.0,
                dy: 3.0
            }))
        ));
    }

    #[test]
    fn app_loop_keeps_relative_motion_ordered_around_other_events() {
        let mut pending = Some(relative_motion(4.0, 1.0));
        let button = Event::Mouse(MouseEvent::ButtonPressed {
            button: crate::event::MouseButton::Left,
            x: 10.0,
            y: 20.0,
            click_count: 1,
        });

        assert!(matches!(
            coalesce_relative_motion_for_batch(&mut pending, button.clone()),
            Some(Event::Mouse(MouseEvent::ButtonPressed { .. }))
        ));
        assert!(matches!(
            pending,
            Some(Event::Mouse(MouseEvent::RelativeMotion {
                dx: 4.0,
                dy: 1.0
            }))
        ));
    }

    #[test]
    fn app_loop_coalesces_consecutive_trackpad_moved_events() {
        let mut pending = None;

        assert!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                trackpad_moved(1.0, 4.0, 10.0, 20.0),
                true,
            )
            .is_none()
        );
        assert!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                trackpad_moved(2.0, 7.0, 30.0, 40.0),
                true,
            )
            .is_none()
        );

        assert!(matches!(
            pending.take(),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_x: 3.0,
                delta_y: 11.0,
                x: 30.0,
                y: 40.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }))
        ));
    }

    #[test]
    fn app_loop_does_not_coalesce_started_ended_or_discrete_wheel() {
        let mut pending = None;

        assert!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                wheel(4.0, WheelPhase::Started, ScrollSource::Trackpad),
                true,
            )
            .is_some()
        );
        assert!(pending.is_none());

        assert!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                trackpad_moved(0.0, 5.0, 10.0, 20.0),
                true,
            )
            .is_none()
        );
        assert!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                wheel(0.0, WheelPhase::Ended, ScrollSource::Trackpad),
                true,
            )
            .is_some()
        );
        assert!(pending.is_some());

        pending = None;
        assert!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                wheel(7.0, WheelPhase::Moved, ScrollSource::Wheel),
                true,
            )
            .is_some()
        );
        assert!(pending.is_none());
    }

    #[test]
    fn app_loop_wheel_coalescing_can_be_disabled() {
        let mut pending = None;

        assert!(matches!(
            coalesce_trackpad_moved_for_batch(
                &mut pending,
                trackpad_moved(1.0, 4.0, 10.0, 20.0),
                false,
            ),
            Some(Event::Mouse(MouseEvent::Wheel {
                delta_x: 1.0,
                delta_y: 4.0,
                x: 10.0,
                y: 20.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }))
        ));
        assert!(pending.is_none());
    }

    #[test]
    fn app_wheel_coalesce_defaults_on_without_a_rate_limit_and_can_be_disabled() {
        assert!(app_wheel_coalesce_setting(None));
        assert!(app_wheel_coalesce_setting(Some("1")));
        assert!(!app_wheel_coalesce_setting(Some("0")));
        assert!(!app_wheel_coalesce_setting(Some("off")));
        assert!(env_flag_enabled("1"));
        assert!(env_flag_enabled("true"));
        assert!(env_flag_enabled("on"));
        assert!(!env_flag_enabled(""));
        assert!(!env_flag_enabled("0"));
        assert!(!env_flag_enabled("false"));
        assert!(!env_flag_enabled("off"));
    }
    #[test]
    fn file_dialog_runtime_owner_busy_cancel_and_owner_teardown_are_isolated() {
        use crate::file_dialog::*;
        let probe = Rc::new(RefCell::new(EnvironmentRunnerProbe::default()));
        let mut runner = ApplicationRunner::new(Box::new(EnvironmentTestBackend {
            probe: probe.clone(),
            next_window: 0,
            negotiated_size: None,
        }));
        let mut app = SceneContractApp::new([true, true]);
        let declarations = collect_scene_declarations(&app).unwrap();
        let mut slots = runner.create_slots(&mut app, declarations).unwrap();
        let one = slots[0].context.window_id;
        let two = slots[1].context.window_id;
        let make = |owner, mode| {
            let handle = FileDialogHandle::new();
            (
                QueuedDialog {
                    owner,
                    options: FileDialog::new(mode),
                    handle: handle.clone(),
                },
                handle,
            )
        };
        let (request, first) = make(two, FileDialogMode::OpenMultiple);
        handle_file_dialog_request(&mut slots, request);
        assert!(slots[0].file_dialog.is_none());
        assert!(slots[1].file_dialog.is_some());
        assert_eq!(
            probe.borrow().dialog_starts,
            vec![(1, FileDialogMode::OpenMultiple)]
        );
        let (request, duplicate) = make(two, FileDialogMode::Save);
        handle_file_dialog_request(&mut slots, request);
        assert_eq!(duplicate.take_result(), Some(Err(FileDialogError::Busy)));
        let (request, independent) = make(one, FileDialogMode::Save);
        handle_file_dialog_request(&mut slots, request);
        first.cancel();
        poll_file_dialogs(&mut slots);
        assert_eq!(probe.borrow().dialog_focuses, vec![1]);
        assert_eq!(first.take_result(), Some(Ok(FileDialogOutcome::Cancelled)));
        assert!(!independent.is_finished());
        remove_closed_slots(&mut slots, &[one]);
        assert_eq!(
            independent.take_result(),
            Some(Err(FileDialogError::OwnerClosed))
        );
        let (request, stale) = make(one, FileDialogMode::Open);
        handle_file_dialog_request(&mut slots, request);
        assert_eq!(stale.take_result(), Some(Err(FileDialogError::OwnerClosed)));
        let (request, pre_cancel) = make(two, FileDialogMode::Open);
        pre_cancel.cancel();
        handle_file_dialog_request(&mut slots, request);
        assert_eq!(
            pre_cancel.take_result(),
            Some(Ok(FileDialogOutcome::Cancelled))
        );
        assert_eq!(probe.borrow().dialog_starts.len(), 2);
    }
}

fn handle_file_dialog_requests<A: Application>(slots: &mut [WindowSlot<A>]) {
    for request in crate::file_dialog::take_requests() {
        handle_file_dialog_request(slots, request);
    }
}
fn handle_file_dialog_request<A: Application>(
    slots: &mut [WindowSlot<A>],
    request: crate::file_dialog::QueuedDialog,
) {
    use crate::file_dialog::{ActiveDialog, FileDialogError, FileDialogOutcome};
    if request.handle.cancelled() {
        request.handle.complete(Ok(FileDialogOutcome::Cancelled));
        return;
    }
    let Some(slot) = slots
        .iter_mut()
        .find(|s| s.context.window_id == request.owner)
    else {
        request.handle.complete(Err(FileDialogError::OwnerClosed));
        return;
    };
    if slot.file_dialog.is_some() {
        request.handle.complete(Err(FileDialogError::Busy));
        return;
    }
    match slot.window.begin_file_dialog(&request.options) {
        Ok(session) => {
            slot.file_dialog = Some(ActiveDialog {
                session,
                handle: request.handle,
            })
        }
        Err(error) => request.handle.complete(Err(error)),
    }
}

fn poll_file_dialogs<A: Application>(slots: &mut [WindowSlot<A>]) {
    for slot in slots.iter_mut() {
        if crate::file_dialog::poll_active(&mut slot.file_dialog) {
            let _ = slot.window.focus();
        }
    }
}
