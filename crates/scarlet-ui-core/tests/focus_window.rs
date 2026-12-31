//! Focus that the application moves, in the windows of a running application:
//! scrolling to the control, the software keyboard, and that it all rests.
use scarlet_ui_core::element::TextInputElementState;
use scarlet_ui_core::{
    Buffer, PlatformBackend, PlatformWindow, Result, WindowCreateRequest, event::*,
    generate_state_id, prelude::*,
};
use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

const SIZE: Size = Size {
    width: 300.0,
    height: 300.0,
};

/// What a window was told, and what it tells.
#[derive(Default)]
struct Probe {
    events: VecDeque<Event>,
    /// `keyboard` for a request, and `editor` or `none` for a changed editor.
    log: Vec<&'static str>,
    editor: Option<TextInputElementState>,
    pictures: Vec<Vec<u32>>,
}

type Shared = Rc<RefCell<Probe>>;

struct Screen {
    size: Size,
    probe: Shared,
}

impl PlatformWindow for Screen {
    fn new(_app_id: &str, _title: &str, size: Size) -> Result<Self> {
        let probe = Shared::default();
        Ok(Self { size, probe })
    }

    fn poll_event(&mut self) -> Option<Event> {
        self.probe.borrow_mut().events.pop_front()
    }

    fn has_pending_work(&self) -> bool {
        !self.probe.borrow().events.is_empty()
    }

    fn waker(&self) -> Option<scarlet_ui_core::application::ApplicationWaker> {
        Some(scarlet_ui_core::application::ApplicationWaker::new(|| {}))
    }

    fn present(&mut self, buffer: &Buffer) {
        (self.probe.borrow_mut().pictures).push(buffer.as_slice().to_vec());
    }

    fn request_software_keyboard(&mut self) {
        self.probe.borrow_mut().log.push("keyboard");
    }

    fn sync_text_input(&mut self, state: Option<&TextInputElementState>) {
        let mut probe = self.probe.borrow_mut();
        if probe.editor.as_ref().map(|editor| editor.editor_id)
            != state.map(|editor| editor.editor_id)
        {
            probe
                .log
                .push(if state.is_some() { "editor" } else { "none" });
        }
        probe.editor = state.cloned();
    }

    fn set_title(&mut self, _title: &str) {}
    fn size(&self) -> Size {
        self.size
    }
    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.size = Size::new(width as f32, height as f32);
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        Ok(())
    }
    fn minimize(&mut self) -> Result<()> {
        Ok(())
    }
    fn maximize(&mut self) -> Result<()> {
        Ok(())
    }
    fn set_fullscreen(&mut self, _fullscreen: bool) -> Result<()> {
        Ok(())
    }
    fn restore(&mut self) -> Result<()> {
        Ok(())
    }
    fn request_move(&mut self) -> Result<()> {
        Ok(())
    }
    fn create_popup(&mut self, _position: Point, _size: Size) -> Result<u32> {
        Ok(0)
    }
    fn destroy_popup(&mut self, _surface_id: u32) -> Result<()> {
        Ok(())
    }
    fn set_workarea(&mut self, _x: i32, _y: i32, _width: u32, _height: u32) -> Result<()> {
        Ok(())
    }
    fn create_window_with_type(
        &mut self,
        app_id: &str,
        title: &str,
        size: Size,
        _window_type: u32,
    ) -> Result<Self> {
        Self::new(app_id, title, size)
    }
    fn move_window(&mut self, _x: i32, _y: i32) -> Result<()> {
        Ok(())
    }
    fn set_window_type(&mut self, _surface_id: u32, _window_type: u32) -> Result<()> {
        Ok(())
    }
    fn get_screen_size(&mut self) -> Result<(u32, u32)> {
        Ok((1000, 1000))
    }
    fn surface_id(&self) -> u32 {
        1
    }
    fn set_resizable(&mut self, _resizable: bool) -> Result<()> {
        Ok(())
    }
    fn set_opaque(&mut self, _opaque: bool) -> Result<()> {
        Ok(())
    }
    fn set_menu_titles(&mut self, _menu_titles: &str) -> Result<()> {
        Ok(())
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

struct Screens(Shared);

impl PlatformBackend for Screens {
    fn output_scale_milli(&mut self) -> u32 {
        1000
    }

    fn create_window(&mut self, request: WindowCreateRequest) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(Screen {
            size: request.size,
            probe: self.0.clone(),
        }))
    }
}

#[derive(Clone)]
struct App(Rc<dyn Fn() -> AnyView>);

impl Application for App {
    fn scenes(&self) -> impl Scene {
        Window::new("Test", (self.0)())
            .decorated(false)
            .shadow(false)
            .size(SIZE)
    }
}

impl View for App {
    fn create_element(&self) -> Box<dyn Element> {
        Spacer::new().create_element()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

type Tick = Box<dyn FnMut() -> Result<Option<Duration>>>;

struct Host {
    probe: Shared,
    tick: Tick,
    now: u64,
    /// The input environment belongs to the process.
    _alone: MutexGuard<'static, ()>,
}

impl Host {
    fn new<V: View + Clone + 'static>(content: impl Fn() -> V + 'static) -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(|error| error.into_inner());
        let probe = Shared::default();
        let runner = ApplicationRunner::new(Box::new(Screens(probe.clone())));
        let app = App(Rc::new(move || AnyView::new(content())));
        let tick = Box::new(runner.into_tick(app).unwrap());
        let mut host = Self {
            probe,
            tick,
            now: 1,
            _alone: alone,
        };
        host.rest();
        host
    }

