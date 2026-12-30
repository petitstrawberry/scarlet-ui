use super::*;
use crate::accessibility::AccessibilityRole;
use crate::views::{ListView, Text};
use alloc::format;

struct List {
    host: Host,
    items: State<Vec<usize>>,
    selected: State<Option<usize>>,
    moves: Rc<RefCell<Vec<(usize, usize)>>>,
}

fn list(count: usize) -> List {
    list_of(count, |view| view)
}

fn list_of(count: usize, with: impl FnOnce(ListView<usize>) -> ListView<usize>) -> List {
    let items = State::new(generate_state_id(), (0..count).collect::<Vec<_>>());
    let selected = State::new(generate_state_id(), None);
    let moves = Rc::new(RefCell::new(Vec::new()));
    let log = moves.clone();
    let view = ListView::new(items.clone(), selected.clone(), 40.0, |_, item, _| {
        Text::new(format!("Item {item}"))
    })
    .keyboard_selection(true)
    .reorderable(true)
    .on_reorder(move |from, to| log.borrow_mut().push((from, to)));
    List {
        host: Host::new(with(view)),
        items,
        selected,
        moves,
    }
}

impl List {
    fn first(&self, count: usize) -> Vec<usize> {
        self.items.get().into_iter().take(count).collect()
    }

    /// Where the first visible row is.
    fn top(&self) -> (String, f32) {
        let nodes = self.host.pipeline.accessibility_tree().nodes;
        let mut rows = nodes
            .iter()
            .filter(|node| node.properties.role == AccessibilityRole::Text)
            .map(|node| (node.properties.label.clone(), node.bounds.top()));
        rows.next().unwrap()
    }

    /// Where the row of an item is.
    fn row(&self, item: usize) -> f32 {
        let nodes = self.host.pipeline.accessibility_tree().nodes;
        let label = format!("Item {item}");
        let row = nodes.iter().find(|node| node.properties.label == label);
        row.unwrap().bounds.top()
    }

    fn alt(&mut self, keycode: KeyCode) {
        let modifiers = KeyModifiers {
            alt: true,
            ..KeyModifiers::empty()
        };
        let event = KeyEvent::Pressed { keycode, modifiers };
        self.host.pipeline.handle_event(&Event::Keyboard(event));
        self.host.frame();
    }

    fn scroll(&mut self, by: f32) {
        self.host.send(MouseEvent::Wheel {
            x: 50.0,
            y: 100.0,
            delta_x: 0.0,
            delta_y: -by,
            source: ScrollSource::Trackpad,
            phase: WheelPhase::Moved,
        });
    }

    /// Lay out everything, as a change of the window does.
    fn lay_out(&mut self) {
        for height in [240.0, 200.0] {
            self.host.pipeline.resize(Size::new(300.0, height));
            self.host.frame();
        }
    }
}

#[test]
fn rows_make_room_while_one_is_dragged() {
    let mut list = list(4);
    list.selected.set(Some(1));
    // A click has the list take the focus.
    list.host.press(50.0, 20.0);
    list.host.release(50.0, 20.0);
    list.host.move_to(299.0, 199.0);
    let before = list.host.screen.clone();
    list.host.press(50.0, 20.0);
    list.host.move_to(50.0, 30.0);
    assert_eq!(list.first(4), [0, 1, 2, 3]);
    list.host.move_to(50.0, 60.0);
    assert_eq!(list.first(4), [1, 0, 2, 3]);
    list.host.move_to(50.0, 100.0);
    assert_eq!(list.first(4), [1, 2, 0, 3]);
    assert_eq!(list.selected.get(), Some(0), "it stays with its item");
    assert!(list.moves.borrow().is_empty());
    list.host.release(50.0, 100.0);
    list.host.tick(500);
    assert_eq!(*list.moves.borrow(), [(0, 2)]);
    assert_eq!(list.first(4), [1, 2, 0, 3]);
    // Back again, and all looks as before: nothing is left translucent.
    list.host.drag((50.0, 100.0), (50.0, 10.0));
    assert_eq!(list.first(4), [0, 1, 2, 3]);
    list.host.move_to(299.0, 199.0);
    list.host.frame();
    assert!(list.host.screen == before);
}

