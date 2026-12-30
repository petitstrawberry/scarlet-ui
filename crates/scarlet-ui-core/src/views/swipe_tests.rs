use super::*;
use crate::accessibility::{AccessibilityAction, AccessibilityActions, AccessibilityRole};
use crate::event::{KeyCode, TouchPhase};
use crate::state::State;
use crate::view::ViewExt;
use crate::views::list_host::{Host, PLAIN, state};
use crate::views::{LazyVStack, ListView, Rectangle, ScrollView, ScrollbarVisibility};
use alloc::vec;

type Log = State<Vec<String>>;

fn actions(log: &Log, id: usize) -> SwipeActions {
    let action = |name: &str| {
        let (log, entry) = (log.clone(), alloc::format!("{name} {id}"));
        SwipeAction::new(name, move || log.update(|log| log.push(entry.clone())))
    };
    SwipeActions::new()
        .leading([action("Read")])
        .trailing([action("Delete").destructive(), action("Move")])
}

/// How far a row opens for its trailing buttons. A label can be wider than the
/// least width of a button, depending on the font of the machine.
fn trailing_width() -> f32 {
    let width = |action: &SwipeAction| button_width(action);
    actions(&state(Vec::new()), 0)
        .trailing
        .iter()
        .map(width)
        .sum()
}

/// Rows of 40 points in a window of 300.
fn rows(log: &Log, full: bool) -> ScrollView<LazyVStack> {
    let log = log.clone();
    ScrollView::new(LazyVStack::new(100, 40.0, move |id| {
        let row = Rectangle::new().fill(Color::rgb(id as u8, 200, 0));
        row.swipe_actions(actions(&log, id).full_swipe(full))
    }))
    .scrollbar_visibility(ScrollbarVisibility::Never)
}

/// Where the left edges of the first rows are.
fn places(host: &Host) -> Vec<f32> {
    fn find(element: &dyn Element, out: &mut Vec<f32>) {
        for child in element.children() {
            if (element.render_object()).is_some_and(|object| object.can_be_swiped()) {
                out.push(child.position().x);
            }
            find(child.as_ref(), out);
        }
    }
    let mut out = Vec::new();
    find(host.pipeline.element_tree().root().unwrap(), &mut out);
    out.truncate(3);
    out
}

fn rest(host: &mut Host) {
    host.pipeline.advance_animations(Duration::from_secs(1));
    host.frame();
}

fn swipe(host: &mut Host, y: i32, from: i32, to: i32) {
    host.touch(TouchPhase::Down, (from, y));
    for step in 1..=5 {
        host.touch(TouchPhase::Move, (from + (to - from) * step / 5, y));
    }
    host.touch(TouchPhase::Up, (to, y));
    rest(host);
}

fn trackpad(host: &mut Host, y: i32, deltas: &[(i32, i32)]) {
    let phases = (deltas.iter()).map(|delta| (*delta, WheelPhase::Moved));
    let mut first = true;
    for ((delta_x, delta_y), phase) in phases.chain([((0, 0), WheelPhase::Ended)]) {
        let phase = if core::mem::take(&mut first) {
            WheelPhase::Started
        } else {
            phase
        };
        let source = ScrollSource::Trackpad;
        let x = 100;
        host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: delta_x as f32,
            delta_y: delta_y as f32,
            x: x as f32,
            y: y as f32,
            phase,
            source,
        }));
        host.frame();
    }
    rest(host);
}

#[test]
fn a_finger_uncovers_buttons_that_a_tap_runs() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, false));
    swipe(&mut host, 60, 250, 150);
    let open = places(&host)[1];
    assert_eq!(open, -trailing_width());
    assert_eq!(places(&host)[0], 0.0);
    host.tap((290, 60));
    rest(&mut host);
    assert_eq!(log.get(), ["Delete 1"]);
    assert_eq!(places(&host)[1], 0.0);
    swipe(&mut host, 60, 250, 150);
    host.tap((180, 60));
    assert_eq!(log.get(), ["Delete 1", "Move 1"]);
    rest(&mut host);
    // The other side.
    swipe(&mut host, 100, 50, 120);
    assert_eq!(places(&host)[2], MIN_BUTTON_WIDTH);
    host.click((20, 100), PLAIN);
    rest(&mut host);
    assert_eq!(log.get()[2..], ["Read 2"]);
    // Even the whole width only uncovers them.
    swipe(&mut host, 60, 290, 5);
    assert_eq!(log.get().len(), 3);
    // Pushed back a little, it goes on by itself.
    swipe(&mut host, 60, 50, 90);
    assert_eq!(places(&host)[1], 0.0);
}

