use super::*;
use crate::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, ScrollSource, TouchChange,
    TouchFrame, TouchPhase, WheelPhase,
};
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::{Listenable, State};
use crate::views::{Button, Rectangle, ScrollView, Slider, VStack, Window};
use crate::{Alignment, Color};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::time::Duration;

#[path = "reorder_tests.rs"]
mod reorder;

const WIDTH: usize = 300;
const HEIGHT: usize = 200;
const RED: Color = Color::RED;
const BLUE: Color = Color::BLUE;

type Log = Rc<RefCell<Vec<String>>>;

struct Host {
    pipeline: RenderingPipeline,
    screen: Vec<u32>,
    now: u64,
}

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .size(Size::new(WIDTH as f32, HEIGHT as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            screen: Vec::new(),
            now: 1,
        };
        host.frame();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return None;
        };
        Some(
            (0..WIDTH * HEIGHT)
                .map(|index| {
                    buffer
                        .get_pixel((index % WIDTH) as u32, (index / WIDTH) as u32)
                        .unwrap()
                })
                .collect(),
        )
    }

    /// Present, and check that partial repainting left nothing stale.
    fn frame(&mut self) {
        if let Some(screen) = self.snapshot() {
            self.screen = screen;
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        let stale = (0..full.len())
            .filter(|index| full[*index] != self.screen[*index])
            .count();
        assert_eq!(stale, 0, "stale pixels");
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        self.screen[y * WIDTH + x].to_be_bytes()
    }

    fn tick(&mut self, ms: u64) {
        self.pipeline.advance_animations(Duration::from_millis(ms));
        self.frame();
    }

    fn press(&mut self, x: f32, y: f32) {
        self.send(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.send(MouseEvent::Moved { x, y });
    }

    fn release(&mut self, x: f32, y: f32) {
        self.send(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    fn send(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
        self.frame();
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.press(from.0, from.1);
        self.move_to(to.0, to.1);
        self.release(to.0, to.1);
        self.tick(500);
    }

    fn touch(&mut self, phase: TouchPhase, x: f32, y: f32) {
        self.now += 10_000_000;
        let change = TouchChange {
            seat_id: 0,
            serial: self.now,
            time_ns: self.now,
            id: 7,
            phase,
            x,
            y,
            pressure: None,
            touch_major: None,
        };
        self.pipeline.handle_event(&Event::TouchFrame(TouchFrame {
            seat_id: 0,
            serial: self.now,
            time_ns: self.now,
            changes: vec![change],
        }));
        self.frame();
    }

    fn is_dragging(&self) -> bool {
        self.pipeline.has_drag_preview()
    }
}

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(value)
}

fn log() -> (Log, impl Fn(String) + Clone + 'static) {
    let log = Log::default();
    let write = log.clone();
    (log, move |line| write.borrow_mut().push(line))
}

fn taken(log: &Log) -> Vec<String> {
    core::mem::take(&mut log.borrow_mut())
}

fn tile(color: Color) -> impl View + Clone {
    Rectangle::new().fill(color).frame(100.0, 40.0)
}

/// A column from the top left corner of the window.
fn column(views: Vec<Box<dyn View>>) -> impl View + Clone {
    VStack::new(views)
        .spacing(0.0)
        .alignment(Alignment::TopLeading)
        .frame(WIDTH as f32, HEIGHT as f32)
        .content_alignment(Alignment::TopLeading)
}

fn source_and_target(write: impl Fn(String) + Clone + 'static) -> impl View + Clone {
    let (drag, targeted, enter, dropped) = (write.clone(), write.clone(), write.clone(), write);
    column(vec![
        Box::new(
            tile(RED)
                .draggable(5_u32)
                .on_drag(move |on| drag(alloc::format!("drag {on}"))),
        ),
        Box::new(tile(BLUE)),
        Box::new(
            tile(BLUE)
                .drop_destination(move |value: u32, at| {
                    dropped(alloc::format!("drop {value} at {},{}", at.x, at.y))
                })
                .on_targeted(move |on| targeted(alloc::format!("target {on}")))
                .on_enter(move |value| enter(alloc::format!("enter {value}"))),
        ),
    ])
}

#[test]
fn a_value_is_dropped_where_the_pointer_lets_go() {
    let (log, write) = log();
    let mut host = Host::new(source_and_target(write));
    host.press(20.0, 10.0);
    host.move_to(22.0, 12.0);
    assert!(!host.is_dragging(), "still a click");
    host.move_to(40.0, 60.0);
    assert!(host.is_dragging());
    assert_eq!(taken(&log), ["drag true"]);
    // The copy keeps the point below the pointer where the drag began, which is
    // a little farther than the press. It is translucent.
    let [_, red, _, blue] = host.pixel(22, 52);
    assert!(red > 180 && blue > 20 && blue < 80, "{red} {blue}");
    assert_eq!(host.pixel(16, 52), host.pixel(5, 75));
    assert_eq!(host.pixel(10, 10), host.pixel(90, 30), "the source stays");

    host.move_to(40.0, 90.0);
    host.move_to(50.0, 95.0);
    assert_eq!(taken(&log), ["target true", "enter 5"]);
    host.move_to(40.0, 60.0);
    assert_eq!(taken(&log), ["target false"]);
    host.move_to(30.0, 100.0);
    host.release(30.0, 105.0);
    assert_eq!(
        taken(&log),
        [
            "target true",
            "enter 5",
            "target false",
            "drop 5 at 30,25",
            "drag false"
        ]
    );
    host.tick(500);
    assert!(!host.is_dragging());
    assert_eq!(host.pixel(30, 60), host.pixel(5, 75), "no preview is left");
    // The view has swung back as well.
    host.tick(1500);
    assert!(!host.pipeline.has_active_animation());
}

#[test]
fn a_drag_without_a_drop_returns_to_its_view() {
    type End = fn(&mut Host);
    let ends: [End; 4] = [
        |host| host.release(250.0, 60.0),
        |host| {
            host.pipeline
                .handle_event(&Event::Keyboard(KeyEvent::Pressed {
                    keycode: KeyCode::Escape,
                    modifiers: KeyModifiers::empty(),
                }));
        },
        |host| {
            host.pipeline
                .handle_event(&Event::Focus(crate::event::FocusEvent::Lost));
        },
        |host| {
            host.send(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 250.0,
                y: 60.0,
            })
        },
    ];
    for end in ends {
        let (log, write) = log();
        let mut host = Host::new(source_and_target(write));
        host.press(20.0, 10.0);
        host.move_to(250.0, 60.0);
        end(&mut host);
        assert_eq!(taken(&log), ["drag true", "drag false"]);
        assert!(host.is_dragging(), "on the way back");
        host.tick(60);
        host.tick(500);
        host.tick(500);
        assert!(!host.is_dragging() && !host.pipeline.has_active_animation());
        assert_eq!(host.pixel(250, 60), host.pixel(299, 199));
        // The button may still be down.
        host.move_to(20.0, 100.0);
        host.release(20.0, 100.0);
        assert_eq!(taken(&log), [""; 0]);
    }
}

#[test]
fn destinations_choose_by_type_value_and_nesting() {
    let (log, write) = log();
    let (outer, inner, text) = (write.clone(), write.clone(), write);
    let content = column(vec![
        Box::new(tile(RED).draggable(5_u32)),
        Box::new(
            column(vec![
                Box::new(
                    tile(BLUE)
                        .drop_destination(move |value: u32, _| {
                            inner(alloc::format!("inner {value}"))
                        })
                        .accepts(|value| *value < 5),
                ),
                Box::new(tile(BLUE).drop_destination(move |value: String, _| text(value))),
                Box::new(
                    tile(BLUE)
                        .drop_destination(|_: u32, _| panic!())
                        .disabled(true),
                ),
            ])
            .frame(300.0, 160.0)
            .drop_destination(move |value: u32, _| outer(alloc::format!("outer {value}"))),
        ),
    ]);
    let mut host = Host::new(content);
    for y in [50.0, 90.0, 130.0] {
        host.drag((20.0, 10.0), (30.0, y));
        assert_eq!(taken(&log), ["outer 5"], "{y}");
    }
}

#[test]
fn clicks_and_inner_drags_keep_working() {
    let (log, write) = log();
    let (click, dropped) = (write.clone(), write);
    let value = state(0.0_f32);
    let content = column(vec![
        Box::new(
            Button::new("Press")
                .on_click(move || click("click".into()))
                .frame(100.0, 40.0)
                .draggable(1_u32),
        ),
        Box::new(
            Slider::new(value.clone())
                .frame(100.0, 40.0)
                .draggable(2_u32),
        ),
        Box::new(tile(RED).draggable(3_u32).disabled(true)),
        Box::new(
            tile(BLUE)
                .drop_destination(move |value: u32, _| dropped(alloc::format!("drop {value}"))),
        ),
    ]);
    let mut host = Host::new(content);
    host.press(20.0, 20.0);
    host.release(21.0, 21.0);
    assert_eq!(taken(&log), ["click"]);
    host.drag((20.0, 20.0), (20.0, 130.0));
    assert_eq!(taken(&log), ["drop 1"], "and no click");
    host.press(20.0, 60.0);
    host.move_to(80.0, 60.0);
    assert!(value.get() > 0.5);
    host.move_to(80.0, 130.0);
    host.release(80.0, 130.0);
    host.drag((20.0, 100.0), (20.0, 130.0));
    assert_eq!(taken(&log), [""; 0]);
}

/// Rows that make room while one of them is dragged over the others.
#[derive(Clone)]
struct Rows {
    items: State<Vec<u32>>,
}

impl View for Rows {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |rows: &Self| {
                let views: Vec<Box<dyn View>> = rows
                    .items
                    .get()
                    .into_iter()
                    .map(|item| {
                        let items = rows.items.clone();
                        Box::new(
                            tile(if item == 1 { RED } else { BLUE })
                                .draggable(item)
                                .drop_destination(|_: u32, _| {})
                                .on_enter(move |dragged| {
                                    let dragged = *dragged;
                                    items.update(|items| {
                                        let to = items.iter().position(|other| *other == item);
                                        items.retain(|other| *other != dragged);
                                        items.insert(to.unwrap().min(items.len()), dragged);
                                    });
                                })
                                .key(u64::from(item)),
                        ) as Box<dyn View>
                    })
                    .collect();
                Box::new(VStack::new(views).spacing(0.0))
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.items]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn rows_reorder_while_one_is_dragged() {
    let items = state(vec![1, 2, 3, 4]);
    let mut host = Host::new(column(vec![Box::new(Rows {
        items: items.clone(),
    })]));
    host.press(20.0, 10.0);
    host.move_to(20.0, 50.0);
    assert_eq!(items.get(), [2, 1, 3, 4]);
    host.move_to(20.0, 55.0);
    assert_eq!(items.get(), [2, 1, 3, 4], "over itself now");
    host.move_to(20.0, 130.0);
    assert_eq!(items.get(), [2, 3, 4, 1]);
    host.move_to(20.0, 10.0);
    host.release(20.0, 10.0);
    assert_eq!(items.get(), [1, 2, 3, 4]);
}

#[test]
fn the_drag_outlives_its_view() {
    let items = state(vec![1, 2]);
    let (log, write) = log();
    let content = column(vec![
        Box::new(
            tile(BLUE).drop_destination(move |value: u32, _| write(alloc::format!("drop {value}"))),
        ),
        Box::new(Rows {
            items: items.clone(),
        }),
    ]);
    let mut host = Host::new(content);
    host.press(20.0, 50.0);
    host.move_to(200.0, 50.0);
    items.set(vec![2]);
    host.frame();
    host.move_to(200.0, 60.0);
    let [_, red, _, _] = host.pixel(200, 60);
    assert!(red > 180, "the preview is still there");
    host.move_to(20.0, 10.0);
    host.release(20.0, 10.0);
    assert_eq!(taken(&log), ["drop 1"]);
    host.tick(500);
    // Without a view to return to, it just ends.
    items.set(vec![1, 2]);
    host.frame();
    host.press(20.0, 50.0);
    host.move_to(200.0, 50.0);
    items.set(vec![2]);
    host.frame();
    host.release(200.0, 50.0);
    assert!(!host.is_dragging());
}

fn scrolling(write: impl Fn(String) + Clone + 'static) -> impl View + Clone {
    let rows = (0..20_u32)
        .map(|row| {
            let write = write.clone();
            Box::new(
                tile(if row % 2 == 0 { RED } else { BLUE })
                    .draggable(row)
                    .drop_destination(move |value: u32, _| {
                        write(alloc::format!("{value} on {row}"))
                    }),
            ) as Box<dyn View>
        })
        .collect::<Vec<_>>();
    ScrollView::new(VStack::new(rows).spacing(0.0))
        .content_size(300.0, 800.0)
        .frame(300.0, 200.0)
}

#[test]
fn holding_a_drag_at_the_edge_scrolls() {
    let (log, write) = log();
    let mut host = Host::new(scrolling(write));
    host.press(150.0, 50.0);
    host.move_to(150.0, 100.0);
    host.tick(1000);
    assert!(!host.pipeline.has_active_animation(), "idle in the middle");
    host.move_to(150.0, 198.0);
    assert!(host.pipeline.has_active_animation());
    for _ in 0..200 {
        host.pipeline.advance_animations(Duration::from_millis(16));
    }
    host.frame();
    assert!(!host.pipeline.has_active_animation(), "idle at the end");
    host.release(150.0, 198.0);
    assert_eq!(taken(&log), ["1 on 19"]);
    // The wheel scrolls as well, and what is below the pointer changes.
    host.tick(500);
    host.press(150.0, 100.0);
    host.move_to(150.0, 110.0);
    for _ in 0..40 {
        host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: 120.0,
            x: 150.0,
            y: 110.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        }));
    }
    // Once the content has glided there.
    host.tick(500);
    host.release(150.0, 110.0);
    assert_eq!(taken(&log), ["17 on 2"]);
}

