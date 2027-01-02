//! `on_pointer_hover` and `on_modifiers_changed`, through the whole pipeline.
use scarlet_ui_core::file_drop::FileDrag;
use scarlet_ui_core::views::{Menu, MenuItemContent};
use scarlet_ui_core::{event::*, pipeline::RenderingPipeline, prelude::*};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Counting;

std::thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

const NONE: KeyModifiers = KeyModifiers::empty();
const ALT: KeyModifiers = KeyModifiers::ALT;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const COMMAND: KeyModifiers = KeyModifiers::SUPER;
const WIDTH: f32 = 300.0;
const HEIGHT: f32 = 400.0;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(value)
}

/// What was told, in order.
struct Log<T>(Rc<RefCell<Vec<T>>>);

impl<T> Clone for Log<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: 'static> Log<T> {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(Vec::new())))
    }

    fn writer(&self) -> impl Fn(T) + Clone + 'static + use<T> {
        let log = self.clone();
        move |entry| log.0.borrow_mut().push(entry)
    }

    fn take(&self) -> Vec<T> {
        self.0.take()
    }
}

fn active(x: f32, y: f32, modifiers: KeyModifiers) -> Hover {
    Some((x, y, modifiers))
}

/// `None` stands for the end.
type Hover = Option<(f32, f32, KeyModifiers)>;

const ENDED: Hover = None;

fn plain(hover: HoverPhase) -> Hover {
    match hover {
        HoverPhase::Active(hover) => Some((hover.position.x, hover.position.y, hover.modifiers)),
        HoverPhase::Ended => None,
    }
}

fn watch(log: &Log<Hover>) -> impl Fn(HoverPhase) + 'static + use<> {
    let write = log.writer();
    move |hover| write(plain(hover))
}

/// The same with a name.
fn named<T: 'static>(
    log: &Log<(&'static str, T)>,
    name: &'static str,
) -> impl Fn(T) + 'static + use<T> {
    let write = log.writer();
    move |value| write((name, value))
}

fn named_hover(
    log: &Log<(&'static str, Hover)>,
    name: &'static str,
) -> impl Fn(HoverPhase) + 'static + use<> {
    let write = log.writer();
    move |hover| write((name, plain(hover)))
}

/// A window of 300 by 400 with the view in its upper left corner.
struct Host {
    pipeline: RenderingPipeline,
    now: u64,
}

impl Host {
    fn new(view: impl View + Clone + 'static) -> Self {
        let content = (view.frame(WIDTH, HEIGHT)).content_alignment(Alignment::TopLeading);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .shadow(false)
                .size(Size::new(WIDTH, HEIGHT))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self { pipeline, now: 1 };
        host.rest();
        host
    }

    fn frame(&mut self) {
        let _ = self.pipeline.render_for_present().unwrap();
    }

    /// Frames until nothing changes, of which there are few.
    #[track_caller]
    fn rest(&mut self) {
        self.frame();
        for _ in 0..4 {
            if !self.pipeline.has_dirty() {
                return;
            }
            self.frame();
        }
        assert!(!self.pipeline.has_dirty(), "the window comes to rest");
    }

    fn send(&mut self, event: Event) -> bool {
        self.pipeline.handle_event(&event)
    }

    fn point(&mut self, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::Moved { x, y }));
    }

    fn hold(&mut self, modifiers: KeyModifiers) {
        self.send(Event::ModifiersChanged(modifiers));
    }

    fn down(&mut self, button: MouseButton, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::ButtonPressed {
            button,
            click_count: 1,
            x,
            y,
        }));
    }

    fn up(&mut self, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            click_count: 1,
            x,
            y,
        }));
    }

    fn click(&mut self, x: f32, y: f32) {
        self.point(x, y);
        self.down(MouseButton::Left, x, y);
        self.up(x, y);
    }

    fn touch(&mut self, phase: TouchPhase, x: f32, y: f32) {
        self.now += 10;
        let ns = self.now * 1_000_000;
        let change = TouchChange::new(0, self.now, ns, 1, phase, x, y, None, None);
        let frame = TouchFrame::new(0, self.now, ns, vec![change]);
        self.send(Event::TouchFrame(frame));
    }

    /// Move the content up.
    fn scroll(&mut self, by: f32, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -by,
            x,
            y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
    }
}

