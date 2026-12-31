//! Several fingers on several views, through the whole pipeline.
use scarlet_ui_core::views::ScrollViewRenderObject;
use scarlet_ui_core::{event::*, generate_state_id, pipeline::RenderingPipeline, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use TouchPhase::{Cancel, Down, Move, Up};

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

/// A window of 400 by 200.
struct Host {
    pipeline: RenderingPipeline,
    now: u64,
}

impl Host {
    /// Views of 100 by 100 beside each other.
    fn row(views: Vec<AnyView>) -> Self {
        let cells: Vec<Box<dyn View>> = (views.into_iter())
            .map(|view| Box::new(view.frame(100.0, 100.0)) as Box<dyn View>)
            .collect();
        Self::new(HStack::new(cells).spacing(0.0))
    }

    fn new(view: impl View + Clone + 'static) -> Self {
        let content = view
            .frame(400.0, 200.0)
            .content_alignment(Alignment::TopLeading);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .shadow(false)
                .size(Size::new(400.0, 200.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self { pipeline, now: 1 };
        host.frame();
        host
    }

    fn frame(&mut self) {
        let _ = self.pipeline.render_for_present().unwrap();
    }

    fn tick(&mut self, ms: u64) {
        self.pipeline.advance_animations(Duration::from_millis(ms));
        self.frame();
    }

    fn send(&mut self, event: Event) -> bool {
        let used = self.pipeline.handle_event(&event);
        self.frame();
        used
    }

    /// What several fingers do at one moment.
    fn touch(&mut self, fingers: &[(u64, TouchPhase, f32, f32)]) {
        self.now += 10;
        let ns = self.now * 1_000_000;
        let changes = (fingers.iter())
            .map(|&(id, phase, x, y)| {
                TouchChange::new(0, self.now, ns, id, phase, x, y, None, None)
            })
            .collect();
        self.send(Event::TouchFrame(TouchFrame::new(0, self.now, ns, changes)));
    }

    fn key(&mut self, keycode: KeyCode) -> bool {
        let modifiers = KeyModifiers::empty();
        self.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }))
    }

    /// How far each scroll view has scrolled down, from the outside in.
    fn scrolled(&self) -> Vec<f32> {
        fn find(element: &dyn Element, found: &mut Vec<f32>) {
            if let Some(object) = element.render_object()
                && let Some(view) =
                    (object.as_any()).downcast_ref::<ScrollViewRenderObject<AnyView>>()
            {
                found.push(view.offset().1);
            }
            for child in element.children() {
                find(child.as_ref(), found);
            }
        }
        let mut found = Vec::new();
        find(self.pipeline.element_tree().root().unwrap(), &mut found);
        found
    }
}

/// Describes its content from a state.
#[derive(Clone)]
struct Live {
    state: State<i32>,
    content: Rc<dyn Fn(i32) -> AnyView>,
}

fn live(state: &State<i32>, content: impl Fn(i32) -> AnyView + 'static) -> Live {
    Live {
        state: state.clone(),
        content: Rc::new(content),
    }
}

impl View for Live {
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

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn note(&self, line: impl Into<String>) {
        self.0.borrow_mut().push(line.into());
    }

    #[track_caller]
    fn expect(&self, expected: &[&str]) {
        assert_eq!(self.0.take(), expected);
    }