#[test]
fn a_resting_finger_lifts_and_a_moving_one_scrolls() {
    let (log, write) = log();
    let mut host = Host::new(scrolling(write));
    host.touch(TouchPhase::Down, 150.0, 90.0);
    host.tick(200);
    host.touch(TouchPhase::Move, 152.0, 92.0);
    assert!(!host.is_dragging());
    host.tick(250);
    assert!(host.is_dragging());
    host.touch(TouchPhase::Move, 150.0, 130.0);
    host.touch(TouchPhase::Up, 150.0, 130.0);
    assert_eq!(taken(&log), ["2 on 3"]);
    host.tick(500);

    host.touch(TouchPhase::Down, 150.0, 150.0);
    host.touch(TouchPhase::Move, 150.0, 110.0);
    host.tick(600);
    assert!(!host.is_dragging());
    host.touch(TouchPhase::Up, 150.0, 110.0);
    host.tick(3000);
    // Scrolled by the finger, so another row is at the top.
    host.touch(TouchPhase::Down, 150.0, 100.0);
    host.tick(450);
    host.touch(TouchPhase::Up, 150.0, 100.0);
    let dropped = taken(&log);
    assert!(dropped.len() == 1 && dropped[0] != "2 on 2", "{dropped:?}");
    host.tick(500);
    // A cancelled contact drops nothing.
    host.touch(TouchPhase::Down, 150.0, 100.0);
    host.tick(450);
    host.touch(TouchPhase::Cancel, 150.0, 100.0);
    assert_eq!(taken(&log), [""; 0]);
}