fn block(width: f32, height: f32) -> impl View + Clone {
    Rectangle::new().fill(Color::RED).frame(width, height)
}

/// Lines below each other without space in between.
fn lines(lines: Vec<AnyView>) -> VStack<Vec<AnyView>> {
    VStack::new(lines)
        .spacing(0.0)
        .alignment(Alignment::TopLeading)
}

/// Describes its content from a state.
#[derive(Clone)]
struct Live<T: Clone + 'static> {
    state: State<T>,
    content: Rc<dyn Fn(T) -> AnyView>,
}

fn live<T: Clone, V: View + Clone + 'static>(
    state: &State<T>,
    content: impl Fn(T) -> V + 'static,
) -> Live<T> {
    Live {
        state: state.clone(),
        content: Rc::new(move |value| AnyView::new(content(value))),
    }
}

impl<T: Clone + 'static> View for Live<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(
            scarlet_ui_core::element::ComponentElement::new_with_builder(
                self.clone(),
                |view: &Self| Box::new((view.content)(view.state.get())),
            ),
        )
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn a_key_is_told_while_the_pointer_stands_still() {
    let log = Log::new();
    let host = &mut Host::new(
        block(100.0, 50.0)
            .on_pointer_hover(watch(&log))
            .padding(10.0),
    );
    host.point(5.0, 5.0);
    host.hold(ALT);
    host.hold(NONE);
    assert_eq!(log.take(), [], "the pointer is beside the view");

    host.point(40.25, 30.5);
    assert_eq!(log.take(), [active(30.25, 20.5, NONE)]);
    host.hold(ALT);
    assert_eq!(log.take(), [active(30.25, 20.5, ALT)]);
    host.hold(ALT);
    host.point(40.25, 30.5);
    host.rest();
    assert_eq!(log.take(), [], "nothing is told twice");
    host.hold(NONE);
    assert_eq!(log.take(), [active(30.25, 20.5, NONE)]);

    // A browser tells of the keys only with a key.
    let (keycode, modifiers) = (KeyCode::Unknown, SHIFT);
    host.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
    assert_eq!(log.take(), [active(30.25, 20.5, SHIFT)]);
    let modifiers = NONE;
    host.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    assert_eq!(log.take(), [active(30.25, 20.5, NONE)]);
}

#[test]
fn the_end_is_told_once() {
    let log = Log::new();
    let host = &mut Host::new(block(100.0, 50.0).on_pointer_hover(watch(&log)));
    host.hold(ALT);
    assert_eq!(log.take(), []);
    host.point(10.0, 10.0);
    assert_eq!(log.take(), [active(10.0, 10.0, ALT)]);
    host.point(10.0, 60.0);
    assert_eq!(log.take(), [ENDED], "it is left while the key is held");
    host.hold(NONE);
    host.point(10.0, 70.0);
    host.rest();
    assert_eq!(log.take(), []);

    host.point(10.0, 10.0);
    log.take();
    for _ in 0..2 {
        host.send(Event::Mouse(MouseEvent::Exited { x: 10.0, y: 10.0 }));
        host.hold(ALT);
        host.rest();
    }
    assert_eq!(log.take(), [ENDED], "the pointer has left the window");
    host.send(Event::Mouse(MouseEvent::Entered { x: 12.0, y: 10.0 }));
    assert_eq!(log.take(), [active(12.0, 10.0, ALT)]);
    host.send(Event::Focus(FocusEvent::Lost));
    assert_eq!(
        log.take(),
        [active(12.0, 10.0, NONE)],
        "a window without the keyboard knows of no key"
    );
}