    /// Reports the phases of the drags of one view, and how far they went.
    fn drags(&self, name: &'static str) -> impl Fn(DragEvent) + 'static {
        let log = self.clone();
        move |drag| {
            let Offset { dx, dy } = drag.translation;
            log.note(match drag.phase {
                GesturePhase::Started => format!("{name} starts"),
                GesturePhase::Moved => format!("{name} {dx},{dy}"),
                GesturePhase::Ended => format!("{name} ends"),
                GesturePhase::Cancelled => format!("{name} cancelled"),
            });
        }
    }
}

fn tile() -> impl View + Clone {
    Rectangle::new().fill(Color::BLUE).frame(100.0, 100.0)
}

/// A control of 100 by 100 whose range of 1 is 100 pixels long.
fn fader(value: &State<f32>, name: &'static str, log: &Log) -> AnyView {
    let log = log.clone();
    AnyView::new(
        ValueControl::new(value.clone(), 0.0..=1.0)
            .drag(DragMapping::vertical(100.0))
            .on_edit(move |phase| log.note(format!("{name} {phase:?}")))
            .content(|_| tile()),
    )
}

#[track_caller]
fn near(value: &State<f32>, expected: f32) {
    assert!((value.get() - expected).abs() < 1e-4, "{}", value.get());
}

#[test]
fn faders_move_at_once_and_end_in_any_order() {
    for first in [1, 2] {
        let log = Log::default();
        let (a, b) = (state(0.5), state(0.5));
        let mut host = Host::row(vec![fader(&a, "a", &log), fader(&b, "b", &log)]);
        host.touch(&[(1, Down, 50.0, 50.0)]);
        host.touch(&[(1, Move, 50.0, 30.0)]);
        near(&a, 0.7);
        host.touch(&[(2, Down, 150.0, 50.0)]);
        near(&a, 0.7);
        // Both in one frame, the last one first.
        host.touch(&[(2, Move, 150.0, 80.0), (1, Move, 50.0, 40.0)]);
        near(&a, 0.6);
        near(&b, 0.2);
        log.expect(&["a Started", "b Started"]);
        let x = |id| if id == 1 { 50.0 } else { 150.0 };
        host.touch(&[(first, Up, x(first), 60.0)]);
        log.expect(&[if first == 1 { "a Ended" } else { "b Ended" }]);
        let last = 3 - first;
        host.touch(&[(last, Move, x(last), 20.0)]);
        host.touch(&[(last, Up, x(last), 10.0)]);
        log.expect(&[if last == 1 { "a Ended" } else { "b Ended" }]);
        near(&a, if first == 1 { 0.4 } else { 0.9 });
        near(&b, if first == 1 { 0.9 } else { 0.4 });
    }
}

#[test]
fn fingers_that_come_and_go_in_one_frame_count_each() {
    let log = Log::default();
    let (a, b) = (state(0.5), state(0.5));
    let mut host = Host::row(vec![fader(&a, "a", &log), fader(&b, "b", &log)]);
    host.touch(&[(1, Down, 50.0, 50.0), (2, Down, 150.0, 50.0)]);
    host.touch(&[(1, Move, 50.0, 30.0), (2, Move, 150.0, 70.0)]);
    host.touch(&[(1, Up, 50.0, 30.0), (2, Up, 150.0, 70.0)]);
    near(&a, 0.7);
    near(&b, 0.3);
    log.expect(&["a Started", "b Started", "a Ended", "b Ended"]);
}

#[test]
fn a_second_finger_on_a_control_cancels_only_that_one() {
    let log = Log::default();
    let (a, b) = (state(0.5), state(0.5));
    let mut host = Host::row(vec![fader(&a, "a", &log), fader(&b, "b", &log)]);
    host.touch(&[(1, Down, 50.0, 50.0), (2, Down, 150.0, 50.0)]);
    host.touch(&[(1, Move, 50.0, 30.0), (2, Move, 150.0, 30.0)]);
    log.expect(&["a Started", "b Started"]);
    host.touch(&[(3, Down, 20.0, 50.0)]);
    log.expect(&["a Cancelled"]);
    near(&a, 0.5);
    host.touch(&[(1, Move, 50.0, 10.0), (2, Move, 150.0, 20.0)]);
    host.touch(&[(3, Up, 20.0, 50.0), (1, Up, 50.0, 10.0)]);
    host.touch(&[(2, Up, 150.0, 20.0)]);
    log.expect(&["b Ended"]);
    near(&a, 0.5);
    near(&b, 0.8);
}

#[test]
fn a_finger_beside_the_controls_disturbs_none() {
    let log = Log::default();
    let a = state(0.5);
    let mut host = Host::row(vec![fader(&a, "a", &log)]);
    host.touch(&[(1, Down, 50.0, 50.0)]);
    // Before the drag has begun, and after that.
    host.touch(&[(2, Down, 300.0, 150.0)]);
    host.touch(&[(1, Move, 50.0, 30.0)]);
    host.touch(&[(3, Down, 350.0, 150.0)]);
    host.touch(&[(3, Move, 350.0, 100.0), (2, Up, 300.0, 150.0)]);
    host.touch(&[(1, Move, 50.0, 20.0), (3, Up, 350.0, 100.0)]);
    host.touch(&[(1, Up, 50.0, 20.0)]);
    log.expect(&["a Started", "a Ended"]);
    near(&a, 0.8);
}

#[test]
fn sliders_move_at_once() {
    let (a, b) = (state(0.0), state(1.0));
    let mut host = Host::row(vec![
        AnyView::new(Slider::new(a.clone()).min(0.0).max(1.0)),
        AnyView::new(Slider::new(b.clone()).min(0.0).max(1.0)),
    ]);
    host.touch(&[(1, Down, 20.0, 50.0), (2, Down, 180.0, 50.0)]);
    host.touch(&[(1, Move, 50.0, 50.0), (2, Move, 150.0, 50.0)]);
    near(&a, 0.5);
    near(&b, 0.5);
    host.touch(&[(1, Up, 50.0, 50.0)]);
    host.touch(&[(2, Move, 60.0, 50.0)]);
    near(&a, 0.5);
    near(&b, 0.0);
}

#[test]
fn each_finger_moves_a_thumb() {
    let (from, to) = (state(0.0), state(1.0));
    let mut host = Host::row(vec![AnyView::new(
        RangeSlider::new(from.clone(), to.clone()).range(0.0..=1.0),
    )]);
    host.touch(&[(1, Down, 12.0, 50.0), (2, Down, 88.0, 50.0)]);
    host.touch(&[(1, Move, 25.0, 50.0), (2, Move, 75.0, 50.0)]);
    let (low, high) = (from.get(), to.get());
    assert!((0.1..0.35).contains(&low), "{low}");
    assert!((0.65..0.9).contains(&high), "{high}");
    // They cannot pass each other, and keep their fingers.
    host.touch(&[(1, Move, 90.0, 50.0)]);
    assert_eq!((from.get(), to.get()), (high, high));
    host.touch(&[(2, Move, 88.0, 50.0), (1, Move, 25.0, 50.0)]);
    assert_eq!(from.get(), low);
    host.touch(&[(1, Up, 25.0, 50.0)]);
    host.touch(&[(2, Move, 75.0, 50.0)]);
    assert_eq!((from.get(), to.get()), (low, high));
    // The free one follows a new finger, although the other one is nearer.
    host.touch(&[(1, Down, 70.0, 50.0)]);
    host.touch(&[(1, Move, 50.0, 50.0)]);
    near(&from, 0.5);
    assert_eq!(to.get(), high);
    // A third one is one too many.
    host.touch(&[(3, Down, 50.0, 50.0)]);
    host.touch(&[(1, Move, 25.0, 50.0), (2, Move, 80.0, 50.0)]);
    near(&from, 0.5);
    assert!(to.get() > high);
}

#[test]
fn a_button_stays_pressed_while_a_fader_moves() {
    let log = Log::default();
    let (a, clicks, pressed) = (state(0.5), Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));

