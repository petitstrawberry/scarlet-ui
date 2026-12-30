use super::*;
use crate::event::{KeyCode, MouseButton, TouchPhase};
use crate::view::ViewExt;
use crate::views::list_host::{Host, PLAIN, state};
use crate::views::{
    GridView, LazyVStack, ListView, Rectangle, ScrollView, Table, TableColumn, Text, TreeView,
    VStack,
};
use alloc::collections::BTreeSet;

struct Page {
    host: Host,
    refreshing: State<bool>,
    begun: State<u32>,
}

fn action(begun: &State<u32>) -> impl Fn() + 'static {
    let begun = begun.clone();
    move || begun.update(|begun| *begun += 1)
}

impl Page {
    /// Rows of 40 points in a window of 300.
    fn new(count: usize) -> Self {
        let (refreshing, begun) = (state(false), state(0));
        let rows = LazyVStack::new(count, 40.0, |_| Rectangle::new());
        let page = ScrollView::new(rows).refreshable(refreshing.clone(), action(&begun));
        Self {
            host: Host::new(page),
            refreshing,
            begun,
        }
    }

    /// Where the first row is.
    fn top(&self) -> f32 {
        let first = self.host.items()[0].clone();
        first.bounds.top() - first.properties.position.unwrap().0 as f32 * 40.0
    }

    fn rest(&mut self) {
        (self.host.pipeline).advance_animations(Duration::from_secs(1));
        self.host.frame();
    }

    fn spinners(&self) -> usize {
        self.host.nodes(AccessibilityRole::ProgressIndicator).len()
    }

    fn drag(&mut self, from: i32, stops: &[i32]) {
        self.host.touch(TouchPhase::Down, (100, from));
        for y in stops {
            self.host.touch(TouchPhase::Move, (100, *y));
        }
    }

    fn trackpad(&mut self, deltas: &[i32]) {
        for (index, delta_y) in deltas.iter().enumerate() {
            let phase = match index {
                0 => WheelPhase::Started,
                _ => WheelPhase::Moved,
            };
            self.wheel(*delta_y, phase);
        }
        self.wheel(0, WheelPhase::Ended);
    }

    fn wheel(&mut self, delta_y: i32, phase: WheelPhase) {
        (self.host.pipeline).handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: delta_y as f32,
            x: 100.0,
            y: 100.0,
            phase,
            source: ScrollSource::Trackpad,
        }));
        self.host.frame();
    }
}

#[test]
fn pulling_far_enough_begins_the_work_once() {
    for count in [100, 2] {
        let mut page = Page::new(count);
        page.drag(50, &[70, 100, 130]);
        assert!(page.top() > 20.0 && page.top() < 60.0, "{}", page.top());
        assert_eq!(page.begun.get(), 0);
        page.host.touch(TouchPhase::Up, (100, 130));
        page.rest();
        assert_eq!(page.top(), 0.0, "that was not far enough");

        page.drag(50, &[70, 130, 200, 210, 150, 220]);
        assert_eq!((page.begun.get(), page.refreshing.get()), (1, true));
        page.host.touch(TouchPhase::Up, (100, 220));
        page.rest();
        assert_eq!((page.top(), page.spinners()), (ROOM, 1));
        assert!(page.host.pipeline.has_visual_animation(), "it turns");
        page.refreshing.set(false);
        page.host.frame();
        page.rest();
        assert_eq!((page.top(), page.spinners()), (0.0, 0));
        assert!(!page.host.pipeline.has_visual_animation());
        assert_eq!(page.begun.get(), 1);
    }
}

#[test]
fn a_finger_that_goes_back_scrolls_again() {
    let mut page = Page::new(100);
    page.drag(150, &[170, 200]);
    assert!(page.top() > 0.0);
    for y in [150, 100, 50] {
        page.host.touch(TouchPhase::Move, (100, y));
    }
    assert!(page.top() < -40.0, "{}", page.top());
    // From further down, it scrolls to the top and goes on from there.
    for y in [100, 150, 200, 250, 290] {
        page.host.touch(TouchPhase::Move, (100, y));
    }
    assert!(page.top() > 0.0, "{}", page.top());
    page.host.touch(TouchPhase::Up, (100, 290));
    page.rest();
    assert_eq!((page.top(), page.begun.get()), (0.0, 0));
}

#[test]
fn the_end_can_be_reached_while_it_lasts() {
    let mut page = Page::new(100);
    page.refreshing.set(true);
    page.host.frame();
    page.rest();
    assert_eq!((page.top(), page.begun.get()), (ROOM, 0));
    page.host.mouse(MouseButton::Left, true, (100, 200), 1);
    page.host.key(KeyCode::End, PLAIN);
    page.trackpad(&[-100_000]);
    let last = page.host.items().last().unwrap().clone();
    assert_eq!(last.properties.position, Some((99, 100)));
    assert!(last.bounds.bottom() <= 300.5, "{:?}", last.bounds);
}

#[test]
fn a_trackpad_pulls_only_from_the_top() {
    let mut page = Page::new(100);
    page.trackpad(&[-10, -90]);
    assert_eq!(page.top(), -100.0);
    page.trackpad(&[60, 300, 300]);
    page.rest();
    assert_eq!((page.top(), page.begun.get()), (0.0, 0));
    page.trackpad(&[30, 30]);
    page.rest();
    assert_eq!((page.top(), page.begun.get()), (0.0, 0));
    page.trackpad(&[30, 100, 30]);
    page.rest();
    assert_eq!((page.top(), page.begun.get()), (ROOM, 1));
}