#[test]
fn a_cancelled_drag_puts_the_item_back() {
    let mut list = list(4);
    list.selected.set(Some(0));
    list.host.press(50.0, 20.0);
    list.host.move_to(50.0, 100.0);
    assert_eq!(list.first(4), [1, 2, 0, 3].map(|item| item));
    assert_eq!(list.selected.get(), Some(2));
    let escape = KeyEvent::Pressed {
        keycode: KeyCode::Escape,
        modifiers: KeyModifiers::empty(),
    };
    list.host.pipeline.handle_event(&Event::Keyboard(escape));
    list.host.tick(500);
    assert_eq!(list.first(4), [0, 1, 2, 3]);
    assert_eq!(list.selected.get(), Some(0));
    assert!(list.moves.borrow().is_empty());
}

#[test]
fn below_the_last_row_is_the_end() {
    let mut list = list(3);
    list.host.drag((50.0, 20.0), (50.0, 180.0));
    assert_eq!(list.first(3), [1, 2, 0]);
    assert_eq!(*list.moves.borrow(), [(0, 2)]);
}

#[test]
fn a_drag_at_the_edge_goes_far_and_the_list_does_not_jump() {
    let mut list = list(100);
    list.selected.set(Some(0));
    list.host.frame();
    list.host.press(50.0, 60.0);
    list.host.move_to(50.0, 80.0);
    list.host.move_to(50.0, 198.0);
    for _ in 0..60 {
        list.host.tick(16);
    }
    list.host.move_to(50.0, 100.0);
    let at = list.items.get().iter().position(|item| *item == 1).unwrap();
    assert!(at > 8, "{at}");
    let top = list.top();
    assert_eq!(list.selected.get(), Some(0));
    list.host.release(50.0, 100.0);
    list.host.tick(500);
    assert_eq!(list.top(), top, "no jump to the selection");
    // Up over the selection, which is far away.
    list.selected.set(Some(at - 1));
    list.host.frame();
    let top = list.top();
    list.host.press(50.0, 100.0);
    list.host.move_to(50.0, 60.0);
    list.host.release(50.0, 60.0);
    list.host.tick(500);
    assert_eq!(list.top(), top);
    // Choosing another one scrolls there as ever.
    list.selected.set(Some(0));
    list.host.frame();
    assert_ne!(list.top(), top);
}

#[test]
fn alt_and_the_arrow_keys_move_the_selected_item() {
    let mut list = list(3);
    list.host.press(50.0, 20.0);
    list.host.release(50.0, 20.0);
    list.selected.set(Some(0));
    list.host.frame();
    list.alt(KeyCode::Down);
    assert_eq!(list.first(3), [1, 0, 2]);
    assert_eq!(list.selected.get(), Some(1));
    list.alt(KeyCode::Up);
    list.alt(KeyCode::Up);
    assert_eq!(list.first(3), [0, 1, 2]);
    assert_eq!(*list.moves.borrow(), [(0, 1), (1, 0)]);
}

#[test]
fn a_list_with_keys_does_not_scroll_along_with_the_dragged_item() {
    let mut list = list_of(100, |view| view.item_key(|item| (*item).into()));
    let top = list.row(0);
    list.scroll(400.0);
    assert_eq!(list.row(10), top);
    // The topmost visible row, which the list keeps in its place otherwise.
    list.host.press(50.0, 20.0);
    list.host.move_to(50.0, 60.0);
    list.lay_out();
    assert_eq!(list.row(11), top);
    list.host.move_to(50.0, 100.0);
    assert_eq!(list.row(11), top);
    assert_eq!(list.items.get()[10..14], [11, 12, 10, 13]);
    list.host.release(50.0, 100.0);
    list.host.tick(500);
    assert_eq!(*list.moves.borrow(), [(10, 12)]);
    // What is seen stays when the application adds something above it.
    list.items.update(|items| items.insert(0, 100));
    list.lay_out();
    assert_eq!(list.row(11), top);

    list.selected.set(Some(11));
    list.host.frame();
    list.alt(KeyCode::Down);
    list.lay_out();
    assert_eq!(list.row(12), top);
}
