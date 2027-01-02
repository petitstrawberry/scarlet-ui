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
    let items = State::new((0..count).collect::<Vec<_>>());
    let selected = State::new(None);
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
fn a_cancelled_drag_goes_back_to_the_row_of_its_item() {
    for keyed in [false, true] {
        let mut list = list_of(4, |view| {
            if keyed {
                view.item_key(|item| (*item).into())
            } else {
                view
            }
        });
        list.host.press(50.0, 20.0);
        list.host.move_to(50.0, 100.0);
        assert_eq!(list.first(4), [1, 2, 0, 3]);
        let escape = KeyEvent::Pressed {
            keycode: KeyCode::Escape,
            modifiers: KeyModifiers::empty(),
        };
        list.host.pipeline.handle_event(&Event::Keyboard(escape));
        // Frame by frame up to the last one that shows the preview.
        let mut last = 100.0;
        for _ in 0..17 {
            list.host.tick(10);
            let preview = list.host.pipeline.drag_preview().unwrap();
            let at = preview.follow.at.y;
            // A keyed row is found again only after the next rebuild, so the
            // first frame can still aim at where it was, under a pixel off.
            assert!(at <= last + 1.0, "{keyed}: straight there, {at} after {last}");
            last = at;
        }
        assert_eq!(list.first(4), [0, 1, 2, 3]);
        assert!(
            (last - 20.0).abs() < 6.0,
            "{keyed}: at the first row, {last}"
        );
        list.host.tick(20);
        assert!(!list.host.is_dragging());
    }
}

#[test]
fn a_row_shows_no_press_and_grows_a_little_once_it_is_lifted() {
    fn swell(host: &Host) -> Option<f32> {
        fn find(element: &dyn Element) -> Option<f32> {
            let map = element
                .render_object()
                .and_then(|it| it.subtree_transform());
            (map.map(|map| map.xx))
                .or_else(|| (element.children().iter()).find_map(|it| find(it.as_ref())))
        }
        find(host.pipeline.element_tree().root().unwrap())
    }
    for finger in [false, true] {
        let mut list = list(4);
        if finger {
            list.host.touch(TouchPhase::Down, 50.0, 20.0);
            list.host.tick(300);
        } else {
            list.host.press(50.0, 20.0);
            list.host.tick(300);
        }
        assert_eq!(swell(&list.host), None, "{finger}");
        assert!(!list.host.pipeline.has_visual_animation());
        if finger {
            list.host.tick(110);
        } else {
            list.host.move_to(50.0, 26.0);
        }
        assert!(list.host.is_dragging());
        for _ in 0..60 {
            list.host.tick(16);
        }
        let grown = (swell(&list.host).expect("it is lifted") - 1.0) * WIDTH as f32;
        assert!((grown - 3.0).abs() < 0.1, "{finger}: by {grown}");
        if finger {
            list.host.touch(TouchPhase::Up, 50.0, 20.0);
        } else {
            list.host.release(50.0, 26.0);
        }
        assert_eq!(swell(&list.host), None, "{finger}");
        assert!(!list.host.pipeline.has_active_animation());
    }
}

#[test]
fn a_deleted_row_finishes_its_exit_transition() {
    use crate::animation::{Animation, Transition};
    fn leaving(element: &dyn Element) -> bool {
        element.is_leaving()
            || element
                .children()
                .iter()
                .any(|child| leaving(child.as_ref()))
    }
    let items = State::new((0..6).collect::<Vec<_>>());
    let selected = State::new(None);
    let view = ListView::new(items.clone(), selected, 40.0, |_, item, _| {
        Text::new(format!("Item {item}"))
            .transition(Transition::opacity())
            .key(crate::view::ViewKey::Value(item as u64))
    })
    .keyboard_selection(true)
    .item_key(|item: &usize| (*item).into());
    let mut host = Host::new(view);
    fn root<'a>(host: &'a Host) -> &'a dyn Element {
        host.pipeline.element_tree().root().unwrap()
    }
    assert!(!leaving(root(&host)));
    crate::with_animation(Animation::linear(core::time::Duration::from_millis(100)), || {
        items.update(|items| {
            items.remove(1);
        });
    });
    host.frame();
    assert!(leaving(root(&host)), "the row is leaving, not gone");
    host.tick(50);
    assert!(leaving(root(&host)), "still leaving halfway");
    host.tick(100);
    assert!(!leaving(root(&host)), "gone after its exit");
    assert!(!host.pipeline.has_active_animation());
}