#[test]
fn it_only_watches() {
    let log = Log::new();
    let taken = Rc::new(Cell::new(0));
    let (moves, captured) = (taken.clone(), taken.clone());
    let inside = block(100.0, 50.0).on_event(move |event| {
        moves.set(moves.get() + 1);
        matches!(event, Event::Mouse(_))
    });
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let button = Button::new("Button").on_click(move || clicked.set(clicked.get() + 1));
    let host = &mut Host::new(
        lines(vec![
            AnyView::new(inside),
            AnyView::new(button.frame(100.0, 50.0)),
            AnyView::new(Spacer::new().frame(100.0, 50.0)),
        ])
        .on_pointer_hover(watch(&log))
        .on_event_capture(move |event| {
            captured.set(captured.get() + 1);
            matches!(event, Event::Mouse(MouseEvent::Moved { y, .. }) if *y > 75.0)
        }),
    );
    host.point(10.0, 10.0);
    assert_eq!(log.take(), [active(10.0, 10.0, NONE)], "a child takes it");
    assert!(taken.get() > 0);
    host.point(10.0, 80.0);
    assert_eq!(
        log.take(),
        [active(10.0, 80.0, NONE)],
        "a view around it does"
    );
    host.click(20.0, 70.0);
    assert_eq!(log.take(), [active(20.0, 70.0, NONE)]);
    assert_eq!(clicks.get(), 1, "the button is clicked");
    host.point(20.0, 120.0);
    assert_eq!(
        log.take(),
        [active(20.0, 120.0, NONE)],
        "it is there between the views as well"
    );
}

#[test]
fn a_view_that_moves_below_the_pointer_is_told() {
    let log = Log::new();
    let extra = state(0.0);
    let watched = watch(&log);
    let watched = Rc::new(watched);
    let content = live(&extra, move |extra: f32| {
        let watched = watched.clone();
        lines(vec![
            AnyView::new(block(100.0, 100.0 + extra)),
            AnyView::new(block(100.0, 60.0).on_pointer_hover(move |hover| watched(hover))),
            AnyView::new(block(100.0, 900.0)),
        ])
    });
    let host = &mut Host::new(ScrollView::new(content).frame(200.0, 200.0));
    host.point(50.0, 90.0);
    assert_eq!(log.take(), []);
    host.scroll(20.0, 50.0, 90.0);
    host.rest();
    assert_eq!(log.take(), [active(50.0, 10.0, NONE)], "it came by itself");
    host.hold(ALT);
    host.scroll(5.0, 50.0, 90.0);
    host.rest();
    assert_eq!(
        log.take(),
        [active(50.0, 10.0, ALT), active(50.0, 15.0, ALT)]
    );
    host.rest();
    extra.set(8.0);
    host.rest();
    assert_eq!(log.take(), [active(50.0, 7.0, ALT)], "the layout moved it");
    host.scroll(80.0, 50.0, 90.0);
    host.rest();
    assert_eq!(log.take(), [ENDED]);
}

#[test]
fn the_place_is_that_of_on_mouse_move() {
    fn check(name: &str, shape: impl Fn(AnyView) -> AnyView) {
        let (log, moves) = (Log::new(), Log::<(f32, f32)>::new());
        let write = moves.writer();
        let view = block(100.0, 60.0)
            .on_mouse_move(move |x, y| write((x, y)))
            .on_pointer_hover(watch(&log));
        let host = &mut Host::new(shape(AnyView::new(view)).padding(40.0));
        host.point(95.5, 70.25);
        let place = moves.take()[0];
        assert_eq!(log.take(), [active(place.0, place.1, NONE)], "{name}");
        // Found again without an event.
        host.pipeline.resize(Size::new(WIDTH, HEIGHT + 1.0));
        host.rest();
        host.hold(ALT);
        assert_eq!(log.take(), [active(place.0, place.1, ALT)], "{name}");
    }
    check("plain", |view| view);
    check("offset", |view| AnyView::new(view.offset(7.5, 3.0)));
    check("scale", |view| AnyView::new(view.scale_effect(1.5)));
    check("rotation", |view| AnyView::new(view.rotation_effect(30.0)));
    check("all", |view| {
        let turned = view.rotation_effect(20.0).offset(4.0, 0.0);
        AnyView::new(turned.scale_effect(0.75).padding(3.0))
    });
}