#[test]
fn a_list_can_be_refreshed_and_a_disabled_one_cannot() {
    for disabled in [false, true] {
        let (refreshing, begun) = (state(false), state(0));
        let items = state((0..50).collect::<Vec<u32>>());
        let list = ListView::new(items, state(None), 40.0, |_, _, _| Text::new("Row"))
            .refreshable(refreshing.clone(), action(&begun))
            .keyboard_selection(true)
            .disabled(disabled);
        let mut page = Page {
            host: Host::new(list),
            refreshing,
            begun,
        };
        page.drag(50, &[70, 130, 200]);
        page.host.touch(TouchPhase::Up, (100, 200));
        page.rest();
        let expected = if disabled { (0.0, 0) } else { (ROOM, 1) };
        assert_eq!((page.top(), page.begun.get()), expected);
    }
}

#[test]
fn grids_tables_and_trees_can_be_refreshed_too() {
    let items = || state((0..50).collect::<Vec<u32>>());
    let views: [fn(State<Vec<u32>>, State<bool>, State<u32>) -> Box<dyn View>; 3] = [
        |items, refreshing, begun| {
            let grid = GridView::new(items, state(None), 3, 40.0, |_, _, _| Rectangle::new());
            Box::new(grid.refreshable(refreshing, action(&begun)))
        },
        |items, refreshing, begun| {
            let column = TableColumn::text("Name", |item: &u32| alloc::format!("{item}"));
            let table = Table::new(items, |item| *item, vec![column]);
            Box::new(table.refreshable(refreshing, action(&begun)))
        },
        |items, refreshing, begun| {
            let keys = state(BTreeSet::new());
            let row = |_: &u32| Text::new("Row");
            let tree = TreeView::new(items, |item| *item, keys, |_| Vec::new(), row);
            Box::new(tree.refreshable(refreshing, action(&begun)))
        },
    ];
    for view in views {
        let (refreshing, begun) = (state(false), state(0));
        let view =
            crate::views::list::AnyView::new(view(items(), refreshing.clone(), begun.clone()));
        let mut page = Page {
            host: Host::new(view),
            refreshing,
            begun,
        };
        page.drag(50, &[70, 130, 200]);
        page.host.touch(TouchPhase::Up, (100, 200));
        page.rest();
        assert_eq!((page.begun.get(), page.spinners()), (1, 1));
    }
}

#[test]
fn a_view_that_is_disabled_while_it_is_pulled_lets_go() {
    use crate::element::ComponentElement;
    /// Off once the work has begun.
    #[derive(Clone)]
    struct Off(State<bool>, State<bool>);
    impl View for Off {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
                let off = view.1.clone();
                let rows = LazyVStack::new(100, 40.0, |_| Rectangle::new());
                let page = ScrollView::new(rows);
                let page = page.refreshable(view.0.clone(), move || off.set(true));
                Box::new(page.disabled(view.1.get()))
            }))
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.1]
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let (refreshing, off) = (state(false), state(false));
    let mut page = Page {
        host: Host::new(Off(refreshing.clone(), off.clone())),
        refreshing,
        begun: state(0),
    };
    page.drag(50, &[70, 130, 200, 220]);
    assert!(off.get());
    page.host.touch(TouchPhase::Up, (100, 220));
    page.rest();
    assert_eq!(page.top(), ROOM);
    page.refreshing.set(false);
    off.set(false);
    page.host.frame();
    page.rest();
    assert_eq!(page.top(), 0.0);
}

#[test]
fn the_same_view_shown_twice_is_pulled_by_itself() {
    let (refreshing, begun) = (state(false), state(0));
    let rows = LazyVStack::new(100, 40.0, |_| Rectangle::new());
    let page = ScrollView::new(rows).refreshable(refreshing.clone(), action(&begun));
    let two = VStack::new((page.clone().frame(300.0, 150.0), page.frame(300.0, 150.0)));
    let mut host = Host::new(two);
    let drag = |host: &mut Host, from: i32, to: i32| {
        host.touch(TouchPhase::Down, (100, from));
        for step in 1..=5 {
            host.touch(TouchPhase::Move, (100, from + (to - from) * step / 5));
        }
        host.touch(TouchPhase::Up, (100, to));
    };
    // The lower one is not at its top any more. The upper one still is.
    drag(&mut host, 290, 160);
    drag(&mut host, 160, 175);
    assert_eq!(begun.get(), 0, "it scrolls back");
    drag(&mut host, 10, 140);
    assert_eq!(begun.get(), 1);
    refreshing.set(false);
    host.frame();
    drag(&mut host, 200, 230);
    assert_eq!(begun.get(), 1);
    let trackpad = |host: &mut Host, y: i32, delta_y: i32| {
        for phase in [WheelPhase::Started, WheelPhase::Moved, WheelPhase::Ended] {
            let ended = phase == WheelPhase::Ended;
            host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: if ended { 0.0 } else { delta_y as f32 },
                x: 100.0,
                y: y as f32,
                phase,
                source: ScrollSource::Trackpad,
            }));
            host.frame();
        }
    };
    trackpad(&mut host, 200, -40);
    trackpad(&mut host, 50, 80);
    assert_eq!(begun.get(), 2, "the upper one");
    refreshing.set(false);
    host.frame();
    trackpad(&mut host, 200, 80);
    assert_eq!(begun.get(), 2, "the lower one scrolls first");
}

#[test]
fn it_never_takes_more_height_than_there_is() {
    for height in [0.0, 20.0, 47.0, 60.0] {
        let rows = LazyVStack::new(100, 40.0, |_| Rectangle::new());
        let page = ScrollView::new(rows).refreshable(state(true), || {});
        let mut element = page.create_element();
        let size = element.layout(LayoutConstraints::loose(300.0, height));
        assert_eq!(size.height, height);
        let size = element.layout(LayoutConstraints::tight(300.0, height));
        assert_eq!(size.height, height);
    }
}
