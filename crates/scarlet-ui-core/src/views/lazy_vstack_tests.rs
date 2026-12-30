//! Items that are as high as their content.
use super::*;
use crate::accessibility::AccessibilityTree;
use crate::event::{Event, MouseEvent, ScrollSource, WheelPhase};
use crate::pipeline::RenderingPipeline;
use crate::state::{Listenable, generate_state_id};
use crate::view::ViewExt;
use crate::views::{Either, ScrollView, Text, Window};
use crate::{ComponentElement, vstack};
use core::cell::Cell;

const HEIGHT: f32 = 200.0;

/// Between 12 and 71.
fn height(id: usize) -> f32 {
    12.0 + ((id * 37) % 60) as f32
}

fn row(id: usize) -> impl View + Clone + 'static {
    Text::new(format!("Row {id}")).frame(100.0, height(id))
}

struct Host {
    pipeline: RenderingPipeline,
    tree: AccessibilityTree,
}

impl Host {
    fn new(view: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", view)
                .decorated(false)
                .size(Size::new(300.0, HEIGHT))
                .create_element(),
        );
        pipeline.layout_initial();
        pipeline.render_for_present();
        let tree = pipeline.accessibility_tree();
        Self { pipeline, tree }
    }

    fn frame(&mut self) {
        self.pipeline.render_for_present();
        self.tree = self.pipeline.accessibility_tree();
    }

    fn wheel(&mut self, delta_y: f32) {
        self.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            x: 50.0,
            y: 100.0,
            delta_x: 0.0,
            delta_y: -delta_y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        self.frame();
    }

    /// The number and the middle of the texts of the visible rows.
    fn rows(&self) -> Vec<(usize, f32)> {
        let rows = self.tree.nodes.iter().filter_map(|node| {
            let id = node.properties.label.strip_prefix("Row ")?.parse().ok()?;
            let middle = node.bounds.top() + node.bounds.size.height / 2.0;
            let is_visible = middle > 0.0 && middle < HEIGHT;
            is_visible.then_some((id, middle))
        });
        rows.collect()
    }

    /// Check that the visible rows are next to each other, as high as they are.
    #[track_caller]
    fn check(&self, ids: impl Fn(usize) -> usize) -> Vec<(usize, f32)> {
        let rows = self.rows();
        assert!(rows.len() >= 2, "{rows:?}");
        for pair in rows.windows(2) {
            let ((id, middle), (next, next_middle)) = (pair[0], pair[1]);
            assert_eq!(next, ids(id), "{rows:?}");
            let distance = (height(id) + height(next)) / 2.0;
            assert!((next_middle - middle - distance).abs() < 1.1, "{rows:?}");
        }
        rows
    }
}

#[track_caller]
fn check_moved(before: &[(usize, f32)], after: &[(usize, f32)], by: f32) {
    let mut common = 0;
    for (id, middle) in before {
        if let Some((_, now)) = after.iter().find(|(other, _)| other == id) {
            assert!((now - middle - by).abs() < 1.1, "{before:?} {after:?}");
            common += 1;
        }
    }
    assert!(common > 0, "{before:?} {after:?}");
}