#[test]
fn nested_views_with_both_modifiers() {
    let (hovers, keys) = (Log::new(), Log::new());
    let field = |name| {
        TextField::new(state(String::new()))
            .frame(100.0, 40.0)
            .on_modifiers_changed(named(&keys, name))
            .on_pointer_hover(named_hover(&hovers, name))
    };
    let host = &mut Host::new(
        lines(vec![
            AnyView::new(field("a")),
            AnyView::new(field("b").padding(10.0)),
        ])
        .on_pointer_hover(named_hover(&hovers, "both"))
        .on_modifiers_changed(named(&keys, "both")),
    );
    host.click(20.0, 20.0);
    host.rest();
    assert_eq!(
        hovers.take(),
        [
            ("a", active(20.0, 20.0, NONE)),
            ("both", active(20.0, 20.0, NONE))
        ]
    );
    assert_eq!(keys.take(), [], "the focus alone is no change");

    // The hovered view has the focus as well, and hears once of each.
    host.hold(SHIFT);
    host.rest();
    assert_eq!(
        hovers.take(),
        [
            ("a", active(20.0, 20.0, SHIFT)),
            ("both", active(20.0, 20.0, SHIFT))
        ]
    );
    assert_eq!(keys.take(), [("a", SHIFT), ("both", SHIFT)]);

    host.point(20.0, 60.0);
    assert_eq!(
        hovers.take(),
        [
            ("a", ENDED),
            ("b", active(10.0, 10.0, SHIFT)),
            ("both", active(20.0, 60.0, SHIFT))
        ]
    );
    assert_eq!(keys.take(), []);
    host.hold(NONE);
    assert_eq!(
        hovers.take(),
        [
            ("b", active(10.0, 10.0, NONE)),
            ("both", active(20.0, 60.0, NONE))
        ]
    );
    assert_eq!(keys.take(), [("a", NONE), ("both", NONE)]);
}

#[test]
fn a_command_click_moves_the_keys_with_the_focus() {
    let keys = Log::new();
    let line = |name| {
        AnyView::new(
            TextField::new(state(String::new()))
                .frame(100.0, 40.0)
                .on_modifiers_changed(named(&keys, name)),
        )
    };
    let still = block(100.0, 40.0).on_modifiers_changed(named(&keys, "still"));
    let host = &mut Host::new(lines(vec![line("a"), line("b"), AnyView::new(still)]));
    host.hold(COMMAND);
    assert_eq!(keys.take(), [], "nothing has the focus");
    host.click(20.0, 20.0);
    assert_eq!(
        keys.take(),
        [("a", COMMAND)],
        "it comes in with the key held"
    );
    for _ in 0..10 {
        host.click(20.0, 20.0);
        host.rest();
    }
    assert_eq!(keys.take(), []);
    host.click(20.0, 60.0);
    host.rest();
    assert_eq!(keys.take(), [("a", NONE), ("b", COMMAND)]);
    host.click(20.0, 100.0);
    host.rest();
    assert_eq!(keys.take(), [("b", NONE)], "the last one takes no focus");
    host.hold(NONE);
    assert_eq!(keys.take(), []);

    host.click(20.0, 20.0);
    host.hold(ALT);
    host.send(Event::Focus(FocusEvent::Lost));
    host.rest();
    assert_eq!(
        keys.take(),
        [("a", ALT), ("a", NONE)],
        "the window has lost the keyboard"
    );
}

#[test]
fn a_focused_view_that_goes_away_hears_of_no_key() {
    let keys = Log::new();
    let (shown, focus) = (state(true), FocusState::new());
    let write = Rc::new(keys.writer());
    let on = focus.on(());
    let host = &mut Host::new(live(&shown, move |shown| {
        let (write, on) = (write.clone(), on.clone());
        shown.then(move || {
            let field = TextField::new(state(String::new())).focused(on);
            field.on_modifiers_changed(move |held| write(held))
        })
    }));
    host.hold(ALT);
    focus.set(());
    host.rest();
    assert_eq!(keys.take(), [ALT], "the application moved the focus");
    shown.set(false);
    host.rest();
    host.hold(NONE);
    host.rest();
    assert_eq!(keys.take(), [NONE]);
}

#[test]
fn other_handlers_get_the_same_events_as_without() {
    fn events(watched: bool) -> Vec<String> {
        let events = Log::new();
        let handler = |name: &'static str| {
            let write = events.writer();
            move |event: &Event| {
                write(format!("{name} {event:?}"));
                false
            }
        };
        let field = TextField::new(state(String::new())).frame(100.0, 40.0);
        let inner = field.on_event(handler("inner"));
        let inner = if watched {
            let inner = inner.on_pointer_hover(|_| {}).on_modifiers_changed(|_| {});
            AnyView::new(inner)
        } else {
            AnyView::new(inner)
        };
        let host = &mut Host::new(
            inner
                .on_event(handler("outer"))
                .on_event_capture(handler("capture")),
        );
        host.point(10.0, 10.0);
        host.hold(ALT);
        host.hold(NONE);
        host.click(10.0, 10.0);
        host.rest();
        host.hold(ALT);
        host.point(10.0, 200.0);
        host.hold(NONE);
        host.send(Event::Focus(FocusEvent::Lost));
        host.rest();
        events.take()
    }
    let plain = events(false);
    assert!(!plain.is_empty());
    assert_eq!(events(true), plain);
}