#[test]
fn an_own_preview_is_centered_on_the_pointer() {
    let content =
        column(vec![Box::new(tile(BLUE).draggable(1_u32).drag_preview(
            || Rectangle::new().fill(RED).frame(20.0, 20.0),
        ))]);
    let mut host = Host::new(content);
    host.press(5.0, 5.0);
    host.move_to(200.0, 100.0);
    for (x, y, inside) in [
        (191, 91, true),
        (208, 108, true),
        (188, 100, false),
        (212, 100, false),
    ] {
        assert_eq!(host.pixel(x, y) != host.pixel(299, 199), inside, "{x},{y}");
    }
}

#[test]
fn a_scaled_destination_gets_its_own_coordinates() {
    let (log, write) = log();
    let content = column(vec![
        Box::new(tile(RED).draggable(1_u32)),
        Box::new(
            tile(BLUE)
                .drop_destination(move |_: u32, at| write(alloc::format!("{},{}", at.x, at.y)))
                .scale_effect(0.5),
        ),
    ]);
    let mut host = Host::new(content);
    // Half as large around its center, so from 25,50 to 75,70.
    host.drag((20.0, 10.0), (10.0, 45.0));
    assert_eq!(taken(&log), [""; 0]);
    host.drag((20.0, 10.0), (45.0, 55.0));
    assert_eq!(taken(&log), ["40,10"]);
}

