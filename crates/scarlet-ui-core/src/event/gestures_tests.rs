use super::*;
use crate::element::ComponentElement;
use crate::event::{ScrollSource, WheelPhase};
use crate::pipeline::RenderingPipeline;
use crate::prelude::*;
use crate::state::generate_state_id;
use crate::testing::alloc_counter::measure_allocations;
use crate::views::ScrollViewRenderObject;
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use core::any::Any;
use core::cell::RefCell;
use core::time::Duration;

const NOTHING: [&str; 0] = [];

/// What was reported so far.
#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn note(&self, line: impl Into<String>) {
        self.0.borrow_mut().push(line.into());
    }

    fn noting(&self, line: &'static str) -> impl Fn() + Clone + 'static {
        let log = self.clone();
        move || log.note(line)
    }

    /// Reports the phase and the distance of drags.
    fn drags(&self) -> impl Fn(DragEvent) + 'static {
        let log = self.clone();
        move |drag| {
            let Offset { dx, dy } = drag.translation;
            assert_eq!(drag.location, drag.start + drag.translation);
            log.note(match drag.phase {
                GesturePhase::Started => format!("start {},{}", drag.start.x, drag.start.y),
                GesturePhase::Moved => format!("move {dx},{dy}"),
                GesturePhase::Ended => format!("end {dx},{dy}"),
                GesturePhase::Cancelled => "cancel".into(),
            });
        }
    }

    #[track_caller]
    fn expect<const N: usize>(&self, expected: [&str; N]) {
        assert_eq!(self.0.take(), expected);
    }

    /// How often something begins, ends and is cancelled.
    fn counts(&self) -> (usize, usize, usize) {
        let lines = self.0.take();
        let count = |word: &str| lines.iter().filter(|line| line.starts_with(word)).count();
        (count("start"), count("end"), count("cancel"))
    }
}

struct Host {
    pipeline: RenderingPipeline,
    now: u64,
}

fn window(content: impl View + Clone) -> Box<dyn Element> {
    Window::new("Test", content)
        .decorated(false)
        .size(Size::new(300.0, 200.0))
        .create_element()
}

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window(content));
        pipeline.layout_initial();
        let mut host = Self { pipeline, now: 1 };
        host.frame();
        host
    }

    /// Views below each other from the top left corner.
    fn column(views: Vec<Box<dyn View>>) -> Self {
        Self::new(
            VStack::new(views)
                .spacing(0.0)
                .alignment(Alignment::TopLeading)
                .frame(300.0, 200.0)
                .content_alignment(Alignment::TopLeading),
        )
    }

    fn one(view: impl View + Clone) -> Self {
        Self::column(vec![Box::new(view)])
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

    fn button(&mut self, button: MouseButton, down: bool, x: f32, y: f32, click_count: u8) {
        self.send(Event::Mouse(if down {
            MouseEvent::ButtonPressed {
                button,
                x,
                y,
                click_count,
            }
        } else {
            MouseEvent::ButtonReleased {
                button,
                x,
                y,
                click_count,
            }
        }));
    }

    fn press(&mut self, x: f32, y: f32) {
        self.button(MouseButton::Left, true, x, y, 1);
    }

    fn release(&mut self, x: f32, y: f32) {
        self.button(MouseButton::Left, false, x, y, 1);
    }

    fn move_to(&mut self, x: f32, y: f32) -> bool {
        self.send(Event::Mouse(MouseEvent::Moved { x, y }))
    }

    fn click(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.press(x, y);
        self.release(x, y);
    }

    fn wheel(&mut self, x: f32, y: f32, delta_y: f32) {
        self.send(Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y,
            x,
            y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        }));
    }

    fn key(&mut self, keycode: KeyCode) -> bool {
        self.send(Event::Keyboard(KeyEvent::Pressed {
            keycode,
            modifiers: KeyModifiers::empty(),
        }))
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
        self.now += 10_000_000;
        let change = TouchChange::new(0, self.now, self.now, id, phase, x, y, None, None);
        self.send(Event::TouchFrame(TouchFrame::new(
            0,
            self.now,
            self.now,
            vec![change],
        )));
    }

    /// A finger that goes from one place to another in steps.
    fn swipe(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.touch(1, TouchPhase::Down, from.0, from.1);
        for step in 1..=4 {
            let part = step as f32 / 4.0;
            self.touch(
                1,
                TouchPhase::Move,
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            );
        }
        self.touch(1, TouchPhase::Up, to.0, to.1);
    }
}

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn tile() -> impl View + Clone {
    Rectangle::new().fill(Color::BLUE).frame(100.0, 40.0)
}

/// Describes its content from a state.
#[derive(Clone)]
struct Live<T: Clone + 'static> {
    state: State<T>,
    content: Rc<dyn Fn(T) -> Box<dyn View>>,
}

fn live<T: Clone + 'static, V: View>(
    state: &State<T>,
    content: impl Fn(T) -> V + 'static,
) -> Live<T> {
    Live {
        state: state.clone(),
        content: Rc::new(move |value| Box::new(content(value))),
    }
}

impl<T: Clone + 'static> View for Live<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            |view: &Self| (view.content)(view.state.get()),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

mod drag {
    use super::*;