    /// Until nothing is due any more.
    #[track_caller]
    fn rest(&mut self) {
        for _ in 0..20 {
            let next = (self.tick)().unwrap().expect("it runs");
            if next == Duration::MAX && self.probe.borrow().events.is_empty() {
                return;
            }
        }
        panic!("the window never rests");
    }

    #[track_caller]
    fn expect(&self, log: &[&str]) {
        assert_eq!(std::mem::take(&mut self.probe.borrow_mut().log), log);
    }

    fn touch(&mut self, phase: TouchPhase, x: f32, y: f32) {
        self.now += 10;
        let ns = self.now * 1_000_000;
        let change = TouchChange::new(0, self.now, ns, 1, phase, x, y, None, None);
        let frame = TouchFrame::new(0, self.now, ns, vec![change]);
        self.probe
            .borrow_mut()
            .events
            .push_back(Event::TouchFrame(frame));
    }

    fn tap(&mut self, x: f32, y: f32) {
        self.touch(TouchPhase::Down, x, y);
        self.touch(TouchPhase::Up, x, y);
    }
}

fn field(focus: &FocusState<usize>, index: usize) -> impl View + Clone + use<> {
    TextField::new(state(String::new()))
        .focused(focus.on(index))
        .frame(200.0, 40.0)
}

#[test]
fn a_control_that_the_application_focuses_is_scrolled_into_view() {
    let focus = FocusState::new();
    let form = focus.clone();
    let host = &mut Host::new(move || {
        let rows = (0..40).map(|index| field(&form, index));
        ScrollView::new(VStack::new(rows.collect::<Vec<_>>()).spacing(10.0)).vertical()
    });
    for index in [30, 3, 39, 0, 1] {
        host.probe.borrow_mut().pictures.clear();
        focus.set(index);
        host.rest();
        let caret = host.probe.borrow().editor.as_ref().unwrap().cursor_rect;
        assert!(
            caret.top() >= 0.0 && caret.bottom() <= SIZE.height,
            "{index}: {caret:?}"
        );
        // What was presented last is what a frame without a history shows.
        let shown = host.probe.borrow().pictures.last().unwrap().clone();
        host.probe.borrow_mut().events.push_back(Event::Resize {
            width: SIZE.width as u32,
            height: SIZE.height as u32,
        });
        host.rest();
        let fresh = host.probe.borrow().pictures.last().unwrap().clone();
        assert!(shown == fresh, "{index}: a frame with old parts");
    }
}

#[test]
fn a_window_with_a_focus_state_rests() {
    let focus = FocusState::starting_at(1);
    let form = focus.clone();
    let host = &mut Host::new(move || {
        VStack::new((
            field(&form, 0),
            field(&form, 1),
            // This one waits for good.
            field(&form, 2).disabled(true),
        ))
    });
    for wanted in [Some(0), Some(1), Some(2), None] {
        focus.set(wanted);
        host.rest();
        let pictures = host.probe.borrow().pictures.len();
        for _ in 0..5 {
            assert_eq!((host.tick)().unwrap(), Some(Duration::MAX));
        }
        assert_eq!(host.probe.borrow().pictures.len(), pictures);
        assert_eq!(focus.get(), wanted);
    }
}

#[test]
fn the_software_keyboard_opens_for_a_field_that_the_application_focuses() {
    let (focus, plain) = (FocusState::new(), FocusState::new());
    let (form, other) = (focus.clone(), plain.clone());
    let host = &mut Host::new(move || {
        let go = form.clone();
        VStack::new((
            field(&form, 0),
            TextField::new(state(String::new()))
                .automatic_software_keyboard(false)
                .focused(other.on(0))
                .frame(200.0, 40.0),
            Rectangle::new()
                .frame(200.0, 40.0)
                .on_click(move || go.set(0)),
            Slider::new(state(0.0)).focused(other.on(1)),
        ))
        .spacing(0.0)
    });
    host.expect(&[]);
    // In the touch itself, and before the window hears of the editor.
    host.tap(150.0, 100.0);
    (host.tick)().unwrap();
    host.expect(&["keyboard", "editor"]);
    host.rest();
    host.expect(&[]);

    // A tap on the field is the window's own affair.
    host.tap(280.0, 280.0);
    host.tap(150.0, 20.0);
    host.rest();
    host.expect(&["none", "editor"]);
    focus.set(None);
    host.rest();
    host.expect(&["none"]);

    // Without a touch, the window decides whether to show it.
    focus.set(0);
    host.rest();
    host.expect(&["keyboard", "editor"]);
    // An editor with a keyboard of its own does not ask, nor does a control
    // without text.
    plain.set(0);
    host.rest();
    host.expect(&["editor"]);
    plain.set(1);
    host.rest();
    host.expect(&["none"]);
}

#[test]
fn autofocus_opens_no_keyboard_and_initial_focus_does() {
    for initial in [false, true] {
        let host = &mut Host::new(move || {
            let field = TextField::new(state(String::new())).autofocus(!initial);
            if initial {
                AnyView::new(field.initial_focus())
            } else {
                AnyView::new(field)
            }
        });
        host.expect(if initial {
            &["keyboard", "editor"]
        } else {
            &["editor"]
        });
    }
}