mod press {
    use super::*;
    use crate::views::Text;
    use crate::views::reaction::button_growth;
    use core::cell::Cell;

    const CARD: Size = Size {
        width: 100.0,
        height: 40.0,
    };

    /// A card whose upper left corner is at 60.4, 50.
    fn card(card: impl View + Clone) -> Host {
        let mut host = Host::new(column(vec![
            Box::new(Rectangle::new().fill(Color::TRANSPARENT).frame(1.0, 50.0)),
            Box::new(card.padding_insets(EdgeInsets::new(60.4, 0.0, 0.0, 0.0))),
        ]));
        host.move_to(290.0, 190.0);
        host
    }

    /// What differs from the pixels of an earlier screen.
    fn changed(host: &Host, earlier: &[u32]) -> Option<(usize, usize, usize, usize)> {
        let changed = (0..WIDTH * HEIGHT).filter(|index| host.screen[*index] != earlier[*index]);
        changed.fold(None, |bounds, index| {
            let (x, y) = (index % WIDTH, index / WIDTH);
            let (left, top, right, bottom) = bounds.unwrap_or((x, y, x, y));
            Some((left.min(x), top.min(y), right.max(x), bottom.max(y)))
        })
    }

    fn settle(host: &mut Host) {
        for _ in 0..80 {
            host.tick(16);
        }
        assert!(!host.pipeline.has_active_animation(), "still moving");
    }

    /// The map of the only view that is transformed now.
    fn swollen(host: &Host) -> Option<Affine> {
        fn find(element: &dyn Element) -> Option<Affine> {
            (element
                .render_object()
                .and_then(|it| it.subtree_transform()))
            .or_else(|| (element.children().iter()).find_map(|it| find(it.as_ref())))
        }
        find(host.pipeline.element_tree().root().unwrap())
    }