    #[test]
    fn a_drag_begins_after_some_distance_and_loses_none_of_it() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(tile()),
            Box::new(tile().on_drag_gesture(DragGesture::new(), log.drags())),
        ]);
        host.press(20.0, 50.0);
        host.move_to(23.0, 50.0);
        log.expect(NOTHING);
        assert!(host.move_to(28.0, 50.0), "the pointer is taken");
        log.expect(["start 20,10", "move 8,0"]);
        host.move_to(28.0, 50.0);
        log.expect(NOTHING);
        // It goes on outside of the view and of the window.
        host.move_to(-30.0, 52.0);
        host.send(Event::Mouse(MouseEvent::Exited { x: -30.0, y: 52.0 }));
        host.release(-32.0, 52.0);
        log.expect(["move -50,2", "move -52,2", "end -52,2"]);
        host.move_to(40.0, 50.0);
        host.release(40.0, 50.0);
        log.expect(NOTHING);
        // Without a movement it was a click.
        host.click(20.0, 50.0);
        log.expect(NOTHING);
    }

    #[test]
    fn an_event_tells_all_about_the_drag() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let events = seen.clone();
        let mut host = Host::one(
            tile().on_drag_gesture(DragGesture::new().minimum_distance(20.0), move |drag| {
                events.borrow_mut().push(drag)
            }),
        );
        host.button(MouseButton::Left, true, 10.0, 10.0, 2);
        host.move_to(25.0, 10.0);
        assert!(seen.borrow().is_empty());
        host.move_to(30.0, 10.0);
        let drag = seen.borrow()[1];
        assert_eq!(drag.start, Point::new(10.0, 10.0));
        assert_eq!(drag.location, Point::new(30.0, 10.0));
        assert_eq!(drag.size, Size::new(100.0, 40.0));
        assert_eq!(drag.click_count, 2);
        assert_eq!(drag.pointer, PointerKind::Mouse);
        assert_eq!(drag.modifiers, KeyModifiers::empty());
    }

    #[test]
    fn a_distance_of_zero_begins_with_the_press_and_leaves_no_capture() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(tile().on_drag_gesture(DragGesture::new().minimum_distance(0.0), log.drags())),
            Box::new(
                Button::new("Press")
                    .on_click(log.noting("click"))
                    .frame(100.0, 40.0)
                    .on_hover(log.noting("hover")),
            ),
        ]);
        host.press(20.0, 10.0);
        log.expect(["start 20,10"]);
        host.release(20.0, 10.0);
        log.expect(["end 0,0"]);
        host.press(20.0, 10.0);
        host.move_to(21.0, 10.0);
        host.release(20.0, 60.0);
        log.expect(["start 20,10", "move 1,0", "move 0,50", "end 0,50", "hover"]);
        host.click(20.0, 60.0);
        log.expect(["click"]);
    }

    #[test]
    fn modifier_keys_count_as_movement() {
        let log = Log::default();
        let write = log.clone();
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), move |drag| {
                    write.note(format!("{:?} {}", drag.phase, drag.modifiers.shift));
                })
                .on_key({
                    let log = log.clone();
                    move |_| {
                        log.note("key");
                        false
                    }
                }),
        );
        host.press(20.0, 10.0);
        host.move_to(30.0, 10.0);
        log.expect(["Started false", "Moved false"]);
        host.send(Event::ModifiersChanged(KeyModifiers::SHIFT));
        log.expect(["Moved true"]);
        // Some platforms only tell with a key.
        host.send(Event::Keyboard(KeyEvent::Released {
            keycode: KeyCode::Char('a'),
            modifiers: KeyModifiers::empty(),
        }));
        assert_eq!(log.0.take().last().unwrap(), "Moved false");
        host.release(30.0, 10.0);
        log.expect(["Ended false"]);
    }

    #[test]
    fn scaled_and_turned_views_get_their_own_coordinates() {
        let log = Log::default();
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), log.drags())
                .scale_effect(0.5),
        );
        // The middle stays where it is.
        host.press(50.0, 20.0);
        host.move_to(60.0, 20.0);
        host.release(60.0, 20.0);
        log.expect(["start 50,20", "move 20,0", "end 20,0"]);
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), log.drags())
                .rotation_effect(90.0),
        );
        host.press(50.0, 20.0);
        host.move_to(50.0, 40.0);
        log.expect(["start 50,20", "move 20,0"]);
    }

    #[test]
    fn a_scrolled_view_gets_its_own_coordinates() {
        let log = Log::default();
        let rows = VStack::new(vec![
            Box::new(Rectangle::new().fill(Color::RED).frame(300.0, 300.0)) as Box<dyn View>,
            Box::new(tile().on_drag_gesture(DragGesture::new(), log.drags())),
        ])
        .spacing(0.0)
        .alignment(Alignment::TopLeading);
        let mut host = Host::one(
            ScrollView::new(rows)
                .content_size(300.0, 340.0)
                .frame(300.0, 200.0),
        );
        host.wheel(20.0, 100.0, -1000.0);
        host.press(20.0, 170.0);
        host.move_to(20.0, 190.0);
        host.release(20.0, 190.0);
        log.expect(["start 20,10", "move 0,20", "end 0,20"]);
    }

    #[test]
    fn a_view_that_follows_its_drag_does_not_disturb_it() {
        let log = Log::default();
        let at = state((0.0, 60.0));
        let (write, moved) = (log.clone(), at.clone());
        let mut host = Host::one(live(&at, move |(x, height)| {
            let (write, moved) = (write.clone(), moved.clone());
            Rectangle::new()
                .fill(Color::BLUE)
                .frame(60.0, height)
                .on_drag_gesture(DragGesture::new(), move |drag| {
                    moved.set((drag.translation.dx, 60.0 + drag.translation.dy));
                    write.note(format!("{} of {}", drag.translation.dx, drag.size.height));
                })
                .offset(x, 0.0)
        }));
        host.press(20.0, 10.0);
        for x in [30.0, 60.0, 90.0] {
            host.move_to(x, x);
        }
        host.release(90.0, 90.0);
        log.expect(["0 of 60", "10 of 60", "40 of 60", "70 of 60", "70 of 60"]);
        assert_eq!(at.get(), (70.0, 140.0));
        host.press(100.0, 100.0);
        host.move_to(110.0, 100.0);
        log.expect(["0 of 140", "10 of 140"]);
    }

    #[test]
    fn a_finger_drags_as_far_as_it_moves() {
        let log = Log::default();
        let mut host = Host::one(tile().on_drag_gesture(DragGesture::new(), log.drags()));
        host.touch(1, TouchPhase::Down, 20.0, 10.0);
        host.touch(1, TouchPhase::Move, 26.0, 10.0);
        log.expect(NOTHING);
        host.touch(1, TouchPhase::Move, 30.0, 10.0);
        host.touch(1, TouchPhase::Move, 30.0, 150.0);
        host.touch(1, TouchPhase::Up, 32.0, 150.0);
        log.expect([
            "start 20,10",
            "move 10,0",
            "move 10,140",
            "move 12,140",
            "end 12,140",
        ]);
        // The next one begins anew.
        host.swipe((20.0, 20.0), (60.0, 20.0));
        assert_eq!(log.counts(), (1, 1, 0));
        // A finger can be asked to go further.
        let mut host = Host::one(
            tile().on_drag_gesture(DragGesture::new().minimum_distance(30.0), log.drags()),
        );
        host.swipe((20.0, 20.0), (44.0, 20.0));
        log.expect(NOTHING);
        host.swipe((20.0, 20.0), (60.0, 20.0));
        log.expect(["start 20,20", "move 30,0", "move 40,0", "end 40,0"]);
    }

    #[test]
    fn several_changes_in_one_frame_make_a_whole_drag() {
        let log = Log::default();
        let mut host = Host::one(tile().on_drag_gesture(DragGesture::new(), log.drags()));
        let change = |phase, x, now| TouchChange::new(0, now, now, 1, phase, x, 10.0, None, None);
        host.send(Event::TouchFrame(TouchFrame::new(
            0,
            1,
            1,
            vec![
                change(TouchPhase::Down, 20.0, 1),
                change(TouchPhase::Move, 40.0, 2),
                change(TouchPhase::Up, 50.0, 3),
            ],
        )));
        log.expect(["start 20,10", "move 20,0", "move 30,0", "end 30,0"]);
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        log.expect(["start 20,10", "move 20,0"]);
    }

    #[test]
    fn a_moving_drag_does_not_allocate() {
        let count = Rc::new(core::cell::Cell::new(0));
        let moves = count.clone();
        let mut host = Host::one(
            tile().on_drag_gesture(DragGesture::new(), move |_| moves.set(moves.get() + 1)),
        );
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        let mut events = (0..100).map(|step| {
            Event::Mouse(MouseEvent::Moved {
                x: step as f32,
                y: 10.0,
            })
        });
        host.pipeline.handle_event(&events.next().unwrap());
        let work = measure_allocations(|| {
            for event in events {
                host.pipeline.handle_event(&event);
            }
        });
        assert_eq!(count.get(), 2 + 100);
        assert_eq!(work.allocations, 0);
        assert!(!host.pipeline.has_active_animation(), "nothing to wait for");
    }
}