#[test]
fn a_tap_on_the_row_or_elsewhere_closes_it() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, false));
    for at in [(50, 60), (50, 100)] {
        swipe(&mut host, 60, 250, 150);
        assert!(places(&host)[1] < 0.0);
        host.tap(at);
        rest(&mut host);
        assert_eq!(places(&host), [0.0; 3], "{at:?}");
        swipe(&mut host, 60, 250, 150);
        host.click(at, PLAIN);
        rest(&mut host);
        assert_eq!(places(&host), [0.0; 3], "{at:?}");
    }
    // Only one is open.
    swipe(&mut host, 60, 250, 150);
    swipe(&mut host, 20, 250, 150);
    assert_eq!(places(&host)[1], 0.0);
    assert!(places(&host)[0] < 0.0);
    assert!(log.get().is_empty());
}

#[test]
fn a_full_swipe_runs_the_first_action() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, true));
    swipe(&mut host, 60, 290, 90);
    assert_eq!(log.get(), ["Delete 1"]);
    assert_eq!(places(&host)[1], 0.0);
    swipe(&mut host, 60, 290, 140);
    assert_eq!(log.get().len(), 1, "that was half of it");
}

#[test]
fn scrolling_stays_what_it_was() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, true));
    let top = |host: &Host| {
        let first = host.items()[0].clone();
        first.bounds.top() - first.properties.position.unwrap().0 as f32 * 40.0
    };
    // A finger that moves down and a little sideways.
    host.touch(TouchPhase::Down, (150, 250));
    for step in 1..=5 {
        host.touch(TouchPhase::Move, (150 - step * 4, 250 - step * 20));
    }
    host.touch(TouchPhase::Up, (130, 150));
    host.pipeline.cancel_animations();
    assert_eq!(places(&host), [0.0; 3]);
    assert!(top(&host) < -50.0);
    let before = top(&host);
    trackpad(&mut host, 60, &[(-2, -10), (-8, -20), (-30, -10)]);
    assert_eq!(places(&host), [0.0; 3]);
    assert!(top(&host) < before);
}

#[test]
fn two_fingers_on_a_trackpad_uncover_the_buttons() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, true));
    trackpad(&mut host, 60, &[(-10, -1), (-30, -12), (-400, 0)]);
    assert_eq!(places(&host)[1], -trailing_width());
    assert!(log.get().is_empty(), "momentum is not a full swipe");
    trackpad(&mut host, 60, &[(10, -1), (400, 0)]);
    assert_eq!(places(&host)[1], 0.0, "and it stops there");
    trackpad(&mut host, 60, &[(10, -1), (40, 0)]);
    assert_eq!(places(&host)[1], MIN_BUTTON_WIDTH);
    trackpad(&mut host, 100, &[(-1, -10), (0, -10)]);
    assert_eq!(places(&host), [0.0; 3], "scrolling closes it");
}

#[test]
fn a_view_in_the_row_that_scrolls_sideways_goes_first() {
    let log = state(Vec::new());
    let wide = Rectangle::new().frame(900.0, 60.0);
    let inner = ScrollView::new(wide).horizontal().frame(200.0, 60.0);
    let mut host = Host::new(inner.swipe_actions(actions(&log, 0)).frame(300.0, 60.0));
    swipe(&mut host, 150, 190, 60);
    assert_eq!(places(&host), [0.0]);
}

#[test]
fn a_menu_has_the_same_commands() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, false));
    host.mouse(MouseButton::Right, true, (50, 60), 1);
    let nodes = host.pipeline.accessibility_tree().nodes;
    let names: Vec<_> = (nodes.iter().map(|node| &node.properties))
        .filter(|node| node.role == AccessibilityRole::MenuItem)
        .map(|node| node.label.clone())
        .collect();
    assert_eq!(names, ["Read", "Delete", "Move"]);
    host.key(KeyCode::Down, PLAIN);
    host.key(KeyCode::Enter, PLAIN);
    assert_eq!(log.get(), ["Read 1"]);
    let nodes = host.pipeline.accessibility_tree().nodes;
    let with_menu = (nodes.iter())
        .find(|node| (node.properties.actions).contains(AccessibilityActions::SHOW_MENU))
        .unwrap();
    assert!(host.act(with_menu, AccessibilityAction::ShowMenu));
    assert!(host.pipeline.context_menu_is_open());
}