    fn escape(host: &mut Host) {
        host.pipeline
            .handle_event(&Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Escape,
                modifiers: KeyModifiers::empty(),
            }));
        host.frame();
    }

    #[test]
    fn a_held_view_grows_like_a_button_and_comes_back() {
        let mut host = card(tile(RED).draggable(1_u32));
        let rest = host.screen.clone();
        assert!(!host.pipeline.has_active_animation());
        host.press(100.0, 70.0);
        assert!(host.pipeline.has_visual_animation());
        assert!(changed(&host, &rest).is_some(), "it is lit at once");
        settle(&mut host);
        let map = swollen(&host).expect("it is larger while it is held");
        let growth = button_growth(CARD, false);
        assert!((map.xx - (1.0 + growth / CARD.width)).abs() < 0.001);
        assert!((map.yy - map.xx).abs() < 0.001, "in the same shape");
        let (left, top, right, bottom) = changed(&host, &rest).unwrap();
        assert!((57..60).contains(&left) && (161..164).contains(&right));
        assert!(top >= 48 && bottom <= 92);

        host.release(100.0, 70.0);
        assert!(host.pipeline.has_visual_animation());
        settle(&mut host);
        host.move_to(290.0, 190.0);
        assert!(host.screen == rest && swollen(&host).is_none());
    }

    #[test]
    fn the_preview_begins_on_the_view_and_takes_the_press_over() {
        // Whether the press is still growing or has long done so.
        for frames in [4, 60] {
            let mut host = card(tile(RED).draggable(1_u32));
            host.press(100.0, 70.0);
            for _ in 0..frames {
                host.tick(16);
            }
            let before = swollen(&host).unwrap();
            host.move_to(104.0, 73.0);
            let preview = host.pipeline.drag_preview().unwrap();
            assert_eq!(
                (preview.follow.at, preview.follow.home),
                (Point::new(104.0, 73.0), Point::new(60.4, 50.0))
            );
            let grab = preview.follow.grab.unwrap();
            assert!((104.0 - grab.x - 60.4).abs() < 0.01 && (73.0 - grab.y - 50.0).abs() < 0.01);
            assert_eq!(swollen(&host), Some(before), "in the same size");
            // From here on it goes along with the pointer.
            host.move_to(114.0, 80.0);
            assert_ne!(host.pixel(168, 80), host.pixel(290, 190));
            assert_eq!(host.pixel(176, 80), host.pixel(290, 190));
            settle(&mut host);
            let growth = button_growth(CARD, false);
            let map = swollen(&host).expect("it stays large");
            assert!((map.xx - (1.0 + growth / CARD.width)).abs() < 0.001);
            host.release(114.0, 80.0);
            settle(&mut host);
            assert_eq!(swollen(&host), None);
        }
    }

    #[test]
    fn the_press_goes_on_in_the_view_after_a_drop_and_after_escape() {
        for drops in [true, false] {
            let mut host = card(tile(RED).draggable(1_u32).drop_destination(|_: u32, _| {}));
            let rest = host.screen.clone();
            host.press(100.0, 70.0);
            settle(&mut host);
            host.move_to(110.0, 75.0);
            if drops {
                let before = swollen(&host);
                host.release(110.0, 75.0);
                assert!(!host.is_dragging());
                assert_eq!(swollen(&host), before);
            } else {
                escape(&mut host);
                host.tick(16);
                assert!(host.is_dragging());
                while host.is_dragging() {
                    host.tick(16);
                }
            }
            assert!(host.pipeline.has_visual_animation(), "{drops}");
            settle(&mut host);
            host.move_to(290.0, 190.0);
            assert!(host.screen == rest, "{drops}");
        }
    }

    /// A card that goes to the column it is dragged to, at once or when it is
    /// dropped there.
    #[derive(Clone)]
    struct Columns {
        at: State<usize>,
        on_drop: bool,
    }

    impl View for Columns {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                |view: &Self| -> Box<dyn View> {
                    let on_drop = view.on_drop;
                    let columns = (0..2).map(|column| {
                        let at = view.at.clone();
                        let dropped = at.clone();
                        let cards: Vec<Box<dyn View>> = if at.get() == column {
                            vec![Box::new(tile(RED).draggable(1_u32).key(9_u64))]
                        } else {
                            Vec::new()
                        };
                        Box::new(
                            VStack::new(cards)
                                .frame(150.0, 200.0)
                                .drop_destination(move |_: u32, _| dropped.set(column))
                                .on_enter(move |_| {
                                    if !on_drop {
                                        at.set(column);
                                    }
                                }),
                        ) as Box<dyn View>
                    });
                    Box::new(crate::views::HStack::new(columns.collect::<Vec<_>>()).spacing(0.0))
                },
            ))
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.at]
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn a_card_that_was_moved_to_another_place_comes_back_there() {
        for on_drop in [false, true] {
            let at = state(0);
            let mut host = Host::new(Columns {
                at: at.clone(),
                on_drop,
            });
            host.press(75.0, 100.0);
            settle(&mut host);
            host.move_to(225.0, 40.0);
            assert_eq!(at.get(), usize::from(!on_drop));
            host.release(225.0, 40.0);
            assert!(!host.is_dragging());
            assert_eq!(at.get(), 1);
            assert!(swollen(&host).is_some(), "the card in the other column");
            settle(&mut host);
            assert_eq!(swollen(&host), None);
        }
    }

    #[test]
    fn another_preview_gets_no_light() {
        for reduced in [false, true] {
            let round = || {
                Rectangle::new()
                    .fill(BLUE)
                    .corner_radius(20.0)
                    .frame(100.0, 40.0)
            };
            let mut host = card(
                tile(RED)
                    .draggable(1_u32)
                    .drag_preview(round)
                    .reduce_motion(reduced),
            );
            host.press(100.0, 70.0);
            host.move_to(100.0, 150.0);
            settle(&mut host);
            // The view is not round, and its light would show in the corners.
            for (x, y) in [(51, 131), (149, 169)] {
                assert_eq!(host.pixel(x, y), host.pixel(290, 190), "{reduced}");
            }
        }
    }

    #[test]
    fn a_menu_ends_the_press_and_the_drag() {
        let menu = || crate::views::Menu::new(vec![crate::views::MenuItemContent::new("Command")]);
        for (finger, drags) in [(false, false), (true, false), (false, true)] {
            let mut host = card(tile(RED).draggable(1_u32));
            if finger {
                host.touch(TouchPhase::Down, 100.0, 70.0);
            } else {
                host.press(100.0, 70.0);
            }
            if drags {
                host.move_to(120.0, 90.0);
                assert!(host.is_dragging());
            }
            // It hears of the release, and the view does not.
            host.pipeline
                .open_context_menu_at(menu(), Point::new(200.0, 60.0));
            settle(&mut host);
            assert_eq!(swollen(&host), None, "{finger} {drags}");
            assert!(!host.is_dragging(), "{finger} {drags}");
        }
    }

    #[test]
    fn a_button_in_a_card_answers_alone() {
        let clicks = Rc::new(Cell::new(0));
        for finger in [false, true] {
            let count = clicks.clone();
            let mut host = card(
                Button::new("Go")
                    .on_click(move || count.set(count.get() + 1))
                    .frame(50.0, 40.0)
                    .frame(100.0, 40.0)
                    .content_alignment(Alignment::Leading)
                    .background(RED)
                    .draggable(1_u32),
            );
            let rest = host.screen.clone();
            if finger {
                host.touch(TouchPhase::Down, 80.0, 70.0);
            } else {
                host.press(80.0, 70.0);
            }
            host.tick(100);
            assert!(changed(&host, &rest).is_some(), "the button shows it");
            assert_eq!(swollen(&host), None, "{finger}");
            if finger {
                host.touch(TouchPhase::Up, 80.0, 70.0);
            } else {
                host.release(80.0, 70.0);
            }
            settle(&mut host);
            // Beside the button it is the card.
            if finger {
                host.touch(TouchPhase::Down, 140.0, 70.0);
            } else {
                host.press(140.0, 70.0);
            }
            host.tick(100);
            assert!(swollen(&host).is_some(), "{finger}");
        }
        assert_eq!(clicks.get(), 2);
    }

    #[test]
    fn a_view_that_is_also_clicked_answers() {
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        let mut host = card(
            tile(RED)
                .on_click(move || count.set(count.get() + 1))
                .draggable(1_u32),
        );
        host.press(100.0, 70.0);
        host.tick(100);
        assert!(swollen(&host).is_some());
        host.release(100.0, 70.0);
        settle(&mut host);
        assert_eq!((clicks.get(), swollen(&host)), (1, None));
    }

    #[test]
    fn a_finger_presses_and_lifts_without_a_jump() {
        let mut host = card(tile(RED).draggable(1_u32));
        let rest = host.screen.clone();
        host.touch(TouchPhase::Down, 100.0, 70.0);
        host.tick(200);
        host.touch(TouchPhase::Move, 104.0, 75.0);
        assert!(swollen(&host).is_some() && !host.is_dragging());
        host.tick(250);
        assert!(host.is_dragging());
        let follow = host.pipeline.drag_preview().unwrap().follow;
        assert_eq!(follow.at, Point::new(104.0, 75.0));
        let grab = follow.grab.unwrap();
        assert!((follow.at.x - grab.x - 60.4).abs() < 0.01);
        host.touch(TouchPhase::Cancel, 104.0, 75.0);
        settle(&mut host);
        assert!(!host.is_dragging() && host.screen == rest);
    }

    #[test]
    fn scrolling_ends_the_press() {
        let mut host = Host::new(scrolling(|_| {}));
        host.touch(TouchPhase::Down, 150.0, 90.0);
        host.tick(100);
        assert!(swollen(&host).is_some());
        host.touch(TouchPhase::Move, 150.0, 70.0);
        for _ in 0..80 {
            host.tick(16);
        }
        assert_eq!(swollen(&host), None, "though the finger is still down");
        host.touch(TouchPhase::Up, 150.0, 70.0);
    }

    #[test]
    fn without_motion_there_is_only_a_faint_light() {
        for color in [RED, Color::WHITE] {
            let mut host = card(tile(color).draggable(1_u32).reduce_motion(true));
            let rest = host.screen.clone();
            host.press(100.0, 70.0);
            assert!(!host.pipeline.has_active_animation());
            assert_eq!(swollen(&host), None);
            let (left, top, right, bottom) = changed(&host, &rest).expect("a light");
            assert!(left >= 60 && right <= 160 && top >= 50 && bottom < 90);
            let (dark, light) = (rest[70 * WIDTH + 100], host.screen[70 * WIDTH + 100]);
            for (a, b) in dark.to_be_bytes().into_iter().zip(light.to_be_bytes()) {
                assert!(a.abs_diff(b) < 20, "only faint: {dark:x} {light:x}");
            }
            host.release(100.0, 70.0);
            settle(&mut host);
            assert!(host.screen == rest);
        }
    }

    #[test]
    fn the_faint_light_leaves_nothing_between_pixels() {
        let surface = crate::views::Surface::new(
            Text::new("Card").frame(130.3, 38.0),
            crate::views::SurfaceRole::Canvas,
        )
        .corner_radius(8.0)
        .fill(Color::WHITE);
        let mut host = Host::new(column(vec![Box::new(
            surface
                .draggable(1_u32)
                .reduce_motion(true)
                .padding_insets(EdgeInsets::new(9.7, 9.0, 9.0, 9.0)),
        )]));
        host.press(36.0, 36.0);
        // Every frame is compared with a whole one.
        for step in 1..40 {
            host.move_to(36.0 + step as f32, 36.0 + (step * 2) as f32);
        }
        host.release(75.0, 114.0);
        settle(&mut host);
    }

    #[test]
    fn a_white_card_only_grows() {
        let mut host = card(tile(Color::WHITE).draggable(1_u32));
        let rest = host.screen.clone();
        host.press(100.0, 70.0);
        assert_eq!(changed(&host, &rest), None, "white does not get lighter");
        host.tick(200);
        assert!(swollen(&host).is_some());
    }

    #[test]
    fn at_rest_it_costs_nothing() {
        fn paints(element: &dyn Element) -> bool {
            element.render_object().is_some_and(|object| {
                let mut overlay = PaintContext::new();
                object.paint_overlay(&mut overlay, Point::ZERO);
                object.as_any().is::<DraggableRenderObject>()
                    && (object.has_opacity_scope()
                        || object.presentation_affects_subtree_bounds()
                        || object.has_visual_animation()
                        || object.subtree_transform().is_some()
                        || object.paint_outsets() != EdgeInsets::ZERO
                        || !overlay.is_empty())
            }) || element
                .children()
                .iter()
                .any(|child| paints(child.as_ref()))
        }
        let mut host = card(tile(RED).draggable(1_u32));
        for _ in 0..2 {
            assert!(!paints(host.pipeline.element_tree().root().unwrap()));
            assert!(!host.pipeline.has_active_animation());
            // And again after a press.
            host.press(100.0, 70.0);
            host.release(100.0, 70.0);
            assert!(paints(host.pipeline.element_tree().root().unwrap()));
            settle(&mut host);
        }
    }

    #[test]
    fn a_disabled_view_lets_go() {
        let enabled = state(true);
        let content = tile(RED).draggable(1_u32);
        let mut host = card(Switch {
            enabled: enabled.clone(),
            content: Rc::new(move |on| Box::new(content.clone().disabled(!on))),
        });
        host.press(100.0, 70.0);
        host.tick(200);
        assert!(swollen(&host).is_some());
        enabled.set(false);
        host.frame();
        assert_eq!(swollen(&host), None);
        assert!(!host.pipeline.has_visual_animation());
        host.release(100.0, 70.0);
        host.press(100.0, 70.0);
        host.tick(100);
        assert_eq!(swollen(&host), None);
    }

    #[derive(Clone)]
    struct Switch {
        enabled: State<bool>,
        content: Rc<dyn Fn(bool) -> Box<dyn View>>,
    }

    impl View for Switch {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                |view: &Self| (view.content)(view.enabled.get()),
            ))
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.enabled]
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn the_light_falls_on_what_fills_the_view() {
        fn face(view: impl View + Clone) -> Option<Face> {
            let host = card(view.draggable(1_u32));
            fn find(element: &dyn Element) -> Option<&dyn Element> {
                let is_it = (element.render_object())
                    .is_some_and(|it| it.as_any().is::<DraggableRenderObject>());
                if is_it {
                    return Some(element);
                }
                (element.children().iter()).find_map(|child| find(child.as_ref()))
            }
            face_of(find(host.pipeline.element_tree().root().unwrap()).unwrap())
        }
        let is = |face: Option<Face>, radius: f32, color| {
            let face = face.expect("it has one");
            assert!((face.corner_radius - radius).abs() < 0.1, "{face:?}");
            assert_eq!(face.color, color);
        };
        is(face(tile(RED)), 0.0, Some(RED));
        is(face(tile(RED).opacity(0.5)), 0.0, Some(RED));
        is(
            face(
                Rectangle::new()
                    .fill(RED)
                    .corner_radius(9.0)
                    .frame(100.0, 40.0),
            ),
            9.0,
            Some(RED),
        );
        is(
            face(
                crate::views::Surface::new(
                    Text::new("Card").frame(100.0, 40.0),
                    crate::views::SurfaceRole::Canvas,
                )
                .corner_radius(8.0)
                .fill(BLUE),
            ),
            8.0,
            Some(BLUE),
        );
        assert_eq!(face(Text::new("Only text")), None);
        assert_eq!(face(tile(RED).padding(9.0)), None, "it is not that large");
    }
}