#[test]
fn several_fingers_drag_without_allocating() {
    let count = Rc::new(core::cell::Cell::new(0));
    let view = || {
        let moves = count.clone();
        tile().on_drag_gesture(DragGesture::new(), move |_| moves.set(moves.get() + 1))
    };
    let mut host = Host::column(vec![Box::new(view()), Box::new(view())]);
    host.touch(1, TouchPhase::Down, 20.0, 20.0);
    host.touch(2, TouchPhase::Down, 20.0, 60.0);
    host.touch(1, TouchPhase::Move, 40.0, 20.0);
    host.touch(2, TouchPhase::Move, 40.0, 60.0);
    let frames: Vec<_> = (0..100_u32)
        .map(|step| {
            let (now, x) = (host.now + 1 + u64::from(step), 41.0 + step as f32);
            let change =
                |id, y| TouchChange::new(0, now, now, id, TouchPhase::Move, x, y, None, None);
            let changes = vec![change(1, 20.0), change(2, 60.0)];
            Event::TouchFrame(TouchFrame::new(0, now, now, changes))
        })
        .collect();
    host.pipeline.handle_event(&frames[0]);
    count.set(0);
    let work = measure_allocations(|| {
        for frame in &frames[1..] {
            host.pipeline.handle_event(frame);
        }
    });
    assert_eq!(count.get(), 2 * 99);
    assert_eq!(work.allocations, 0);
    assert!(!host.pipeline.has_active_animation(), "nothing to wait for");
}

#[test]
fn a_press_without_gestures_costs_no_memory() {
    let mut tree = ElementTree::new();
    tree.set_root(window(Button::new("Press").frame(300.0, 200.0)));
    let mut events = EventDispatcher::new();
    for down in [true, false] {
        let (button, x, y, click_count) = (MouseButton::Left, 50.0, 50.0, 1);
        events.dispatch(
            &mut tree,
            &Event::Mouse(if down {
                MouseEvent::ButtonPressed {
                    button,
                    x,
                    y,
                    click_count,
                }
            } else {
                MouseEvent::ButtonReleased {
                    button,
                    x,
                    y,
                    click_count,
                }
            }),
        );
        assert_eq!(events.gestures.armed.capacity(), 0);
        assert!(!events.gesture_needs_ticks());
    }
}

mod cancel {
    use super::*;

    #[test]
    fn keys_buttons_and_the_focus_cancel_once() {
        let log = Log::default();
        let ways: [fn(&mut Host); 4] = [
            |host| assert!(host.key(KeyCode::Escape), "Escape is used up"),
            |host| host.button(MouseButton::Right, true, 40.0, 10.0, 1),
            |host| {
                host.send(Event::Focus(FocusEvent::Lost));
            },
            |host| {
                host.send(Event::Mouse(MouseEvent::ButtonCancelled {
                    button: MouseButton::Left,
                    x: 40.0,
                    y: 10.0,
                }));
            },
        ];
        for (index, way) in ways.into_iter().enumerate() {
            let mut host = Host::one(
                tile()
                    .on_drag_gesture(DragGesture::new(), log.drags())
                    .on_click(log.noting("click")),
            );
            host.press(20.0, 10.0);
            host.move_to(40.0, 10.0);
            log.expect(["start 20,10", "move 20,0"]);
            way(&mut host);
            log.expect(["cancel"]);
            host.move_to(50.0, 10.0);
            if index < 2 {
                // The button is still down.
                host.release(50.0, 10.0);
                log.expect(NOTHING);
            }
            host.press(20.0, 10.0);
            host.move_to(40.0, 10.0);
            host.release(40.0, 10.0);
            assert_eq!(log.counts(), (1, 1, 0), "the next drag after way {index}");
        }
    }

    #[test]
    fn escape_that_ends_a_drag_does_not_close_the_sheet_as_well() {
        let log = Log::default();
        let open = state(true);
        let drags = log.clone();
        let mut host = Host::one(tile().sheet(open.clone(), move || {
            tile().on_drag_gesture(DragGesture::new(), drags.drags())
        }));
        host.tick(1000);
        host.press(150.0, 100.0);
        host.move_to(160.0, 100.0);
        assert_eq!(log.counts(), (1, 0, 0));
        host.key(KeyCode::Escape);
        host.key(KeyCode::Escape);
        assert!(open.get(), "the key is still down");
        assert_eq!(log.counts(), (0, 0, 1));
        host.release(160.0, 100.0);
        host.send(Event::Keyboard(KeyEvent::Released {
            keycode: KeyCode::Escape,
            modifiers: KeyModifiers::empty(),
        }));
        host.key(KeyCode::Escape);
        assert!(!open.get());
    }

    #[test]
    fn a_missed_release_does_not_join_two_drags() {
        let log = Log::default();
        let mut host = Host::one(tile().on_drag_gesture(DragGesture::new(), log.drags()));
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        host.press(20.0, 20.0);
        host.move_to(40.0, 20.0);
        host.release(40.0, 20.0);
        log.expect([
            "start 20,10",
            "move 20,0",
            "cancel",
            "start 20,20",
            "move 20,0",
            "end 20,0",
        ]);
    }