#[test]
fn rows_scrolled_away_and_back_are_all_still_there() {
    use crate::animation::{Animation, Transition};
    let items = State::new((0..300).collect::<Vec<usize>>());
    let view = ListView::new(items.clone(), State::new(None), 40.0, |_, item, _| {
        Text::new(format!("Item {item}"))
            .transition(Transition::opacity().animation(Animation::linear(Duration::from_millis(200))))
    })
    .item_key(|item: &usize| (*item).into());
    let mut host = Host::new(view);
    let rest = host.screen.clone();
    let wheel = |host: &mut Host, by: f32| {
        host.send(MouseEvent::Wheel {
            x: 50.0,
            y: 100.0,
            delta_x: 0.0,
            delta_y: -by,
            source: ScrollSource::Trackpad,
            phase: WheelPhase::Moved,
        });
    };
    wheel(&mut host, 2000.0);
    wheel(&mut host, -2000.0);
    host.tick(1000);
    host.tick(1000);
    // The scrollbar thumb may still show after scrolling; the rows may not differ.
    let changed = rest
        .iter()
        .zip(&host.screen)
        .enumerate()
        .filter(|(at, (a, b))| a != b && at % WIDTH < 280)
        .map(|(at, _)| at)
        .take(10)
        .collect::<Vec<_>>();
    assert!(changed.is_empty(), "rows are not as before, first at {changed:?}");
}

#[test]
fn a_row_deleted_above_the_viewport_changes_nothing_visible() {
    use crate::animation::{Animation, Transition};
    let items = State::new((0..100).collect::<Vec<usize>>());
    let view = ListView::new(items.clone(), State::new(None), 40.0, |_, item, _| {
        Text::new(format!("Item {item}")).transition(Transition::opacity())
    })
    .item_key(|item: &usize| (*item).into());
    let mut host = Host::new(view);
    host.send(MouseEvent::Wheel {
        x: 50.0,
        y: 100.0,
        delta_x: 0.0,
        delta_y: -400.0,
        source: ScrollSource::Trackpad,
        phase: WheelPhase::Moved,
    });
    let before = host.screen.clone();
    crate::with_animation(Animation::linear(Duration::from_millis(100)), || {
        items.update(|items| {
            items.remove(9);
        });
    });
    host.frame();
    // The scrollbar thumb moves because the content got shorter; the rows
    // themselves must not change (no fading row over the first visible one).
    let changed = before
        .iter()
        .zip(&host.screen)
        .enumerate()
        .filter(|(at, (a, b))| a != b && at % WIDTH < 280)
        .count();
    assert_eq!(changed, 0, "what is visible did not change");
}