mod files {
    use super::*;
    use crate::file_drop::{DroppedFile, DroppedFiles, FileDrag};

    fn named(name: &str) -> DroppedFiles {
        DroppedFiles::new([DroppedFile::from_path(name)])
    }

    fn unnamed() -> DroppedFiles {
        DroppedFiles::new([DroppedFile::unnamed("image/png")])
    }

    fn destination(write: impl Fn(String) + Clone + 'static) -> impl View + Clone {
        let (targeted, enter, dropped, around) =
            (write.clone(), write.clone(), write.clone(), write);
        column(vec![
            Box::new(tile(RED).drop_destination(|_: u32, _| panic!("of another type"))),
            Box::new(
                tile(BLUE)
                    .drop_destination(move |files: DroppedFiles, at| {
                        let name = files.files()[0].name().unwrap().to_owned();
                        dropped(alloc::format!("drop {name} at {},{}", at.x, at.y));
                    })
                    .accepts(|files| files.may_have_extension(&["png"]))
                    .on_targeted(move |on| targeted(alloc::format!("targeted {on}")))
                    .on_enter(move |_| enter("enter".into())),
            ),
        ])
        .drop_destination(move |files: DroppedFiles, _| {
            around(alloc::format!("around {}", files.files().len()));
        })
    }