    #[test]
    fn a_second_finger_or_a_lost_one_cancels() {
        let log = Log::default();
        let mut host = Host::one(tile().on_drag_gesture(DragGesture::new(), log.drags()));
        host.touch(1, TouchPhase::Down, 20.0, 10.0);
        host.touch(1, TouchPhase::Move, 40.0, 10.0);
        host.touch(2, TouchPhase::Down, 60.0, 10.0);
        host.touch(1, TouchPhase::Move, 50.0, 10.0);
        host.touch(2, TouchPhase::Up, 60.0, 10.0);
        host.touch(1, TouchPhase::Up, 50.0, 10.0);
        log.expect(["start 20,10", "move 20,0", "cancel"]);
        host.touch(1, TouchPhase::Down, 20.0, 10.0);
        host.touch(1, TouchPhase::Move, 40.0, 10.0);
        host.touch(1, TouchPhase::Cancel, 40.0, 10.0);
        log.expect(["start 20,10", "move 20,0", "cancel"]);
        host.touch(1, TouchPhase::Down, 20.0, 10.0);
        host.touch(1, TouchPhase::Move, 40.0, 10.0);
        assert!(host.key(KeyCode::Escape));
        host.touch(1, TouchPhase::Move, 80.0, 10.0);
        host.touch(1, TouchPhase::Up, 80.0, 10.0);
        log.expect(["start 20,10", "move 20,0", "cancel"]);
    }

    #[test]
    fn a_view_that_is_disabled_removed_or_covered_cancels() {
        type Content = fn(u32, &State<bool>, Box<dyn Fn(DragEvent)>) -> Box<dyn View>;
        let ways: [Content; 4] = [
            |step, _, drags| {
                Box::new(
                    tile()
                        .on_drag_gesture(DragGesture::new(), drags)
                        .disabled(step == 1),
                )
            },
            |step, _, drags| {
                if step == 1 {
                    return Box::new(tile());
                }
                Box::new(tile().on_drag_gesture(DragGesture::new(), drags))
            },
            // Stays in the tree until it has faded.
            |step, _, drags| {
                let dragged = tile()
                    .on_drag_gesture(DragGesture::new(), drags)
                    .transition(Transition::opacity());
                let views: Vec<Box<dyn View>> = match step {
                    1 => Vec::new(),
                    _ => vec![Box::new(dragged)],
                };
                Box::new(VStack::new(views))
            },
            |_, covered, drags| {
                Box::new(
                    tile()
                        .on_drag_gesture(DragGesture::new(), drags)
                        .sheet(covered.clone(), tile),
                )
            },
        ];
        for (index, way) in ways.into_iter().enumerate() {
            for touch in [false, true] {
                let log = Log::default();
                let (step, covered) = (state(0), state(false));
                let (drags, cover) = (log.clone(), covered.clone());
                let mut host = Host::one(live(&step, move |step| {
                    AnyView::from(way(step, &cover, Box::new(drags.drags())))
                }));
                if touch {
                    host.touch(1, TouchPhase::Down, 20.0, 10.0);
                    host.touch(1, TouchPhase::Move, 40.0, 10.0);
                } else {
                    host.press(20.0, 10.0);
                    host.move_to(40.0, 10.0);
                }
                assert_eq!(log.counts(), (1, 0, 0), "way {index}, touch {touch}");
                with_animation(Animation::ease_out(Duration::from_millis(200)), || {
                    step.set(1);
                    covered.set(true);
                });
                host.frame();
                assert_eq!(log.counts(), (0, 0, 1), "way {index}, touch {touch}");
                if touch {
                    host.touch(1, TouchPhase::Move, 60.0, 10.0);
                    host.touch(1, TouchPhase::Up, 60.0, 10.0);
                } else {
                    host.move_to(60.0, 10.0);
                    host.release(60.0, 10.0);
                }
                host.tick(1000);
                step.set(2);
                covered.set(false);
                host.tick(1000);
                log.expect(NOTHING);
            }
        }
    }

    #[test]
    fn a_view_with_another_gesture_in_its_place_cancels() {
        let log = Log::default();
        let step = state(0);
        let write = log.clone();
        let mut host = Host::one(live(&step, move |step| match step {
            0 => tile().on_drag_gesture(DragGesture::new(), write.drags()),
            _ => tile().on_tap_gesture(1, |_| {}),
        }));
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        step.set(1);
        host.frame();
        assert_eq!(log.counts(), (1, 0, 1));
        host.move_to(60.0, 10.0);
        host.release(60.0, 10.0);
        log.expect(NOTHING);
    }

    #[test]
    fn a_new_root_leaves_nothing_behind() {
        let log = Log::default();
        let mut host = Host::one(tile().on_drag_gesture(DragGesture::new(), log.drags()));
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        host.pipeline.set_root(window(
            tile()
                .on_click(log.noting("click"))
                .frame(300.0, 200.0)
                .content_alignment(Alignment::TopLeading),
        ));
        host.pipeline.layout_initial();
        host.frame();
        log.expect(["start 20,10", "move 20,0", "cancel"]);
        host.click(20.0, 10.0);
        log.expect(["click"]);
        drop(host);
        let mut host = Host::one(tile().on_drag_gesture(DragGesture::new(), log.drags()));
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        drop(host);
        log.expect(["start 20,10", "move 20,0", "cancel"]);
    }

    #[test]
    fn a_context_menu_ends_the_drag_and_its_press() {
        let log = Log::default();
        let menu = Menu::new(vec![MenuItemContent::new("Copy")]);
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), log.drags())
                .context_menu(menu),
        );
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        host.button(MouseButton::Right, true, 40.0, 10.0, 1);
        assert!(host.pipeline.context_menu_is_open());
        log.expect(["start 20,10", "move 20,0", "cancel"]);
        host.key(KeyCode::Escape);
        host.release(40.0, 10.0);
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        log.expect(["start 20,10", "move 20,0"]);
    }

    #[test]
    fn a_disabled_view_is_not_dragged() {
        let log = Log::default();
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), log.drags())
                .disabled(true),
        );
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        host.release(40.0, 10.0);
        host.swipe((20.0, 10.0), (60.0, 10.0));
        log.expect(NOTHING);
    }
}

mod nesting {
    use super::*;