#[test]
fn scrolling_moves_what_is_visible_by_what_was_scrolled() {
    for estimate in [5.0, 40.0, 200.0] {
        let built = Rc::new(Cell::new(0));
        let count = built.clone();
        let list = LazyVStack::fitting(200, estimate, move |index| {
            count.set(count.get() + 1);
            row(index)
        });
        // Something above and below, and room around it.
        let page = vstack![
            Text::new("Title"),
            list.cache_extent(50.0),
            Text::new("End")
        ];
        let mut host = Host::new(ScrollView::new(page.padding(10.0)).wheel_scale(1.0));
        assert!(built.get() < 80, "built {}", built.get());
        let mut before = host.check(|id| id + 1);
        assert_eq!(before[0].0, 0);
        for step in 0..60 {
            // Down, up a little, far down and back.
            let delta = [30.0, -20.0, 90.0, 10.0, -70.0, 60.0][step % 6];
            host.wheel(delta);
            let after = host.check(|id| id + 1);
            if before[0].0 > 0 && after[0].0 > 0 {
                check_moved(&before, &after, -delta);
            }
            before = after;
        }
        host.wheel(1_000_000.0);
        host.wheel(1_000_000.0);
        host.wheel(1_000_000.0);
        let rows = host.check(|id| id + 1);
        assert_eq!(rows.last().unwrap().0, 199);
        let end = host
            .tree
            .nodes
            .iter()
            .find(|node| node.properties.label == "End");
        let end = end.expect("the text below the list").bounds.bottom();
        assert!((end - (HEIGHT - 10.0)).abs() < 1.5, "{end}");
        // All the way back past items that have not been built.
        for _ in 0..30 {
            let before = host.check(|id| id + 1);
            host.wheel(-45.0);
            check_moved(&before, &host.check(|id| id + 1), 45.0);
        }
        host.wheel(-1_000_000.0);
        host.wheel(-1_000_000.0);
        assert_eq!(host.check(|id| id + 1)[0].0, 0);
    }
}

#[derive(Clone)]
struct Chat(crate::state::State<Vec<usize>>);

impl View for Chat {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |chat| {
            let ids = chat.0.get();
            let keys = ids.clone();
            let list = LazyVStack::fitting(ids.len(), 30.0, move |index| row(ids[index]));
            Box::new(
                ScrollView::new(list.item_key(move |index| keys[index].into())).wheel_scale(1.0),
            )
        }))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn items_added_above_leave_the_visible_ones_in_place() {
    let ids = State::new(generate_state_id(), (100..200).collect::<Vec<_>>());
    let mut host = Host::new(Chat(ids.clone()));
    for _ in 0..10 {
        host.wheel(100.0);
    }
    let before = host.check(|id| id + 1);
    assert!(before[0].0 > 110, "{before:?}");
    ids.update(|ids| {
        ids.splice(0..0, 50..100);
    });
    host.frame();
    check_moved(&before, &host.check(|id| id + 1), 0.0);
    ids.update(|ids| {
        ids.drain(..70);
    });
    host.frame();
    check_moved(&before, &host.check(|id| id + 1), 0.0);
    ids.update(|ids| ids.extend(200..300));
    host.frame();
    check_moved(&before, &host.check(|id| id + 1), 0.0);
    ids.update(|ids| ids.clear());
    host.frame();
    assert!(host.rows().is_empty());
}

#[test]
fn an_item_that_grows_moves_the_ones_below() {
    #[derive(Clone)]
    struct Growing(State<f32>);
    impl View for Growing {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |row| {
                Box::new(Text::new("Grows").frame(50.0, row.0.get()))
            }))
        }
        fn listenables(&self) -> Vec<&dyn Listenable> {
            alloc::vec![&self.0]
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let tall = State::new(generate_state_id(), 20.0);
    let first = tall.clone();
    let list = LazyVStack::fitting(50, 40.0, move |index| match index {
        0 => Either::A(Growing(first.clone())),
        _ => Either::B(row(index)),
    });
    let mut host = Host::new(ScrollView::new(list).wheel_scale(1.0));
    let before = host.check(|id| id + 1);
    tall.set(60.0);
    host.frame();
    check_moved(&before, &host.check(|id| id + 1), 40.0);
}

#[test]
fn everything_is_there_without_a_scroll_view() {
    let list = |count| LazyVStack::fitting(count, 1.0, |index| row(index % 3)).spacing(4.0);
    let mut element = list(30).create_element();
    let size = element.layout(LayoutConstraints::loose(300.0, f32::INFINITY));
    assert_eq!(element.children().len(), 30);
    let rows: f32 = (0..30).map(|index| height(index % 3)).sum();
    assert_eq!(size, Size::new(300.0, rows + 29.0 * 4.0));
    let empty = list(0)
        .create_element()
        .layout(LayoutConstraints::loose(300.0, 100.0));
    assert_eq!(empty.height, 0.0);
}