#[test]
fn a_row_that_can_be_swiped_can_still_be_moved() {
    let (items, log) = (state(vec![0_usize, 1, 2, 3]), state(Vec::new()));
    let commands = log.clone();
    let list = ListView::new(items.clone(), state(None), 40.0, move |_, id, _| {
        Rectangle::new().swipe_actions(actions(&commands, id))
    })
    .reorderable(true);
    let mut host = Host::new(list);
    host.touch(TouchPhase::Down, (150, 20));
    host.pipeline.advance_animations(Duration::from_secs(1));
    for y in [30, 60, 90, 95] {
        host.touch(TouchPhase::Move, (150, y));
    }
    host.touch(TouchPhase::Up, (150, 95));
    rest(&mut host);
    assert_eq!(items.get(), [1, 2, 0, 3]);
    swipe(&mut host, 60, 250, 150);
    assert!(places(&host)[1] < 0.0);
}

#[test]
fn a_disabled_row_stays_in_its_place() {
    let log = state(Vec::new());
    let mut host = Host::new(rows(&log, true).disabled(true));
    swipe(&mut host, 60, 290, 20);
    trackpad(&mut host, 60, &[(-30, 0), (-30, 0)]);
    assert_eq!(places(&host), [0.0; 3]);
    host.mouse(MouseButton::Right, true, (50, 60), 1);
    assert!(!host.pipeline.context_menu_is_open());
    assert!(log.get().is_empty());
}

#[test]
fn an_open_row_is_not_open_for_the_item_that_takes_its_place() {
    let (items, log) = (state(vec![0_usize, 1, 2, 3]), state(Vec::new()));
    let list = ListView::new(items.clone(), state(None), 40.0, move |_, id, _| {
        let row = Rectangle::new().swipe_actions(actions(&log, id));
        row.key(id)
    });
    let mut host = Host::new(list);
    swipe(&mut host, 60, 250, 150);
    assert!(places(&host)[1] < 0.0);
    items.set(vec![0, 2, 3]);
    host.frame();
    assert_eq!(places(&host), [0.0; 3]);
}

#[test]
fn a_wheel_closes_an_open_row() {
    let mut host = Host::new(rows(&state(Vec::new()), false));
    swipe(&mut host, 60, 250, 150);
    assert!(places(&host)[1] < 0.0);
    host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
        delta_x: 0.0,
        delta_y: -10.0,
        x: 100.0,
        y: 100.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Wheel,
    }));
    rest(&mut host);
    assert_eq!(places(&host), [0.0; 3]);
}

#[test]
fn an_open_row_follows_its_width_and_buttons() {
    let count = state(2);
    let (width, shown) = (state(300.0), count.clone());
    #[derive(Clone)]
    struct Row(State<f32>, State<usize>);
    impl View for Row {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::ComponentElement::new_with_builder(
                self.clone(),
                |row| {
                    let names = ["First of them", "Second of them", "Third of them"];
                    let actions = names.map(|name| SwipeAction::new(name, || {}));
                    let actions = SwipeActions::new().trailing(actions[..row.1.get()].to_vec());
                    let content = Rectangle::new().swipe_actions(actions);
                    Box::new(content.frame(row.0.get(), 40.0))
                },
            ))
        }
        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            vec![&self.0, &self.1]
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let row = Row(width.clone(), shown).frame(300.0, 300.0);
    let mut host = Host::new(row);
    let place = |host: &Host| places(host)[0];
    swipe(&mut host, 150, 250, 100);
    let two = place(&host);
    assert!((-240.0..-150.0).contains(&two), "{two}");
    count.set(1);
    host.frame();
    rest(&mut host);
    let one = place(&host);
    assert_eq!(
        one,
        libm::roundf(-button_width(&SwipeAction::new("First of them", || {})))
    );
    count.set(2);
    host.frame();
    rest(&mut host);
    assert_eq!(place(&host), two);
    // Part of a narrower row remains.
    width.set(200.0);
    host.frame();
    assert_eq!(place(&host), -160.0);
    width.set(300.0);
    host.frame();
    assert_eq!(place(&host), two);
    count.set(0);
    host.frame();
    rest(&mut host);
    assert_eq!(place(&host), 0.0);
    // It stays shut when they come back.
    count.set(2);
    host.frame();
    rest(&mut host);
    assert_eq!(place(&host), 0.0);
}