    #[test]
    fn a_button_inside_is_clicked_or_dragged_but_never_both() {
        for distance in [5.0, 0.0] {
            let log = Log::default();
            let mut host = Host::one(
                Button::new("Press")
                    .on_click(log.noting("click"))
                    .frame(100.0, 40.0)
                    .on_drag_gesture(DragGesture::new().minimum_distance(distance), log.drags()),
            );
            host.click(20.0, 20.0);
            log.expect(["click"]);
            host.press(20.0, 20.0);
            host.move_to(40.0, 20.0);
            host.move_to(20.0, 20.0);
            host.release(20.0, 20.0);
            log.expect(["start 20,20", "move 20,0", "move 0,0", "end 0,0"]);
            host.touch(1, TouchPhase::Down, 20.0, 20.0);
            host.touch(1, TouchPhase::Up, 20.0, 20.0);
            log.expect(["click"]);
            host.swipe((20.0, 20.0), (60.0, 20.0));
            assert_eq!(log.counts(), (1, 1, 0));
        }
    }

    #[test]
    fn clicks_inside_and_around_keep_working() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(
                tile()
                    .on_click(log.noting("click"))
                    .on_drag_gesture(DragGesture::new(), log.drags()),
            ),
            Box::new(
                tile()
                    .on_drag_gesture(DragGesture::new(), log.drags())
                    .on_click(log.noting("click")),
            ),
        ]);
        for y in [20.0, 60.0] {
            host.click(20.0, y);
            log.expect(["click"]);
            host.press(20.0, y);
            host.move_to(40.0, y);
            host.release(20.0, y);
            assert_eq!(log.counts(), (1, 1, 0));
            host.touch(1, TouchPhase::Down, 20.0, y);
            host.touch(1, TouchPhase::Up, 20.0, y);
            log.expect(["click"]);
        }
    }

    #[test]
    fn a_control_that_is_dragged_itself_keeps_its_drag() {
        let log = Log::default();
        let value = state(0.0_f32);
        let mut host = Host::one(
            Slider::new(value.clone())
                .frame(100.0, 40.0)
                .on_drag_gesture(DragGesture::new(), log.drags()),
        );
        host.press(20.0, 20.0);
        host.move_to(80.0, 20.0);
        host.release(80.0, 20.0);
        assert!(value.get() > 0.5);
        host.swipe((80.0, 20.0), (10.0, 20.0));
        assert!(value.get() < 0.5);
        log.expect(NOTHING);
    }

    #[test]
    fn of_two_drags_the_inner_one_begins() {
        let log = Log::default();
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), log.drags())
                .padding(20.0)
                .on_drag_gesture(DragGesture::new(), {
                    let log = log.clone();
                    move |_| log.note("outer")
                }),
        );
        host.press(40.0, 40.0);
        host.move_to(50.0, 40.0);
        host.release(50.0, 40.0);
        log.expect(["start 20,20", "move 10,0", "end 10,0"]);
        host.press(5.0, 5.0);
        host.move_to(5.0, 15.0);
        host.release(5.0, 15.0);
        log.expect(["outer"; 3]);
    }

    #[test]
    fn drag_and_drop_and_a_gesture_leave_the_inner_one_the_pointer() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(
                Button::new("Press")
                    .frame(100.0, 40.0)
                    .on_drag_gesture(DragGesture::new(), log.drags())
                    .draggable(1_u32),
            ),
            Box::new(
                tile()
                    .draggable(1_u32)
                    .on_drag_gesture(DragGesture::new(), log.drags()),
            ),
        ]);
        host.press(20.0, 20.0);
        host.move_to(40.0, 20.0);
        assert!(!host.pipeline.has_drag_preview());
        host.release(40.0, 20.0);
        assert_eq!(log.counts(), (1, 1, 0));
        host.press(20.0, 60.0);
        host.move_to(40.0, 60.0);
        assert!(host.pipeline.has_drag_preview());
        host.release(40.0, 60.0);
        host.tick(1000);
        log.expect(NOTHING);
        // A finger has to rest to lift the view.
        host.swipe((20.0, 60.0), (60.0, 60.0));
        assert_eq!(log.counts(), (1, 1, 0));
        host.touch(1, TouchPhase::Down, 20.0, 60.0);
        host.tick(500);
        assert!(host.pipeline.has_drag_preview());
        host.touch(1, TouchPhase::Move, 60.0, 60.0);
        host.touch(1, TouchPhase::Up, 60.0, 60.0);
        log.expect(NOTHING);
        host.tick(1000);
        // One around the gesture does not get the finger either.
        host.touch(1, TouchPhase::Down, 20.0, 20.0);
        host.tick(500);
        assert!(!host.pipeline.has_drag_preview());
        host.touch(1, TouchPhase::Move, 60.0, 20.0);
        host.touch(1, TouchPhase::Up, 60.0, 20.0);
        assert_eq!(log.counts(), (1, 1, 0));
    }

    fn scrolled(host: &Host) -> (bool, bool) {
        fn find(element: &dyn Element) -> Option<(f32, f32)> {
            element
                .render_object()
                .and_then(|object| {
                    object
                        .as_any()
                        .downcast_ref::<ScrollViewRenderObject<AnyView>>()
                })
                .map(ScrollViewRenderObject::offset)
                .or_else(|| {
                    let mut children = element.children().iter();
                    children.find_map(|child| find(child.as_ref()))
                })
        }
        let (x, y) = find(host.pipeline.element_tree().root().unwrap()).unwrap();
        (x != 0.0, y != 0.0)
    }

    #[test]
    fn a_finger_scrolls_across_the_axis_of_a_drag() {
        let (sideways, down) = ((90.0, 100.0), (150.0, 40.0));
        for (axis, to, drags) in [
            (TouchDragAxis::Horizontal, sideways, true),
            (TouchDragAxis::Horizontal, down, false),
            (TouchDragAxis::Vertical, sideways, false),
            (TouchDragAxis::Vertical, down, true),
            (TouchDragAxis::Both, sideways, true),
            (TouchDragAxis::Both, down, true),
        ] {
            let log = Log::default();
            let mut host = Host::one(
                ScrollView::new(AnyView::new(
                    Rectangle::new()
                        .fill(Color::BLUE)
                        .frame(1000.0, 1000.0)
                        .on_drag_gesture(DragGesture::new().axis(axis), log.drags()),
                ))
                .both_axes()
                .content_size(1000.0, 1000.0)
                .frame(300.0, 200.0),
            );
            host.swipe((150.0, 100.0), to);
            assert_eq!(log.counts().0 == 1, drags, "{axis:?} to {to:?}");
            assert_eq!(
                scrolled(&host) == (false, false),
                drags,
                "{axis:?} to {to:?}"
            );
        }
    }

    #[test]
    fn a_list_inside_keeps_scrolling() {
        let (sideways, down) = ((90.0, 100.0), (150.0, 40.0));
        for (axis, to, drags) in [
            (TouchDragAxis::Both, down, false),
            (TouchDragAxis::Horizontal, down, false),
            (TouchDragAxis::Horizontal, sideways, true),
        ] {
            let log = Log::default();
            let mut host = Host::one(
                ScrollView::new(AnyView::new(
                    Rectangle::new().fill(Color::BLUE).frame(300.0, 1000.0),
                ))
                .content_size(300.0, 1000.0)
                .frame(300.0, 200.0)
                .on_drag_gesture(DragGesture::new().axis(axis), log.drags()),
            );
            host.swipe((150.0, 100.0), to);
            assert_eq!(log.counts().0 == 1, drags, "{axis:?} to {to:?}");
            assert_eq!(scrolled(&host).1, !drags, "{axis:?} to {to:?}");
        }
    }

    #[test]
    fn a_row_that_scrolls_out_of_a_list_cancels() {
        let log = Log::default();
        let write = log.clone();
        let mut host = Host::one(
            ListView::new(
                state((0..500_u32).collect::<Vec<_>>()),
                state(None),
                40.0,
                move |_, _, _| tile().on_drag_gesture(DragGesture::new(), write.drags()),
            )
            .frame(300.0, 200.0),
        );
        host.press(20.0, 10.0);
        host.move_to(40.0, 10.0);
        assert_eq!(log.counts(), (1, 0, 0));
        for _ in 0..20 {
            host.wheel(20.0, 100.0, -1000.0);
        }
        assert_eq!(log.counts(), (0, 0, 1));
        host.release(40.0, 10.0);
        log.expect(NOTHING);
    }
}