    #[derive(Clone, PartialEq)]
    struct Plain(Rc<Cell<bool>>);
    impl ButtonStyle for Plain {
        fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
            self.0.set(button.pressed);
            Box::new(tile())
        }
    }

    let count = clicks.clone();
    let button = Button::new("Hold")
        .on_click(move || count.set(count.get() + 1))
        .button_style(Plain(pressed.clone()));
    let on = state(false);
    let mut host = Host::row(vec![
        AnyView::new(button),
        fader(&a, "a", &log),
        AnyView::new(Toggle::new(on.clone())),
    ]);
    host.touch(&[(1, Down, 50.0, 50.0)]);
    assert!(pressed.get());
    host.touch(&[(2, Down, 150.0, 50.0)]);
    host.touch(&[(2, Move, 150.0, 30.0)]);
    host.tick(700);
    assert!(pressed.get());
    near(&a, 0.7);
    assert_eq!(clicks.get(), 0);
    host.touch(&[(1, Up, 50.0, 50.0)]);
    assert!(!pressed.get());
    assert_eq!(clicks.get(), 1);
    // The other way round, with a toggle.
    let toggle = host.pipeline.accessibility_tree();
    let bounds = (toggle.nodes.iter())
        .find(|node| node.properties.role == AccessibilityRole::Switch)
        .expect("a switch")
        .bounds;
    let at = bounds.center();
    host.touch(&[(3, Down, at.x, at.y)]);
    host.touch(&[(2, Move, 150.0, 20.0)]);
    host.touch(&[(3, Up, at.x, at.y)]);
    assert!(on.get());
    host.touch(&[(2, Up, 150.0, 20.0)]);
    near(&a, 0.8);
    log.expect(&["a Started", "a Ended"]);
}

#[test]
fn a_button_goes_on_repeating_beside_another_finger() {
    let log = Log::default();
    let (a, count) = (state(0.5), Rc::new(Cell::new(0)));
    let counted = count.clone();
    let button = Button::new("More")
        .on_click(move || counted.set(counted.get() + 1))
        .repeat_while_pressed(Duration::from_millis(400), Duration::from_millis(100));
    let mut host = Host::row(vec![
        AnyView::new(button.frame(100.0, 100.0)),
        fader(&a, "a", &log),
    ]);
    host.touch(&[(1, Down, 50.0, 50.0)]);
    assert_eq!(count.get(), 1);
    host.touch(&[(2, Down, 150.0, 50.0)]);
    host.touch(&[(2, Move, 150.0, 30.0)]);
    host.tick(400);
    host.tick(100);
    assert_eq!(count.get(), 3);
    host.touch(&[(2, Up, 150.0, 30.0)]);
    host.tick(100);
    assert_eq!(count.get(), 4);
    host.touch(&[(1, Up, 50.0, 50.0)]);
    host.tick(1000);
    assert_eq!(count.get(), 4);
    near(&a, 0.7);
}