#[test]
fn a_lifted_row_preview_is_opaque_and_casts_a_shadow() {
    fn find_swollen(element: &dyn Element) -> Option<&dyn Element> {
        if element
            .render_object()
            .is_some_and(|object| object.as_any().is::<crate::views::drag_drop::SwollenRenderObject>())
        {
            return Some(element);
        }
        element
            .children()
            .iter()
            .find_map(|child| find_swollen(child.as_ref()))
    }

    fn any_translucent(element: &dyn Element) -> bool {
        let own = element
            .render_object()
            .is_some_and(|object| object.subtree_opacity() < 0.99);
        own || element
            .children()
            .iter()
            .any(|child| any_translucent(child.as_ref()))
    }

    let mut list = list(4);
    list.host.move_to(299.0, 199.0);
    list.host.frame();
    let rest = list.host.screen.clone();
    list.host.press(50.0, 20.0);
    list.host.move_to(50.0, 60.0);
    for _ in 0..30 {
        list.host.tick(16);
    }
    assert!(list.host.is_dragging());
    let preview = list.host.pipeline.drag_preview().expect("a preview");
    assert!(preview.is_row);
    let root = list.host.pipeline.element_tree().root().unwrap();
    let swollen = find_swollen(root).expect("the preview element");
    assert!(!any_translucent(swollen), "the preview must not let rows below show through");
    // The shadow falls just below the lifted row, over the row under it.
    let grab = preview.follow.grab.expect("grabbed");
    let bottom = (preview.follow.at.y - grab.y + preview.size.height) as i32;
    let luminance = |screen: &[u32], x: usize, y: usize| -> u32 {
        let pixel = screen[y * WIDTH + x].to_be_bytes();
        u32::from(pixel[1]) + u32::from(pixel[2]) + u32::from(pixel[3])
    };
    let darkest = |screen: &[u32]| {
        ((bottom + 2) as usize..(bottom + 7) as usize)
            .flat_map(|y| (120..200).map(move |x| luminance(screen, x, y)))
            .min()
            .unwrap()
    };
    assert!(
        darkest(&list.host.screen) < darkest(&rest),
        "shadow below={} rest={} bottom={bottom} at={:?} grab={grab:?}",
        darkest(&list.host.screen),
        darkest(&rest),
        preview.follow.at,
    );
    list.host.release(50.0, 60.0);
    list.host.tick(500);
    assert!(!list.host.is_dragging());
}

/// Tiles of an application, which go elsewhere together with their key.
#[derive(Clone)]
struct Tiles(State<Vec<u32>>);

impl View for Tiles {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                let order = &view.0;
                let tile = |id: u32| {
                    let (entered, ended) = (order.clone(), order.clone());
                    Text::new("Tile")
                        .frame(300.0, 40.0)
                        .draggable(id)
                        .on_drag(move |active| {
                            if !active {
                                ended.set(alloc::vec![0, 1, 2, 3]);
                            }
                        })
                        .drop_destination(|_: u32, _| {})
                        .on_enter(move |dragged| {
                            entered.update(|order| {
                                let from = order.iter().position(|it| it == dragged).unwrap();
                                let to = order.iter().position(|it| *it == id).unwrap();
                                let moved = order.remove(from);
                                order.insert(to, moved);
                            });
                        })
                        .key(id)
                };
                let tiles = order.get().into_iter().map(tile).collect::<Vec<_>>();
                Box::new(VStack::new(tiles).spacing(0.0))
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn a_cancelled_drag_follows_a_view_that_goes_back_only_then() {
    let order = State::new(alloc::vec![0, 1, 2, 3]);
    let mut host = Host::new(Tiles(order.clone()));
    host.press(50.0, 20.0);
    host.move_to(50.0, 100.0);
    assert_eq!(order.get(), [1, 2, 0, 3]);
    let escape = KeyEvent::Pressed {
        keycode: KeyCode::Escape,
        modifiers: KeyModifiers::empty(),
    };
    host.pipeline.handle_event(&Event::Keyboard(escape));
    assert_eq!(order.get(), [0, 1, 2, 3]);
    for _ in 0..17 {
        host.tick(10);
    }
    let at = host.pipeline.drag_preview().unwrap().follow.at.y;
    assert!((at - 20.0).abs() < 6.0, "at the first place, not at {at}");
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

#[test]
fn nothing_is_kept_of_a_list_that_is_gone() {
    use crate::views::reorder::{is_known, moves};
    let mut list = list(4);
    let id = list.items.id();
    list.host.drag((50.0, 20.0), (50.0, 100.0));
    assert_eq!(list.first(4), [1, 2, 0, 3]);
    let moved = moves(id);
    assert!(moved > 0);
    // Described anew, it is still the same list.
    list.items.update(|items| items.push(4));
    list.host.frame();
    assert_eq!(moves(id), moved);
    // Also if it goes away while a row is dragged.
    list.host.press(50.0, 20.0);
    list.host.move_to(50.0, 60.0);
    let List { host, items, .. } = list;
    assert!(is_known(id));
    drop(host);
    assert!(!is_known(id));
    drop(items);
}