#[test]
fn what_covers_the_view_ends_the_hover() {
    let log = Log::new();
    let shown = state(false);
    let host = &mut Host::new(
        block(WIDTH, HEIGHT)
            .on_pointer_hover(watch(&log))
            .context_menu(Menu::new(vec![
                MenuItemContent::new("Cut"),
                MenuItemContent::new("Copy"),
            ]))
            .sheet(shown.clone(), || Text::new("Sheet").frame(200.0, 200.0)),
    );
    host.point(100.0, 100.0);
    assert_eq!(log.take(), [active(100.0, 100.0, NONE)]);
    shown.set(true);
    host.rest();
    assert_eq!(log.take(), [ENDED], "a sheet");
    host.point(101.0, 100.0);
    host.hold(ALT);
    host.rest();
    assert_eq!(log.take(), []);
    shown.set(false);
    host.rest();
    host.pipeline
        .advance_visual_animations(std::time::Duration::from_secs(2));
    host.rest();
    assert_eq!(log.take(), [active(101.0, 100.0, ALT)]);

    host.down(MouseButton::Right, 101.0, 100.0);
    assert!(host.pipeline.context_menu_is_open());
    assert_eq!(log.take(), [ENDED], "a menu");
    host.point(110.0, 110.0);
    // The menu keeps this key for itself.
    let (keycode, modifiers) = (KeyCode::Unknown, NONE);
    host.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    host.rest();
    assert_eq!(log.take(), []);
    let keycode = KeyCode::Escape;
    host.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
    assert!(!host.pipeline.context_menu_is_open());
    assert_eq!(log.take(), [active(110.0, 110.0, NONE)]);

    // Opened by the application.
    let menu = Menu::new(vec![MenuItemContent::new("Paste")]);
    host.pipeline
        .open_context_menu_at(menu, Point::new(5.0, 5.0));
    host.rest();
    assert_eq!(log.take(), [ENDED]);
}

#[test]
fn a_long_touch_press_opens_the_context_menu() {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let host = &mut Host::new(
        block(200.0, 200.0)
            .on_click(move || clicked.set(clicked.get() + 1))
            .context_menu(Menu::new(vec![MenuItemContent::new("Cut")])),
    );
    // A long left press of the mouse does not open it, and the click stays.
    host.down(MouseButton::Left, 50.0, 50.0);
    host.pipeline
        .advance_animations(std::time::Duration::from_millis(600));
    assert!(!host.pipeline.context_menu_is_open());
    host.up(50.0, 50.0);
    host.rest();
    assert_eq!(clicks.get(), 1, "the click still lands");
    assert!(!host.pipeline.context_menu_is_open());

    // A long touch press does.
    host.touch(TouchPhase::Down, 60.0, 60.0);
    assert!(!host.pipeline.context_menu_is_open());
    host.pipeline
        .advance_animations(std::time::Duration::from_millis(600));
    assert!(host.pipeline.context_menu_is_open());
    host.touch(TouchPhase::Up, 60.0, 60.0);
    host.rest();
    assert!(
        host.pipeline.context_menu_is_open(),
        "the menu stays for the choice"
    );
    assert_eq!(clicks.get(), 1, "the long press is not a click");

    host.send(Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Escape,
        modifiers: NONE,
    }));
    assert!(!host.pipeline.context_menu_is_open());
}