#[test]
fn a_control_that_goes_away_leaves_the_others_alone() {
    for disabled in [false, true] {
        let log = Log::default();
        let (a, b, step) = (state(0.5), state(0.5), state(0));
        let (goes, stays) = (fader(&a, "a", &log), fader(&b, "b", &log));
        let mut host = Host::row(vec![
            AnyView::new(live(&step, move |step| match step {
                0 => goes.clone(),
                _ if disabled => AnyView::new(goes.clone().disabled(true)),
                _ => AnyView::new(tile()),
            })),
            stays,
        ]);
        host.touch(&[(1, Down, 50.0, 50.0), (2, Down, 150.0, 50.0)]);
        host.touch(&[(1, Move, 50.0, 30.0), (2, Move, 150.0, 30.0)]);
        log.expect(&["a Started", "b Started"]);
        step.set(1);
        host.frame();
        log.expect(&["a Cancelled"]);
        near(&a, 0.5);
        host.touch(&[(1, Move, 50.0, 20.0), (2, Move, 150.0, 20.0)]);
        host.touch(&[(1, Up, 50.0, 20.0)]);
        host.touch(&[(2, Up, 150.0, 20.0)]);
        log.expect(&["b Ended"]);
        near(&a, 0.5);
        near(&b, 0.8);
    }
}

#[test]
fn a_view_inside_one_that_is_dragged_has_its_own_finger() {
    let log = Log::default();
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    let button = Button::new("Press")
        .on_click(move || count.set(count.get() + 1))
        .frame(100.0, 100.0);
    let card = HStack::new((
        tile(),
        button.clone(),
        tile().on_drag_gesture(DragGesture::new(), log.drags("handle")),
        button,
    ))
    .spacing(0.0)
    .on_drag_gesture(DragGesture::new(), log.drags("card"));
    let mut host = Host::new(card);
    host.touch(&[(1, Down, 50.0, 50.0)]);
    host.touch(&[(1, Move, 50.0, 70.0)]);
    log.expect(&["card starts", "card 0,20"]);
    host.touch(&[(2, Down, 150.0, 50.0)]);
    host.touch(&[(3, Down, 250.0, 50.0)]);
    host.touch(&[(3, Move, 270.0, 50.0), (1, Move, 50.0, 80.0)]);
    log.expect(&["handle starts", "handle 20,0", "card 0,30"]);
    host.touch(&[(2, Up, 150.0, 50.0)]);
    assert_eq!(clicks.get(), 1);
    // A finger that leaves the button wants the card, which has one.
    host.touch(&[(2, Down, 150.0, 50.0)]);
    host.touch(&[(2, Move, 150.0, 80.0)]);
    log.expect(&["card cancelled"]);
    host.touch(&[(2, Move, 150.0, 90.0), (1, Move, 50.0, 90.0)]);
    host.touch(&[(1, Up, 50.0, 90.0), (2, Up, 150.0, 90.0)]);
    host.touch(&[(3, Up, 270.0, 50.0)]);
    log.expect(&["handle ends"]);
    assert_eq!(clicks.get(), 1);
}

/// A scroll view of the size of its place.
fn list(content: impl View + Clone + 'static) -> AnyView {
    AnyView::new(ScrollView::new(AnyView::new(content)).content_size(100.0, 1000.0))
}

fn long() -> impl View + Clone {
    Rectangle::new().fill(Color::BLUE).frame(100.0, 1000.0)
}

#[test]
fn a_list_scrolls_beside_a_control() {
    let log = Log::default();
    let a = state(0.5);
    let mut host = Host::row(vec![list(long()), fader(&a, "a", &log), list(long())]);
    host.touch(&[(1, Down, 150.0, 50.0)]);
    host.touch(&[(1, Move, 150.0, 30.0)]);
    host.touch(&[(2, Down, 50.0, 90.0)]);
    host.touch(&[(2, Move, 50.0, 70.0), (1, Move, 150.0, 40.0)]);
    host.touch(&[(3, Down, 250.0, 90.0)]);
    host.touch(&[(3, Move, 250.0, 60.0), (2, Move, 50.0, 50.0)]);
    assert_eq!(host.scrolled(), [40.0, 30.0]);
    near(&a, 0.6);
    host.touch(&[(1, Up, 150.0, 40.0)]);
    host.touch(&[(2, Move, 50.0, 40.0)]);
    host.touch(&[(2, Up, 50.0, 40.0)]);
    host.touch(&[(3, Move, 250.0, 50.0)]);
    assert_eq!(host.scrolled()[1], 40.0);
    log.expect(&["a Started", "a Ended"]);

    // Two fingers in one list do not scroll it.
    let before = host.scrolled();
    host.touch(&[(2, Down, 250.0, 20.0)]);
    host.touch(&[(2, Move, 250.0, 80.0), (3, Move, 250.0, 20.0)]);
    assert_eq!(host.scrolled()[1], before[1]);
}

