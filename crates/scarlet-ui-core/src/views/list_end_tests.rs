use crate::color::Color;
use crate::event::{Event, MouseEvent, ScrollSource, WheelPhase};
use crate::geometry::Size;
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::{State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::{
    GridView, LazyVStack, ListView, Rectangle, ScrollView, Table, TableColumn, VStack, Window,
};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

const WIDTH: u32 = 100;
const HEIGHT: u32 = 100;
const ROW: f32 = 20.0;
const GREEN: u32 = 0xff00_ff00;

fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn row(item: usize) -> impl View + Clone + use<> {
    Rectangle::new().fill(Color::rgb(item as u8, 0u8, 200u8))
}

fn row_pixel(item: usize) -> u32 {
    Color::rgb(item as u8, 0u8, 200u8).to_bgra()
}

#[derive(Clone, Default)]
struct Calls(Arc<AtomicUsize>);

impl Calls {
    fn counter(&self) -> impl Fn() + Send + Sync + 'static {
        let calls = self.0.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn take(&self) -> usize {
        self.0.swap(0, Ordering::SeqCst)
    }
}

struct Host(RenderingPipeline);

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
        let mut host = Self(pipeline);
        host.run();
        host
    }

    /// Several cycles of the application: callbacks, then a frame.
    fn run(&mut self) {
        for _ in 0..4 {
            self.0.render_for_present().unwrap();
            crate::schedule::run_due();
        }
    }

    fn scroll(&mut self, by: i32) {
        self.0.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0,
            // Four counts of a trackpad are one pixel.
            delta_y: -4 * by,
            x: 20,
            // Below the titles of a table.
            y: 50,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        self.run();
    }

    fn pixel(&mut self, y: u32) -> u32 {
        self.0.request_redraw();
        let PresentedFrame::Cpu { buffer, .. } = self.0.render_for_present().unwrap() else {
            panic!("a requested redraw presents");
        };
        buffer.get_pixel(50, y).unwrap()
    }
}

/// `make` shows items of 20 pixels each, in one column.
fn check_calls<V: View + Clone>(make: impl FnOnce(State<Vec<usize>>, Calls) -> V) {
    let (items, calls) = (state((0..50).collect::<Vec<usize>>()), Calls::default());
    let mut host = Host::new(make(items.clone(), calls.clone()));
    assert_eq!(calls.take(), 0, "far away");
    host.scroll(700);
    assert_eq!(calls.take(), 0, "still far away");
    host.scroll(10_000);
    assert_eq!(calls.take(), 1);
    host.scroll(-50);
    host.scroll(50);
    assert_eq!(calls.take(), 0, "still near, with the same items");
    host.scroll(-1000);
    host.scroll(10_000);
    assert_eq!(calls.take(), 1, "near anew");
    items.update(|items| items.push(50));
    host.run();
    assert_eq!(calls.take(), 1, "still near, with others");
    items.update(|items| items.extend(51..100));
    host.run();
    assert_eq!(calls.take(), 0, "far away after adding many");
    items.set(Vec::new());
    host.run();
    assert_eq!(calls.take(), 1, "nothing left");
}

#[test]
fn a_list_calls_once_when_its_end_comes_near() {
    check_calls(|items, calls| {
        ListView::new(items, state(None), ROW, |_, item, _| row(item)).on_reach_end(calls.counter())
    });
}

#[test]
fn a_grid_calls_once_when_its_end_comes_near() {
    check_calls(|items, calls| {
        GridView::new(items, state(None), 1, ROW, |_, item, _| row(item))
            .on_reach_end(calls.counter())
    });
}

#[test]
fn a_table_calls_once_when_its_end_comes_near() {
    check_calls(|items, calls| {
        let column = TableColumn::new("Color", |item: &usize| row(*item));
        Table::new(items, |item: &usize| *item, [column])
            .row_height(ROW)
            .on_reach_end(calls.counter())
    });
}