#[test]
fn an_open_select_takes_the_pointer_from_what_is_below() {
    let log = Log::new();
    let options = (0..6).map(|index| format!("Option {index}")).collect();
    let host = &mut Host::new(lines(vec![
        AnyView::new(Select::new(options, state(0)).frame(200.0, 40.0)),
        AnyView::new(block(200.0, 200.0).on_pointer_hover(watch(&log))),
    ]));
    host.point(100.0, 80.0);
    assert_eq!(log.take(), [active(100.0, 40.0, NONE)]);
    host.click(100.0, 20.0);
    host.rest();
    assert_eq!(log.take(), [ENDED]);
    host.point(100.0, 80.0);
    host.rest();
    assert_eq!(log.take(), [], "the list lies over the view");
}

#[test]
fn views_that_come_and_go_below_a_resting_pointer() {
    let log = Log::new();
    let shown = state(false);
    let write = Rc::new(watch(&log));
    let host = &mut Host::new(live(&shown, move |shown| {
        let write = write.clone();
        shown.then(move || block(100.0, 50.0).on_pointer_hover(move |hover| write(hover)))
    }));
    host.point(10.0, 10.0);
    host.rest();
    shown.set(true);
    host.rest();
    assert_eq!(log.take(), [active(10.0, 10.0, NONE)]);
    shown.set(false);
    host.rest();
    host.point(11.0, 10.0);
    host.rest();
    assert_eq!(log.take(), [ENDED]);
}

#[test]
fn a_new_description_brings_its_action_and_keeps_the_hover() {
    let log = Log::new();
    let turn = state("first");
    let (hovers, keys) = (log.clone(), Log::new());
    let told = keys.clone();
    let host = &mut Host::new(live(&turn, move |name| {
        TextField::new(state(String::new()))
            .frame(100.0, 50.0)
            .on_pointer_hover(named_hover(&hovers, name))
            .on_modifiers_changed(named(&told, name))
    }));
    host.click(10.0, 10.0);
    host.hold(ALT);
    host.rest();
    log.take();
    keys.take();
    turn.set("second");
    host.rest();
    assert_eq!(log.take(), [], "the hover goes on");
    assert_eq!(keys.take(), []);
    host.hold(NONE);
    assert_eq!(log.take(), [("second", active(10.0, 10.0, NONE))]);
    assert_eq!(keys.take(), [("second", NONE)]);
    turn.set("third");
    // Before the next frame, the view is still the second one.
    host.point(10.0, 60.0);
    host.rest();
    assert_eq!(log.take(), [("second", ENDED)]);
}

#[test]
fn an_action_can_change_what_is_shown() {
    let (log, gone) = (Log::new(), state(false));
    let write = Rc::new(watch(&log));
    let set = gone.clone();
    let host = &mut Host::new(live(&gone, move |gone| {
        let (write, set) = (write.clone(), set.clone());
        (!gone).then(move || {
            block(100.0, 50.0).on_pointer_hover(move |hover| {
                write(hover);
                if matches!(hover, HoverPhase::Active(hover) if hover.modifiers.alt) {
                    set.set(true);
                }
            })
        })
    }));
    host.point(10.0, 10.0);
    host.hold(ALT);
    host.rest();
    host.hold(NONE);
    assert_eq!(
        log.take(),
        [active(10.0, 10.0, NONE), active(10.0, 10.0, ALT), ENDED]
    );
}

#[test]
fn a_pressed_button_changes_nothing() {
    let (log, entered) = (Log::new(), Log::new());
    let line = |name: &'static str| {
        let write = entered.writer();
        AnyView::new(
            Button::new(name)
                .frame(100.0, 50.0)
                .on_hover(move || write(name))
                .on_pointer_hover(named_hover(&log, name)),
        )
    };
    let host = &mut Host::new(lines(vec![line("a"), line("b")]));
    host.point(10.0, 10.0);
    host.down(MouseButton::Left, 10.0, 10.0);
    host.point(10.0, 60.0);
    host.hold(ALT);
    host.up(10.0, 60.0);
    assert_eq!(
        log.take(),
        [
            ("a", active(10.0, 10.0, NONE)),
            ("a", ENDED),
            ("b", active(10.0, 10.0, NONE)),
            ("b", active(10.0, 10.0, ALT)),
        ]
    );
    assert_eq!(entered.take(), ["a", "b"], "as with on_hover");
}