#[test]
fn a_page_stays_while_a_control_in_it_is_dragged() {
    let log = Log::default();
    let a = state(0.5);
    let content = VStack::new((
        fader(&a, "a", &log),
        list(long()).frame(100.0, 100.0),
        Rectangle::new().fill(Color::BLUE).frame(100.0, 800.0),
    ))
    .spacing(0.0);
    let mut host = Host::new(list(content).frame(100.0, 200.0));
    host.touch(&[(1, Down, 50.0, 60.0)]);
    host.touch(&[(1, Move, 50.0, 50.0)]);
    // The list inside scrolls, but at its end it does not pass that on.
    host.touch(&[(2, Down, 50.0, 180.0)]);
    host.touch(&[(2, Move, 50.0, 160.0)]);
    assert_eq!(host.scrolled(), [0.0, 20.0]);
    host.touch(&[(2, Move, 50.0, -1000.0)]);
    host.touch(&[(2, Move, 50.0, -1100.0)]);
    assert_eq!(host.scrolled(), [0.0, 900.0]);
    host.touch(&[(2, Up, 50.0, -1200.0)]);
    host.tick(16);
    assert_eq!(host.scrolled(), [0.0, 900.0]);
    host.touch(&[(1, Up, 50.0, 50.0)]);
    log.expect(&["a Started", "a Ended"]);
    // Nothing is held any more.
    host.touch(&[(2, Down, 50.0, 180.0)]);
    host.touch(&[(2, Move, 50.0, 150.0)]);
    assert_eq!(host.scrolled(), [30.0, 900.0]);
}

#[test]
fn a_page_with_nothing_else_to_scroll_stays_as_well() {
    let log = Log::default();
    let a = state(0.5);
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    let content = VStack::new((
        fader(&a, "a", &log),
        tile().on_click(move || count.set(count.get() + 1)),
        Rectangle::new().fill(Color::BLUE).frame(100.0, 800.0),
    ))
    .spacing(0.0);
    let mut host = Host::new(list(content).frame(100.0, 200.0));
    host.touch(&[(1, Down, 50.0, 60.0)]);
    host.touch(&[(1, Move, 50.0, 50.0)]);
    host.touch(&[(2, Down, 50.0, 180.0)]);
    host.touch(&[(2, Move, 50.0, 130.0)]);
    host.touch(&[(1, Up, 50.0, 50.0)]);
    // This finger has had its turn.
    host.touch(&[(2, Move, 50.0, 110.0)]);
    host.touch(&[(2, Up, 50.0, 110.0)]);
    assert_eq!(host.scrolled(), [0.0]);
    assert_eq!(clicks.get(), 0);
    near(&a, 0.6);
}

#[test]
fn a_page_that_scrolls_goes_on_beside_a_control_in_it() {
    let log = Log::default();
    let (a, b) = (state(0.5), state(0.5));
    let content = VStack::new((
        fader(&a, "a", &log),
        Slider::new(b.clone()).min(0.0).max(1.0).frame(100.0, 40.0),
        Rectangle::new().fill(Color::BLUE).frame(100.0, 860.0),
    ))
    .spacing(0.0);
    let mut host = Host::new(list(content).frame(100.0, 200.0));
    host.touch(&[(1, Down, 50.0, 190.0)]);
    host.touch(&[(1, Move, 50.0, 180.0)]);
    host.touch(&[(2, Down, 50.0, 50.0)]);
    host.touch(&[(2, Move, 50.0, 30.0), (1, Move, 50.0, 170.0)]);
    assert_eq!(host.scrolled(), [20.0]);
    near(&a, 0.7);
    // A finger that slips off the way of the slider ends nothing.
    host.touch(&[(3, Down, 50.0, 100.0)]);
    host.touch(&[(3, Move, 50.0, 80.0), (1, Move, 50.0, 160.0)]);
    assert_eq!(host.scrolled(), [30.0]);
    host.touch(&[(3, Up, 50.0, 80.0)]);
    host.touch(&[(1, Move, 50.0, 140.0)]);
    // It does not run on below the finger that is left.
    host.touch(&[(1, Up, 50.0, 120.0)]);
    let at = host.scrolled();
    host.tick(16);
    assert_eq!(host.scrolled(), at);
    host.touch(&[(2, Up, 50.0, 30.0)]);
    near(&a, 0.7);
    log.expect(&["a Started", "a Ended"]);
}