#[test]
fn a_list_fills_itself_and_stops_when_nothing_comes() {
    let items = state(Vec::new());
    let calls = Calls::default();
    let (count, add) = (calls.counter(), items.clone());
    let list = ListView::new(items.clone(), state(None), ROW, |_, item: usize, _| {
        row(item)
    })
    .on_reach_end(move || {
        count();
        // Three at a time, up to the seventh. Loading again adds nothing.
        add.update(|items| items.extend((items.len()..7).take(3)));
    });
    let mut host = Host::new(list);
    host.run();
    assert_eq!(items.get(), [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(calls.take(), 4);
    host.run();
    assert_eq!(calls.take(), 0);
}

#[test]
fn other_items_count_even_if_there_are_as_many() {
    let items = state(Vec::from([1, 2, 3]));
    let calls = Calls::default();
    let list = ListView::new(items.clone(), state(None), ROW, |_, item: usize, _| {
        row(item)
    })
    .item_key(|item| (*item).into())
    .on_reach_end(calls.counter());
    let mut host = Host::new(list);
    assert_eq!(calls.take(), 1);
    items.set(Vec::from([1, 2, 3]));
    host.run();
    assert_eq!(calls.take(), 0);
    items.set(Vec::from([4, 5, 6]));
    host.run();
    assert_eq!(calls.take(), 1);
}

#[test]
fn what_is_above_a_stack_counts_from_the_first_layout_on() {
    let calls = Calls::default();
    let header = Rectangle::new().frame(100.0, 1000.0);
    let stack = LazyVStack::new(10, ROW, row).on_reach_end(calls.counter());
    let mut host = Host::new(
        ScrollView::new(VStack::new((header, stack)).spacing(0.0)).content_size(100.0, 1200.0),
    );
    assert_eq!(calls.take(), 0);
    host.scroll(950);
    assert_eq!(calls.take(), 0);
    host.scroll(100);
    assert_eq!(calls.take(), 1);
}

#[test]
fn a_view_that_is_gone_does_not_call() {
    let calls = Calls::default();
    let list = ListView::new(state(Vec::new()), state(None), ROW, |_, item: usize, _| {
        row(item)
    })
    .on_reach_end(calls.counter());
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(Window::new("Test", list).create_element());
    pipeline.layout_initial();
    pipeline.teardown();
    crate::schedule::run_due();
    assert_eq!(calls.take(), 0);
}

#[derive(Clone)]
struct Page {
    items: State<Vec<usize>>,
    loading: State<bool>,
    grid: bool,
}

impl View for Page {
    fn create_element(&self) -> alloc::boxed::Box<dyn crate::element::Element> {
        let build = |page: &Self| -> alloc::boxed::Box<dyn View> {
            let footer = page.loading.get().then(|| {
                Rectangle::new()
                    .fill(Color::rgb(0u8, 255u8, 0u8))
                    .frame_height(30.0)
            });
            let items = page.items.clone();
            if page.grid {
                let grid = GridView::new(items, state(None), 1, ROW, |_, item, _| row(item));
                alloc::boxed::Box::new(grid.footer(footer))
            } else {
                let list = ListView::new(items, state(None), ROW, |_, item, _| row(item));
                // Leaving it out altogether is the same as `None`.
                alloc::boxed::Box::new(match footer {
                    Some(footer) => list.footer(footer),
                    None => list,
                })
            }
        };
        alloc::boxed::Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            build,
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.loading]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn a_footer_follows_the_last_item_and_keeps_the_position() {
    for grid in [false, true] {
        let (items, loading) = (state((0..20).collect()), state(false));
        let mut host = Host::new(Page {
            items: items.clone(),
            loading: loading.clone(),
            grid,
        });
        host.scroll(10_000);
        assert_eq!(host.pixel(95), row_pixel(19));
        loading.set(true);
        host.run();
        assert_eq!(host.pixel(95), row_pixel(19), "the position is kept");
        host.scroll(10_000);
        assert_eq!(host.pixel(95), GREEN);
        assert_eq!(host.pixel(71), GREEN);
        assert_eq!(host.pixel(69), row_pixel(19));
        items.update(|items| items.push(20));
        host.run();
        assert_eq!(host.pixel(80), row_pixel(20), "new items push it down");
        loading.set(false);
        host.run();
        host.scroll(10_000);
        assert_eq!(host.pixel(95), row_pixel(20));
        items.set(Vec::from([5]));
        loading.set(true);
        host.run();
        assert_eq!(host.pixel(10), row_pixel(5));
        assert_eq!(host.pixel(30), GREEN);
    }
}