#[test]
fn a_drag_gesture_keeps_the_hover_where_it_began() {
    let (log, entered) = (Log::new(), Log::new());
    let line = |name: &'static str| {
        let write = entered.writer();
        AnyView::new(
            block(100.0, 50.0)
                .on_drag_gesture(DragGesture::new(), |_| {})
                .on_hover(move || write(name))
                .on_pointer_hover(named_hover(&log, name)),
        )
    };
    let host = &mut Host::new(lines(vec![line("a"), line("b")]));
    host.point(10.0, 40.0);
    host.down(MouseButton::Left, 10.0, 40.0);
    log.take();
    host.point(10.0, 60.0);
    host.rest();
    host.hold(ALT);
    host.point(12.0, 70.0);
    host.rest();
    assert_eq!(
        log.take(),
        [
            ("a", active(10.0, 60.0, NONE)),
            ("a", active(10.0, 60.0, ALT)),
            ("a", active(12.0, 70.0, ALT)),
        ]
    );
    assert_eq!(entered.take(), ["a"]);
    host.up(12.0, 70.0);
    assert_eq!(log.take(), [("a", ENDED), ("b", active(12.0, 20.0, ALT))]);
    assert_eq!(entered.take(), ["b"]);
}

#[test]
fn nothing_is_hovered_while_something_is_dragged_and_dropped() {
    let log = Log::new();
    let host = &mut Host::new(
        lines(vec![
            AnyView::new(block(100.0, 50.0).draggable(7_u32)),
            AnyView::new(block(100.0, 50.0).drop_destination(|_: u32, _| {})),
        ])
        .on_pointer_hover(watch(&log)),
    );
    host.point(10.0, 10.0);
    host.down(MouseButton::Left, 10.0, 10.0);
    log.take();
    host.point(10.0, 40.0);
    host.rest();
    host.point(10.0, 60.0);
    host.hold(ALT);
    host.rest();
    assert_eq!(log.take(), [ENDED]);
    host.up(10.0, 60.0);
    host.rest();
    assert_eq!(log.take(), [active(10.0, 60.0, ALT)]);

    let files = DroppedFiles::default();
    for y in [20.0, 30.0] {
        let (files, at) = (files.clone(), Point::new(10.0, y));
        host.pipeline
            .handle_file_drag(FileDrag::Moved { files, at });
        host.rest();
    }
    host.pipeline.handle_file_drag(FileDrag::Left);
    host.rest();
    assert_eq!(log.take(), [ENDED], "files from another application");
    host.point(10.0, 20.0);
    assert_eq!(log.take(), [active(10.0, 20.0, ALT)]);
}

#[test]
fn a_finger_does_not_hover() {
    let log = Log::new();
    let host = &mut Host::new(
        lines(vec![
            AnyView::new(Button::new("Button").on_click(|| {}).frame(100.0, 50.0)),
            AnyView::new(ScrollView::new(block(100.0, 900.0)).frame(100.0, 100.0)),
        ])
        .on_pointer_hover(watch(&log)),
    );
    host.hold(ALT);
    host.touch(TouchPhase::Down, 10.0, 10.0);
    host.touch(TouchPhase::Up, 10.0, 10.0);
    host.touch(TouchPhase::Down, 10.0, 100.0);
    for y in [90.0, 80.0, 70.0] {
        host.touch(TouchPhase::Move, 10.0, y);
        host.rest();
    }
    host.touch(TouchPhase::Up, 10.0, 70.0);
    host.hold(NONE);
    host.rest();
    assert_eq!(log.take(), []);
}

#[test]
fn a_disabled_view_is_told_like_on_hover() {
    let (log, entered) = (Log::new(), Log::new());
    let write = entered.writer();
    let button = Button::new("Button").on_click(|| {}).frame(100.0, 50.0);
    let host = &mut Host::new(
        button
            .on_hover(move || write(()))
            .on_pointer_hover(watch(&log))
            .disabled(true),
    );
    host.point(10.0, 10.0);
    host.hold(ALT);
    assert_eq!(entered.take(), [()]);
    assert_eq!(
        log.take(),
        [active(10.0, 10.0, NONE), active(10.0, 10.0, ALT)]
    );
}