mod tap {
    use super::*;

    impl Log {
        fn taps(&self) -> impl Fn(TapEvent) + 'static {
            let log = self.clone();
            move |tap| {
                log.note(format!(
                    "{} at {},{}",
                    tap.count, tap.location.x, tap.location.y
                ))
            }
        }
    }

    impl Host {
        /// Clicks in a row, counted as the platforms do.
        fn clicks(&mut self, count: u8, x: f32, y: f32) {
            for click in 1..=count {
                self.button(MouseButton::Left, true, x, y, click);
                self.button(MouseButton::Left, false, x, y, click);
            }
        }

        /// A tap that begins `ms` after the last event.
        fn tap(&mut self, x: f32, y: f32, ms: u64) {
            self.now += ms * 1_000_000;
            self.touch(1, TouchPhase::Down, x, y);
            self.touch(1, TouchPhase::Up, x, y);
        }
    }

    #[test]
    fn every_full_count_of_clicks_is_one_tap() {
        for (count, expected) in [
            (0, vec!["1", "2", "3", "4"]),
            (1, vec!["1", "2", "3", "4"]),
            (2, vec!["2", "4"]),
            (3, vec!["3"]),
        ] {
            let log = Log::default();
            let write = log.clone();
            let mut host = Host::one(tile().on_tap_gesture(count, move |tap| {
                assert_eq!(tap.location, Point::new(20.0, 10.0));
                assert_eq!(tap.size, Size::new(100.0, 40.0));
                write.note(format!("{}", tap.count));
            }));
            host.clicks(4, 20.0, 10.0);
            assert_eq!(log.0.take(), expected, "count {count}");
            for _ in 0..4 {
                host.tap(20.0, 10.0, 100);
            }
            assert_eq!(log.0.take(), expected, "count {count} with a finger");
        }
    }

    #[test]
    fn one_tap_acts_before_two_do() {
        for swapped in [false, true] {
            let log = Log::default();
            let (one, two) = (log.noting("one"), log.noting("two"));
            let (first, second) = if swapped { (2, 1) } else { (1, 2) };
            let act = move |count| {
                let (one, two) = (one.clone(), two.clone());
                move |_| if count == 1 { one() } else { two() }
            };
            let mut host = Host::one(
                tile()
                    .on_tap_gesture(first, act(first))
                    .on_tap_gesture(second, act(second)),
            );
            host.clicks(2, 20.0, 10.0);
            log.expect(["one", "one", "two"]);
        }
    }

    #[test]
    fn taps_count_together_by_time_and_place() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(tile().on_tap_gesture(1, log.taps())),
            Box::new(tile().on_tap_gesture(1, log.taps())),
        ]);
        host.tap(20.0, 10.0, 0);
        host.tap(30.0, 10.0, 300);
        log.expect(["1 at 20,10", "2 at 30,10"]);
        host.tap(30.0, 10.0, 500);
        log.expect(["1 at 30,10"]);
        host.tap(70.0, 10.0, 100);
        log.expect(["1 at 70,10"]);
        // Close to the last one, but on another view.
        host.tap(70.0, 30.0, 500);
        host.tap(70.0, 45.0, 100);
        log.expect(["1 at 70,30", "1 at 70,5"]);
    }

    #[test]
    fn a_press_that_goes_elsewhere_is_no_tap() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(tile().on_tap_gesture(1, log.taps())),
            Box::new(
                tile()
                    .on_tap_gesture(1, log.taps())
                    .on_drag_gesture(DragGesture::new(), log.drags()),
            ),
            Box::new(tile().on_tap_gesture(1, log.taps()).draggable(1_u32)),
        ]);
        // Out of the view, and out of it by little.
        host.press(20.0, 10.0);
        host.move_to(20.0, 60.0);
        host.move_to(20.0, 10.0);
        host.release(20.0, 10.0);
        host.press(20.0, 38.0);
        host.move_to(20.0, 41.0);
        host.release(20.0, 41.0);
        log.expect(NOTHING);
        host.press(20.0, 10.0);
        host.move_to(22.0, 10.0);
        host.release(22.0, 10.0);
        log.expect(["1 at 22,10"]);
        host.swipe((20.0, 10.0), (60.0, 10.0));
        log.expect(NOTHING);
        host.press(20.0, 50.0);
        host.move_to(40.0, 50.0);
        host.release(20.0, 50.0);
        host.swipe((20.0, 50.0), (60.0, 50.0));
        assert_eq!(log.counts(), (2, 2, 0));
        host.clicks(1, 20.0, 50.0);
        log.expect(["1 at 20,10"]);
        host.press(20.0, 100.0);
        host.move_to(40.0, 100.0);
        host.release(20.0, 100.0);
        host.tick(1000);
        host.touch(1, TouchPhase::Down, 20.0, 100.0);
        host.tick(500);
        host.touch(1, TouchPhase::Up, 20.0, 100.0);
        host.tick(1000);
        log.expect(NOTHING);
        host.clicks(1, 20.0, 100.0);
        host.tap(20.0, 100.0, 1000);
        log.expect(["1 at 20,20", "1 at 20,20"]);
    }

    #[test]
    fn a_button_inside_takes_the_click_and_one_around_gets_it_too() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(
                Button::new("Press")
                    .on_click(log.noting("click"))
                    .frame(100.0, 40.0)
                    .on_tap_gesture(1, log.taps()),
            ),
            Box::new(
                tile()
                    .on_tap_gesture(2, log.taps())
                    .on_click(log.noting("click")),
            ),
        ]);
        host.clicks(1, 50.0, 20.0);
        host.tap(50.0, 20.0, 0);
        log.expect(["click", "click"]);
        host.clicks(2, 50.0, 60.0);
        let mut seen = log.0.take();
        seen.sort_unstable();
        assert_eq!(seen, ["2 at 50,20", "click", "click"]);
        host.tap(50.0, 60.0, 1000);
        host.tap(50.0, 60.0, 100);
        let mut seen = log.0.take();
        seen.sort_unstable();
        assert_eq!(seen, ["2 at 50,20", "click", "click"]);
    }

    #[test]
    fn a_double_click_in_a_row_leaves_the_selection_to_the_list() {
        let log = Log::default();
        let selected = state(std::collections::BTreeSet::new());
        let write = log.clone();
        let mut host = Host::one(
            ListView::new(
                state(vec![0_u32, 1, 2]),
                state(None),
                40.0,
                move |_, _, _| tile().on_tap_gesture(2, write.taps()),
            )
            .multiple_selection(selected.clone(), |row| *row)
            .frame(300.0, 200.0),
        );
        host.button(MouseButton::Left, true, 20.0, 50.0, 1);
        host.button(MouseButton::Left, false, 20.0, 50.0, 1);
        assert_eq!(selected.get(), [1].into());
        log.expect(NOTHING);
        host.button(MouseButton::Left, true, 20.0, 50.0, 2);
        host.button(MouseButton::Left, false, 20.0, 50.0, 2);
        log.expect(["2 at 20,10"]);
        host.tap(20.0, 90.0, 0);
        host.tap(20.0, 90.0, 100);
        assert_eq!(selected.get(), [2].into());
        log.expect(["2 at 20,10"]);
    }

    #[test]
    fn a_tap_with_a_disabled_view_or_another_button_is_none() {
        let log = Log::default();
        let mut host = Host::column(vec![
            Box::new(tile().on_tap_gesture(1, log.taps()).disabled(true)),
            Box::new(tile().on_tap_gesture(1, log.taps())),
        ]);
        host.clicks(1, 20.0, 10.0);
        host.tap(20.0, 10.0, 0);
        host.button(MouseButton::Right, true, 20.0, 50.0, 1);
        host.button(MouseButton::Right, false, 20.0, 50.0, 1);
        host.press(20.0, 50.0);
        host.button(MouseButton::Right, true, 20.0, 50.0, 1);
        host.button(MouseButton::Right, false, 20.0, 50.0, 1);
        host.release(20.0, 50.0);
        log.expect(NOTHING);
    }
}