#[test]
fn two_fingers_on_one_view_pinch_beside_a_control() {
    let log = Log::default();
    let a = state(0.5);
    let pinches = log.clone();
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    // Photos in a list, which take a tap each.
    let photo = move || {
        let count = count.clone();
        tile().on_click(move || count.set(count.get() + 1))
    };
    let photos = VStack::new((photo(), photo(), long())).spacing(0.0);
    let view = ScrollView::new(AnyView::new(photos))
        .content_size(100.0, 1200.0)
        .frame(100.0, 200.0)
        .on_event(move |event| {
            if let Event::TouchGesture(TouchGesture::Pinch { phase, scale, .. }) = event {
                pinches.note(format!("{phase:?} {scale:.1}"));
            }
            matches!(event, Event::TouchGesture(TouchGesture::Pinch { .. }))
        });
    let mut host = Host::new(HStack::new((view, fader(&a, "a", &log))).spacing(0.0));
    host.touch(&[(1, Down, 150.0, 100.0)]);
    host.touch(&[(1, Move, 150.0, 80.0)]);
    host.touch(&[(2, Down, 50.0, 80.0)]);
    host.touch(&[(3, Down, 50.0, 120.0)]);
    log.expect(&["a Started"]);
    // Each has a photo, until both move and want the list.
    host.touch(&[(2, Move, 50.0, 70.0)]);
    assert_eq!(host.scrolled(), [10.0]);
    host.touch(&[(3, Move, 50.0, 130.0)]);
    host.touch(&[(3, Move, 50.0, 190.0), (1, Move, 150.0, 90.0)]);
    log.expect(&["Moved 2.0"]);
    let scrolled = host.scrolled();
    host.touch(&[(2, Up, 50.0, 70.0)]);
    log.expect(&["Ended 2.0"]);
    host.touch(&[(3, Move, 50.0, 100.0)]);
    host.touch(&[(3, Up, 50.0, 100.0)]);
    host.touch(&[(1, Up, 150.0, 90.0)]);
    log.expect(&["a Ended"]);
    near(&a, 0.6);
    assert_eq!(host.scrolled(), scrolled);
    assert_eq!(clicks.get(), 0);
}

#[test]
fn two_views_are_held_and_tapped_at_once() {
    let log = Log::default();
    let view = |name: &'static str| {
        let (held, tapped) = (log.clone(), log.clone());
        AnyView::new(
            tile()
                .on_long_press_gesture(LongPressGesture::new(), move |_| {
                    held.note(format!("{name} held"))
                })
                .on_tap_gesture(2, move |_| tapped.note(format!("{name} tapped twice"))),
        )
    };
    let mut host = Host::row(vec![view("a"), view("b"), view("c")]);
    host.touch(&[(1, Down, 50.0, 50.0)]);
    host.tick(300);
    host.touch(&[(2, Down, 150.0, 50.0), (3, Down, 250.0, 50.0)]);
    host.tick(200);
    log.expect(&["a held"]);
    host.touch(&[(3, Up, 250.0, 50.0)]);
    host.tick(300);
    log.expect(&["b held"]);
    assert!(!host.pipeline.has_active_animation());
    host.touch(&[(1, Up, 50.0, 50.0), (2, Up, 150.0, 50.0)]);

    host.now += 1000;
    for _ in 0..2 {
        host.touch(&[(1, Down, 50.0, 50.0)]);
        host.touch(&[(2, Down, 150.0, 50.0)]);
        host.touch(&[(1, Up, 50.0, 50.0)]);
        host.touch(&[(2, Up, 150.0, 50.0)]);
    }
    log.expect(&["a tapped twice", "b tapped twice"]);

    // Two on one view are neither taps nor a long press.
    for _ in 0..2 {
        host.touch(&[(1, Down, 20.0, 50.0), (2, Down, 80.0, 50.0)]);
        host.touch(&[(1, Up, 20.0, 50.0), (2, Up, 80.0, 50.0)]);
    }
    host.touch(&[(1, Down, 20.0, 50.0), (2, Down, 80.0, 50.0)]);
    host.tick(1000);
    log.expect(&[]);
}

#[test]
fn escape_and_the_system_end_all_drags() {
    for way in 0..3 {
        let log = Log::default();
        let (a, b) = (state(0.5), state(0.5));
        let mut host = Host::row(vec![fader(&a, "a", &log), fader(&b, "b", &log)]);
        host.touch(&[(1, Down, 50.0, 50.0), (2, Down, 150.0, 50.0)]);
        host.touch(&[(1, Move, 50.0, 30.0), (2, Move, 150.0, 30.0)]);
        log.expect(&["a Started", "b Started"]);
        match way {
            0 => assert!(host.key(KeyCode::Escape)),
            1 => {
                host.send(Event::Focus(FocusEvent::Lost));
            }
            _ => host.touch(&[(1, Cancel, 50.0, 30.0), (2, Cancel, 150.0, 30.0)]),
        }
        log.expect(&["a Cancelled", "b Cancelled"]);
        host.touch(&[(1, Move, 50.0, 10.0), (2, Move, 150.0, 10.0)]);
        host.touch(&[(1, Up, 50.0, 10.0), (2, Up, 150.0, 10.0)]);
        log.expect(&[]);
        near(&a, 0.5);
        near(&b, 0.5);
    }
}