#[test]
fn a_field_disabled_by_an_update_hears_no_key() {
    let keys = Log::new();
    let enabled = state(true);
    let told = keys.clone();
    let host = &mut Host::new(live(&enabled, move |on| {
        TextField::new(state(String::new()))
            .enabled(on)
            .frame(100.0, 40.0)
            .on_modifiers_changed(named(&told, "field"))
    }));
    host.click(20.0, 20.0);
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [("field", ALT)]);

    enabled.set(false);
    host.rest();
    assert_eq!(keys.take(), [("field", NONE)], "disabling gives the focus up");
    host.hold(ALT);
    host.rest();
    assert_eq!(keys.take(), [], "a disabled field is told of no key");

    enabled.set(true);
    host.rest();
    assert_eq!(keys.take(), [], "enabling alone does not focus it");
    host.click(20.0, 20.0);
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [("field", ALT)]);
}

#[test]
fn a_field_moved_by_a_layout_is_told_at_its_new_place() {
    let keys = Log::new();
    let moved = state(false);
    let told = keys.clone();
    let host = &mut Host::new(live(&moved, move |moved| {
        lines(vec![
            AnyView::new(block(100.0, if moved { 100.0 } else { 0.0 })),
            AnyView::new(
                TextField::new(state(String::new()))
                    .frame(100.0, 40.0)
                    .on_modifiers_changed(named(&told, "field")),
            ),
        ])
    }));
    host.click(20.0, 20.0);
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [("field", ALT)]);

    moved.set(true);
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [], "still held, and still focused at its new place");
    host.hold(NONE);
    assert_eq!(keys.take(), [("field", NONE)]);
    host.click(20.0, 120.0);
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [("field", ALT)]);
}

#[test]
fn a_sheet_takes_the_keys_from_behind() {
    let keys = Log::new();
    let shown = state(false);
    let behind = keys.clone();
    let inside = keys.clone();
    let host = &mut Host::new(
        lines(vec![AnyView::new(
            TextField::new(state(String::new()))
                .frame(100.0, 40.0)
                .on_modifiers_changed(named(&behind, "behind")),
        )])
        .sheet(shown.clone(), move || {
            TextField::new(state(String::new()))
                .frame(100.0, 40.0)
                .on_modifiers_changed(named(&inside, "sheet"))
        }),
    );
    host.click(20.0, 20.0);
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [("behind", ALT)]);

    shown.set(true);
    host.rest();
    assert_eq!(keys.take(), [("behind", NONE)], "the sheet takes the focus");
    host.hold(ALT);
    host.rest();
    assert_eq!(keys.take(), []);

    let tab = Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Tab,
        modifiers: NONE,
    });
    assert!(host.send(tab));
    host.hold(ALT);
    assert_eq!(keys.take(), [("sheet", ALT)]);
    host.hold(NONE);
    assert_eq!(keys.take(), [("sheet", NONE)]);

    shown.set(false);
    host.rest();
    host.pipeline
        .advance_visual_animations(std::time::Duration::from_secs(2));
    host.rest();
    host.hold(ALT);
    assert_eq!(keys.take(), [("behind", ALT)], "the focus goes back behind");
}

/// The allocations of ten rounds of events and idle frames.
fn allocations(view: impl View + Clone + 'static) -> usize {
    let host = &mut Host::new(view);
    let events = |host: &mut Host| {
        for modifiers in [ALT, NONE] {
            host.hold(modifiers);
            host.point(150.0, 300.0);
            host.point(151.0, 301.0);
            let keycode = KeyCode::Unknown;
            host.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
            host.frame();
        }
    };
    // Buffers that are kept get their size.
    for _ in 0..3 {
        events(host);
    }
    let before = ALLOCATIONS.get();
    for _ in 0..10 {
        events(host);
    }
    ALLOCATIONS.get() - before
}

#[test]
fn views_that_are_not_hovered_cost_no_allocation() {
    let plain = allocations(block(100.0, 50.0).on_exit(|| {}).on_exit(|| {}));
    let watched = allocations(
        block(100.0, 50.0)
            .on_pointer_hover(|_| {})
            .on_modifiers_changed(|_| {}),
    );
    assert_eq!(watched, plain);
    // A hovered one keeps its buffers.
    let hovered = allocations(
        block(WIDTH, HEIGHT)
            .on_pointer_hover(|_| {})
            .on_modifiers_changed(|_| {}),
    );
    let plain = allocations(block(WIDTH, HEIGHT).on_exit(|| {}).on_exit(|| {}));
    assert_eq!(hovered, plain);
}
