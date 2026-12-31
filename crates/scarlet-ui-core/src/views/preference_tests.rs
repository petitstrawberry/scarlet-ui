//! What reading preferences costs. What it shows is tested with the public API
//! in `tests/preferences.rs`.

use super::*;
use crate::event::{Event, MouseEvent, ScrollSource, WheelPhase};
use crate::pipeline::RenderingPipeline;
use crate::state::{State, generate_state_id};
use crate::testing::alloc_counter::measure_allocations;
use crate::view::ViewExt;
use crate::views::rebuilt::Rebuilt;
use crate::views::{AnyView, LazyVStack, Rectangle, ScrollView, VStack, Window};
use core::cell::Cell;

std::thread_local! {
    pub(super) static VISITS: Cell<usize> = const { Cell::new(0) };
}

struct Places;

impl PreferenceKey for Places {
    type Value = Vec<Rect>;

    fn default_value() -> Vec<Rect> {
        Vec::new()
    }

    fn reduce(all: &mut Vec<Rect>, next: Vec<Rect>) {
        all.extend(next);
    }
}

struct Host(RenderingPipeline);

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        let window = Window::new("Test", content).decorated(false);
        pipeline.set_root(window.size(Size::new(200.0, 160.0)).create_element());
        pipeline.layout_initial();
        let mut host = Self(pipeline);
        host.frame();
        host.frame();
        host
    }

    /// How many elements the phase looked at in a frame.
    fn frame(&mut self) -> usize {
        VISITS.set(0);
        self.0.render_for_present().unwrap();
        assert!(!self.0.has_dirty());
        VISITS.get()
    }

    fn scroll(&mut self) -> usize {
        assert!(self.0.handle_event(&Event::Mouse(MouseEvent::Wheel {
            x: 20.0,
            y: 20.0,
            delta_x: 0.0,
            delta_y: -3.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        })));
        self.frame()
    }

    fn redraw(&mut self) -> usize {
        self.0.request_redraw();
        self.frame()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.0.teardown();
    }
}

fn block() -> impl View + Clone {
    Rectangle::new().frame(40.0, 20.0)
}

fn placed() -> impl View + Clone {
    block().anchor_preference::<Places>(Anchor::bounds(), |rect| alloc::vec![rect])
}

fn rows(row: impl View + Clone) -> impl View + Clone {
    let rows = LazyVStack::new(1000, 24.0, move |_| VStack::new((row.clone(), block())));
    ScrollView::new(rows).frame(180.0, 120.0)
}

#[test]
fn a_window_without_readers_is_not_looked_at() {
    let state = State::new(generate_state_id(), 10.0_f32);
    let content = Rebuilt::new(state.clone(), |width| {
        VStack::new((Rectangle::new().frame(width, 10.0), rows(placed())))
    });
    let mut host = Host::new(content);
    for step in 0..5 {
        state.set(20.0 + step as f32);
        assert_eq!(host.frame(), 0);
        assert_eq!(host.scroll(), 0);
        assert_eq!(host.redraw(), 0);
    }
    // One in another window does not matter.
    let _other = Host::new(placed().on_preference_change::<Places>(|_| {}));
    assert_eq!(host.scroll(), 0);
}

#[test]
fn a_frame_in_which_nothing_changed_is_free() {
    let content = rows(placed()).overlay_preference::<Places, _>(|_, _| block());
    let mut host = Host::new(content);
    assert!(host.scroll() > 0);
    assert_eq!(host.frame(), 0);
    assert!(!host.0.has_dirty());
}

#[test]
fn only_the_way_to_readers_and_values_is_walked() {
    let still = || VStack::new((0..200).map(|_| block()).collect::<Vec<_>>());
    let read = |values: AnyView| {
        let content = VStack::new((rows(block()), values));
        let read = content.on_preference_change::<Places>(|_| {});
        VStack::new((still().frame(10.0, 0.0), read))
    };
    // Nothing but the way to the reader.
    let none = Host::new(read(AnyView::new(block()))).scroll();
    assert!(none < 20, "{none} visits");
    let one = Host::new(read(AnyView::new(placed()))).scroll();
    assert!(one > none && one < none + 10, "{one} and {none} visits");
}

#[test]
fn a_reader_that_is_gone_costs_nothing() {
    let state = State::new(generate_state_id(), true);
    let content = Rebuilt::new(state.clone(), |reads| {
        let list = rows(placed());
        if reads {
            AnyView::new(list.on_preference_change::<Places>(|_| {}))
        } else {
            AnyView::new(list)
        }
    });
    let mut host = Host::new(content);
    assert!(host.scroll() > 0);
    state.set(false);
    host.frame();
    assert_eq!(host.scroll(), 0);
    let owner = host.0.element_tree().pipeline_id();
    assert!(!crate::pipeline::has_preference_readers(owner));
    state.set(true);
    host.frame();
    assert!(crate::pipeline::has_preference_readers(owner));
    drop(host);
    assert!(!crate::pipeline::has_preference_readers(owner));
}

#[test]
fn views_that_give_values_do_not_make_scrolling_allocate() {
    fn count(content: impl View + Clone) -> usize {
        let mut host = Host::new(content);
        for _ in 0..4 {
            host.scroll();
        }
        // Three pixels, within one row.
        measure_allocations(|| {
            host.scroll();
        })
        .allocations
    }
    let plain = count(rows(VStack::new((block(),))));
    assert_eq!(count(rows(placed())), plain);
}