#[test]
fn the_mouse_goes_beside_a_finger_but_not_on_the_same_view() {
    let log = Log::default();
    let (a, b) = (state(0.5), state(0.5));
    let mut host = Host::row(vec![fader(&a, "a", &log), fader(&b, "b", &log)]);
    let press = |x| {
        Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y: 50.0,
            click_count: 1,
        })
    };
    host.touch(&[(1, Down, 50.0, 50.0)]);
    host.touch(&[(1, Move, 50.0, 30.0)]);
    host.send(press(150.0));
    host.send(Event::Mouse(MouseEvent::Moved { x: 150.0, y: 40.0 }));
    host.touch(&[(1, Move, 50.0, 20.0)]);
    near(&a, 0.8);
    near(&b, 0.6);
    host.send(Event::Mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Left,
        x: 150.0,
        y: 40.0,
        click_count: 1,
    }));
    log.expect(&["a Started", "b Started", "b Ended"]);
    host.send(press(50.0));
    log.expect(&["a Cancelled", "a Started"]);
    host.touch(&[(1, Move, 50.0, 10.0)]);
    near(&a, 0.5);
}

#[test]
fn a_finger_that_rests_beside_them_keeps_nobody_from_a_field_or_a_tab() {
    let (name, tab) = (state(String::from("bc")), state(0_usize));
    let field = TextField::new(name.clone()).frame(100.0, 100.0);
    let mut host = Host::row(vec![AnyView::new(field)]);
    host.touch(&[(1, Down, 350.0, 150.0)]);
    // The tap puts the caret before the text.
    host.touch(&[(2, Down, 1.0, 50.0)]);
    host.touch(&[(2, Up, 1.0, 50.0)]);
    host.send(Event::Keyboard(KeyEvent::Char { c: 'a' }));
    assert_eq!(name.get(), "abc");

    let items = vec![TabItem::new("One", tile), TabItem::new("Two", tile)];
    let tabs = TabView::with_selected_index(items, tab.clone());
    let mut host = Host::new(HStack::new((tabs.frame(300.0, 200.0), tile())).spacing(0.0));
    let nodes = host.pipeline.accessibility_tree().nodes;
    let at = nodes
        .iter()
        .find(|node| node.properties.label == "Two")
        .expect("a tab")
        .bounds
        .center();
    host.touch(&[(1, Down, 350.0, 50.0)]);
    host.touch(&[(2, Down, at.x, at.y)]);
    host.touch(&[(2, Up, at.x, at.y)]);
    assert_eq!(tab.get(), 1);
}

#[test]
fn two_fingers_on_one_item_do_not_lift_it() {
    for fingers in [1, 2] {
        let dropped = Rc::new(Cell::new(false));
        let item = AnyView::new(tile().draggable(String::from("item")));
        let drop = dropped.clone();
        let target = tile().drop_destination(move |_: String, _| drop.set(true));
        let mut host = Host::row(vec![item, AnyView::new(target)]);
        // They come down in one frame.
        let down = [(1, Down, 30.0, 50.0), (2, Down, 70.0, 50.0)];
        host.touch(&down[..fingers]);
        host.tick(1000);
        host.touch(&[(1, Move, 150.0, 50.0)]);
        host.touch(&[(1, Up, 150.0, 50.0)]);
        assert_eq!(dropped.get(), fingers == 1);
    }
}

#[test]
fn a_page_scrolls_again_once_the_control_is_gone() {
    let log = Log::default();
    let (a, step) = (state(0.5), state(0));
    let control = fader(&a, "a", &log);
    let content = VStack::new((
        live(&step, move |step| match step {
            0 => control.clone(),
            _ => AnyView::new(tile()),
        }),
        long(),
    ))
    .spacing(0.0);
    for escape in [false, true] {
        step.set(0);
        let mut host = Host::new(list(content.clone()).frame(100.0, 200.0));
        host.touch(&[(1, Down, 50.0, 60.0)]);
        host.touch(&[(1, Move, 50.0, 50.0)]);
        if escape {
            host.key(KeyCode::Escape);
        } else {
            step.set(1);
            host.frame();
        }
        log.expect(&["a Started", "a Cancelled"]);
        // The first finger still rests there.
        host.touch(&[(2, Down, 50.0, 180.0)]);
        host.touch(&[(2, Move, 50.0, 150.0)]);
        assert_eq!(host.scrolled(), [30.0], "escape: {escape}");
    }
}