mod long_press {
    use super::*;

    impl Log {
        fn presses(&self) -> impl Fn(LongPressEvent) + 'static {
            let log = self.clone();
            move |press| {
                let Point { x, y } = press.location;
                log.note(format!("{:?} at {x},{y}", press.pointer));
            }
        }
    }

    #[test]
    fn it_acts_once_while_the_view_is_held_and_no_click_follows() {
        let log = Log::default();
        let mut host = Host::one(
            tile()
                .on_tap_gesture(1, {
                    let tap = log.noting("tap");
                    move |_| tap()
                })
                .on_long_press_gesture(LongPressGesture::new(), log.presses())
                .on_click(log.noting("click")),
        );
        host.tick(1000);
        assert!(!host.pipeline.has_active_animation());
        host.press(20.0, 10.0);
        assert!(host.pipeline.has_active_animation(), "time has to pass");
        host.move_to(22.0, 10.0);
        host.tick(400);
        log.expect(NOTHING);
        host.tick(200);
        log.expect(["Mouse at 20,10"]);
        assert!(!host.pipeline.has_active_animation(), "once is enough");
        host.tick(1000);
        host.move_to(60.0, 10.0);
        host.release(22.0, 10.0);
        log.expect(NOTHING);
        host.touch(1, TouchPhase::Down, 20.0, 10.0);
        host.tick(600);
        log.expect(["Touch at 20,10"]);
        assert!(!host.pipeline.has_active_animation(), "once is enough");
        host.tick(1000);
        host.touch(1, TouchPhase::Up, 20.0, 10.0);
        log.expect(NOTHING);
        // The next press is one like any other.
        host.click(20.0, 10.0);
        let mut seen = log.0.take();
        seen.sort_unstable();
        assert_eq!(seen, ["click", "tap"]);
        host.tick(1000);
        host.touch(1, TouchPhase::Down, 20.0, 10.0);
        host.touch(1, TouchPhase::Up, 20.0, 10.0);
        let mut seen = log.0.take();
        seen.sort_unstable();
        assert_eq!(seen, ["click", "tap"]);
        assert!(!host.pipeline.has_active_animation());
    }

    #[test]
    fn time_and_distance_can_be_chosen() {
        let log = Log::default();
        let press = LongPressGesture::new()
            .minimum_duration(Duration::from_millis(200))
            .maximum_distance(30.0);
        let mut host = Host::one(tile().on_long_press_gesture(press, log.presses()));
        host.press(20.0, 10.0);
        host.move_to(45.0, 10.0);
        host.tick(250);
        log.expect(["Mouse at 20,10"]);
    }

    #[test]
    fn what_becomes_something_else_is_no_long_press() {
        let ways: [fn(&mut Host); 10] = [
            |host| {
                host.press(20.0, 10.0);
                host.release(20.0, 10.0);
            },
            |host| {
                host.press(20.0, 10.0);
                host.move_to(40.0, 10.0);
            },
            |host| {
                host.press(20.0, 10.0);
                host.button(MouseButton::Right, true, 20.0, 10.0, 1);
            },
            |host| {
                host.press(20.0, 10.0);
                host.wheel(20.0, 10.0, 10.0);
            },
            |host| {
                host.press(20.0, 10.0);
                host.send(Event::Focus(FocusEvent::Lost));
            },
            |host| {
                host.press(2.0, 10.0);
                host.send(Event::Mouse(MouseEvent::Exited { x: -1.0, y: 10.0 }));
            },
            |host| {
                host.touch(1, TouchPhase::Down, 20.0, 10.0);
                host.touch(1, TouchPhase::Up, 20.0, 10.0);
            },
            |host| {
                host.touch(1, TouchPhase::Down, 20.0, 10.0);
                host.touch(1, TouchPhase::Move, 40.0, 10.0);
            },
            |host| {
                host.touch(1, TouchPhase::Down, 20.0, 10.0);
                host.touch(2, TouchPhase::Down, 60.0, 10.0);
            },
            |host| {
                host.touch(1, TouchPhase::Down, 20.0, 10.0);
                host.touch(1, TouchPhase::Cancel, 20.0, 10.0);
            },
        ];
        for (index, way) in ways.into_iter().enumerate() {
            let log = Log::default();
            let mut host =
                Host::one(tile().on_long_press_gesture(LongPressGesture::new(), log.presses()));
            host.tick(1000);
            way(&mut host);
            assert!(!host.pipeline.has_active_animation(), "way {index}");
            host.tick(1000);
            assert!(log.0.take().is_empty(), "way {index}");
        }
    }

    #[test]
    fn a_view_that_is_gone_or_disabled_meanwhile_is_not_pressed() {
        for disabled in [false, true] {
            let log = Log::default();
            let step = state(0);
            let write = log.clone();
            let mut host = Host::one(live(&step, move |step| {
                let view = tile().on_long_press_gesture(LongPressGesture::new(), write.presses());
                match step {
                    0 => AnyView::new(view),
                    _ if disabled => AnyView::new(view.disabled(true)),
                    _ => AnyView::new(tile()),
                }
            }));
            host.press(20.0, 10.0);
            step.set(1);
            host.frame();
            host.tick(1000);
            log.expect(NOTHING);
            assert!(!host.pipeline.has_active_animation());
        }
    }

    #[test]
    fn a_button_inside_is_held_or_clicked() {
        let log = Log::default();
        let mut host = Host::one(
            Button::new("Press")
                .on_click(log.noting("click"))
                .frame(100.0, 40.0)
                .on_long_press_gesture(LongPressGesture::new(), log.presses()),
        );
        host.click(50.0, 20.0);
        log.expect(["click"]);
        host.press(50.0, 20.0);
        host.tick(600);
        host.release(50.0, 20.0);
        log.expect(["Mouse at 50,20"]);
        host.touch(1, TouchPhase::Down, 50.0, 20.0);
        host.tick(600);
        host.touch(1, TouchPhase::Up, 50.0, 20.0);
        log.expect(["Touch at 50,20"]);
    }

    #[test]
    fn what_is_held_for_itself_is_not_pressed_for_long() {
        let log = Log::default();
        let text = state(String::from("Some words"));
        let mut host = Host::column(vec![
            Box::new(
                Slider::new(state(0.0_f32))
                    .frame(100.0, 40.0)
                    .on_long_press_gesture(LongPressGesture::new(), log.presses()),
            ),
            Box::new(
                TextField::new(text)
                    .frame(100.0, 40.0)
                    .on_long_press_gesture(LongPressGesture::new(), log.presses()),
            ),
        ]);
        for y in [20.0, 60.0] {
            host.press(50.0, y);
            host.tick(1000);
            host.release(50.0, y);
            host.touch(1, TouchPhase::Down, 50.0, y);
            host.tick(1000);
            host.touch(1, TouchPhase::Up, 50.0, y);
        }
        log.expect(NOTHING);
    }

    #[test]
    fn a_finger_that_scrolls_does_not_press_for_long() {
        let log = Log::default();
        let mut host = Host::one(
            ScrollView::new(
                Rectangle::new()
                    .fill(Color::BLUE)
                    .frame(300.0, 1000.0)
                    .on_long_press_gesture(LongPressGesture::new(), log.presses()),
            )
            .content_size(300.0, 1000.0)
            .frame(300.0, 200.0),
        );
        host.touch(1, TouchPhase::Down, 50.0, 100.0);
        host.touch(1, TouchPhase::Move, 50.0, 60.0);
        host.tick(1000);
        host.touch(1, TouchPhase::Up, 50.0, 60.0);
        host.tick(3000);
        log.expect(NOTHING);
        host.touch(1, TouchPhase::Down, 50.0, 100.0);
        host.tick(600);
        assert_eq!(log.0.take().len(), 1);
        host.touch(1, TouchPhase::Move, 50.0, 60.0);
        host.touch(1, TouchPhase::Up, 50.0, 60.0);
        host.tick(1000);
        log.expect(NOTHING);
    }

    #[test]
    fn a_drag_after_a_long_press_waits_for_the_next_press() {
        let log = Log::default();
        let mut host = Host::one(
            tile()
                .on_drag_gesture(DragGesture::new(), log.drags())
                .on_long_press_gesture(LongPressGesture::new(), log.presses()),
        );
        host.press(20.0, 10.0);
        host.tick(600);
        host.move_to(60.0, 10.0);
        host.release(60.0, 10.0);
        log.expect(["Mouse at 20,10"]);
        host.press(20.0, 10.0);
        host.move_to(60.0, 10.0);
        host.tick(1000);
        host.release(60.0, 10.0);
        assert_eq!(log.counts(), (1, 1, 0));
    }

    #[test]
    fn a_long_press_that_ends_early_leaves_the_drag_around_it() {
        let log = Log::default();
        let step = state(false);
        let write = log.clone();
        let mut host = Host::one(live(&step, move |disabled| {
            tile()
                .on_long_press_gesture(LongPressGesture::new(), |_| {})
                .disabled(disabled)
                .on_drag_gesture(DragGesture::new(), write.drags())
        }));
        host.press(20.0, 10.0);
        step.set(true);
        host.frame();
        host.tick(600);
        assert!(!host.pipeline.has_active_animation());
        host.move_to(40.0, 10.0);
        host.release(40.0, 10.0);
        assert_eq!(log.counts(), (1, 1, 0));
    }

    #[test]
    fn a_list_that_keeps_the_finger_from_a_drag_can_be_held() {
        let log = Log::default();
        let mut host = Host::one(
            ScrollView::new(AnyView::new(
                Rectangle::new().fill(Color::BLUE).frame(300.0, 1000.0),
            ))
            .content_size(300.0, 1000.0)
            .frame(300.0, 200.0)
            .on_drag_gesture(DragGesture::new(), log.drags())
            .on_long_press_gesture(LongPressGesture::new(), log.presses()),
        );
        host.touch(1, TouchPhase::Down, 50.0, 100.0);
        host.tick(600);
        host.touch(1, TouchPhase::Up, 50.0, 100.0);
        log.expect(["Touch at 50,100"]);
    }
}