    fn at(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn drag(host: &mut Host, drag: FileDrag) -> bool {
        let taken = host.pipeline.handle_file_drag(drag);
        host.frame();
        assert!(!host.is_dragging(), "the other application shows them");
        taken
    }

    #[test]
    fn files_from_outside_reach_the_view_below() {
        let (log, write) = log();
        let mut host = Host::new(destination(write));
        let files = named("/home/me/a.png");
        let moved = |x, y| FileDrag::Moved {
            files: files.clone(),
            at: at(x, y),
        };
        assert!(drag(&mut host, moved(10.0, 10.0)));
        assert!(taken(&log).is_empty());
        assert!(drag(&mut host, moved(10.0, 50.0)));
        assert!(drag(&mut host, moved(12.0, 52.0)));
        assert_eq!(taken(&log), ["targeted true", "enter"]);
        // What the pointer does meanwhile is not about the drag.
        host.move_to(10.0, 10.0);
        host.pipeline
            .handle_event(&Event::Focus(crate::event::FocusEvent::Lost));
        assert!(taken(&log).is_empty());
        let dropped = FileDrag::Dropped {
            files: files.clone(),
            at: at(12.0, 52.0),
        };
        assert!(drag(&mut host, dropped));
        assert_eq!(taken(&log), ["targeted false", "drop a.png at 12,12"]);
        // It is over.
        assert!(!drag(&mut host, FileDrag::Left));
        assert!(taken(&log).is_empty());
        assert!(!host.pipeline.has_active_animation());
    }

    #[test]
    fn leaving_ends_the_highlight() {
        let (log, write) = log();
        let mut host = Host::new(destination(write));
        let moved = FileDrag::Moved {
            files: unnamed(),
            at: at(10.0, 50.0),
        };
        drag(&mut host, moved.clone());
        drag(&mut host, FileDrag::Left);
        assert_eq!(taken(&log), ["targeted true", "enter", "targeted false"]);
        // So does a press, if the end was not reported.
        drag(&mut host, moved);
        host.press(10.0, 50.0);
        assert_eq!(taken(&log), ["targeted true", "enter", "targeted false"]);
    }

    #[test]
    fn names_that_come_with_the_drop_are_asked_for_again() {
        let (log, write) = log();
        let mut host = Host::new(destination(write));
        let place = at(10.0, 50.0);
        let files = unnamed();
        drag(&mut host, FileDrag::Moved { files, at: place });
        assert_eq!(taken(&log), ["targeted true", "enter"]);
        let files = named("notes.txt");
        drag(&mut host, FileDrag::Dropped { files, at: place });
        assert_eq!(taken(&log), ["targeted false", "around 1"]);

        // Without having been above the window before.
        let files = named("b.png");
        drag(&mut host, FileDrag::Dropped { files, at: place });
        assert_eq!(
            taken(&log),
            [
                "targeted true",
                "enter",
                "targeted false",
                "drop b.png at 10,10"
            ]
        );
    }

    #[test]
    fn a_drop_without_files_only_ends_the_drag() {
        let (log, write) = log();
        let mut host = Host::new(destination(write));
        let (files, place) = (DroppedFiles::default(), at(10.0, 50.0));
        drag(&mut host, FileDrag::Moved { files, at: place });
        assert_eq!(taken(&log), ["targeted true", "enter"]);
        let files = DroppedFiles::default();
        assert!(!drag(&mut host, FileDrag::Dropped { files, at: place }));
        assert_eq!(taken(&log), ["targeted false"]);
    }

    #[test]
    fn files_replace_a_drag_of_the_window() {
        let (log, write) = log();
        let mut host = Host::new(source_and_target(write));
        host.press(10.0, 10.0);
        host.move_to(30.0, 90.0);
        assert!(host.is_dragging());
        assert!(taken(&log).contains(&String::from("target true")));
        let files = named("a.png");
        assert!(!host.pipeline.handle_file_drag(FileDrag::Moved {
            files,
            at: at(10.0, 90.0),
        }));
        assert!(!host.is_dragging());
        assert!(taken(&log).contains(&String::from("target false")));
        host.pipeline.handle_file_drag(FileDrag::Left);
        assert!(!host.pipeline.has_active_animation());
    }

    #[test]
    fn a_list_scrolls_below_files_at_its_edge() {
        let (_, write) = log();
        let mut host = Host::new(scrolling(write));
        let before = host.pixel(150, 50);
        let moved = FileDrag::Moved {
            files: unnamed(),
            at: at(150.0, 198.0),
        };
        drag(&mut host, moved);
        assert!(host.pipeline.has_active_animation());
        // One row further.
        for _ in 0..200 {
            host.tick(4);
            if host.pixel(150, 50) != before {
                break;
            }
        }
        assert_ne!(host.pixel(150, 50), before);
        drag(&mut host, FileDrag::Left);
        assert!(!host.pipeline.has_active_animation());
    }
}