#[test]
fn a_list_at_its_end_stays_as_well() {
    let log = Log::default();
    let a = state(0.5);
    let inner = VStack::new((fader(&a, "a", &log), long())).spacing(0.0);
    let content = VStack::new((long(), list(inner).frame(100.0, 150.0), long())).spacing(0.0);
    let mut host = Host::new(
        ScrollView::new(AnyView::new(content))
            .content_size(100.0, 2150.0)
            .frame(100.0, 200.0),
    );
    // Bring the list into view.
    host.touch(&[(9, Down, 50.0, 190.0)]);
    host.touch(&[(9, Move, 50.0, -800.0)]);
    host.now += 1000;
    host.touch(&[(9, Up, 50.0, -800.0)]);
    assert_eq!(host.scrolled(), [990.0, 0.0]);
    // It cannot go further, so the page around it moves.
    host.touch(&[(1, Down, 50.0, 140.0)]);
    host.touch(&[(1, Move, 50.0, 150.0)]);
    assert_eq!(host.scrolled(), [980.0, 0.0]);
    host.touch(&[(2, Down, 50.0, 80.0)]);
    host.touch(&[(2, Move, 50.0, 60.0)]);
    log.expect(&["a Started"]);
    host.touch(&[(1, Move, 50.0, 100.0)]);
    assert_eq!(host.scrolled()[1], 0.0, "a finger drags a control in it");
}

#[test]
fn views_around_one_that_goes_away_hear_of_the_end() {
    let log = Log::default();
    let step = state(0);
    let notes = log.clone();
    let photo = |tag: i32| {
        live(&step, move |step| match step {
            // Another kind of view, so that the first one goes.
            1 if tag == 0 => AnyView::new(Text::new("gone").frame(100.0, 100.0)),
            _ => AnyView::new(tile()),
        })
    };
    let photos = HStack::new((photo(0), photo(1)))
        .spacing(0.0)
        .on_event(move |event| {
            if let Event::TouchGesture(
                TouchGesture::Pinch { phase, .. } | TouchGesture::Scroll { phase, .. },
            ) = event
            {
                notes.note(format!("{phase:?}"));
            }
            matches!(event, Event::TouchGesture(_))
        });
    let mut host = Host::new(photos);
    for gone in [1, 2] {
        step.set(0);
        host.frame();
        let (x, y) = if gone == 1 {
            (50.0, 150.0)
        } else {
            (150.0, 50.0)
        };
        host.touch(&[(1, Down, x, 50.0), (2, Down, y, 50.0)]);
        host.touch(&[(1, Move, x, 60.0)]);
        log.expect(&["Moved"]);
        step.set(1);
        host.frame();
        host.touch(&[(1, Move, x, 70.0), (2, Move, y, 40.0)]);
        host.touch(&[(1, Up, x, 70.0), (2, Up, y, 40.0)]);
        if gone == 1 {
            log.expect(&["Cancelled"]);
        } else {
            log.expect(&["Moved", "Cancelled"]);
        }
    }
}

#[test]
fn a_pulled_list_comes_back_when_its_row_goes_away() {
    let (step, refreshing) = (state(0), state(false));
    let row = live(&step, |step| match step {
        0 => AnyView::new(tile()),
        _ => AnyView::new(Text::new("gone").frame(100.0, 100.0)),
    });
    let content = VStack::new((row, long())).spacing(0.0);
    let page = ScrollView::new(AnyView::new(content))
        .content_size(100.0, 1100.0)
        .refreshable(refreshing.clone(), || {});
    let mut host = Host::new(page.frame(100.0, 200.0));
    host.touch(&[(1, Down, 50.0, 20.0)]);
    host.touch(&[(1, Move, 50.0, 60.0)]);
    step.set(1);
    host.frame();
    host.touch(&[(1, Move, 50.0, 62.0)]);
    host.touch(&[(1, Up, 50.0, 62.0)]);
    host.tick(1000);
    assert!(!refreshing.get());
    // The next finger can pull it.
    host.touch(&[(2, Down, 50.0, 20.0)]);
    host.touch(&[(2, Move, 50.0, 190.0)]);
    host.touch(&[(2, Up, 50.0, 190.0)]);
    assert!(refreshing.get());
}

#[test]
fn a_number_that_is_used_again_in_the_same_frame_is_a_new_finger() {
    let log = Log::default();
    let notes = log.clone();
    let held = tile().on_long_press_gesture(LongPressGesture::new(), move |_| notes.note("held"));
    let handle = tile().on_drag_gesture(DragGesture::new(), log.drags("b"));
    let mut host = Host::row(vec![AnyView::new(held), AnyView::new(handle)]);
    host.touch(&[(1, Down, 50.0, 50.0)]);
    host.touch(&[(1, Up, 50.0, 50.0), (1, Down, 150.0, 50.0)]);
    host.touch(&[(1, Move, 150.0, 70.0)]);
    log.expect(&["b starts", "b 0,20"]);
    host.touch(&[(1, Up, 150.0, 70.0), (1, Down, 50.0, 50.0)]);
    host.tick(1000);
    log.expect(&["b ends", "held"]);
}
