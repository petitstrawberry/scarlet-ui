use super::*;
use crate::color::Color;
use crate::view::ViewExt;
use crate::views::list_host::{CONTROL, Host, PLAIN, SHIFT, state};
use crate::views::{GridView, ListView, Menu, MenuItemContent, Rectangle};
use core::cell::RefCell;

fn keys<const N: usize>(keys: [u32; N]) -> BTreeSet<u32> {
    keys.into()
}

type Built = Rc<RefCell<Vec<(u32, bool)>>>;

/// Rows of 20 points, whose keys are ten times their index.
fn list(
    items: &State<Vec<u32>>,
    last: &State<Option<usize>>,
    selected: &State<BTreeSet<u32>>,
    built: &Built,
) -> ListView<u32> {
    let built = built.clone();
    ListView::new(items.clone(), last.clone(), 20.0, move |index, id, at| {
        built.borrow_mut().push((id, at == Some(index)));
        Rectangle::new().fill(if at.is_some() {
            Color::RED
        } else {
            Color::BLUE
        })
    })
    .multiple_selection(selected.clone(), |id| *id)
}

fn row(index: i32) -> (i32, i32) {
    (50, index * 20 + 10)
}

#[test]
fn clicks_select_toggle_and_extend_and_build_only_what_changes() {
    let items = state((0..1000).map(|index| index * 10).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let mut host = Host::new(list(&items, &last, &selected, &built));
    host.click(row(2), PLAIN);
    assert_eq!(selected.get(), keys([20]));
    assert_eq!(last.get(), Some(2));
    assert_eq!(host.marked(), [2]);
    built.borrow_mut().clear();
    host.click(row(4), CONTROL);
    assert_eq!(selected.get(), keys([20, 40]));
    assert_eq!(*built.borrow(), [(40, true)], "one row looks different");
    built.borrow_mut().clear();
    host.click(row(2), CONTROL);
    assert_eq!(*built.borrow(), [(20, false)]);
    host.click(row(4), PLAIN);
    host.click(row(7), SHIFT);
    assert_eq!(selected.get(), keys([40, 50, 60, 70]));
    host.click(row(3), SHIFT);
    assert_eq!(selected.get(), keys([30, 40]), "from the same item");
    assert_eq!(host.marked(), [3, 4]);

    // The keys go with their items.
    items.update(|items| items.insert(0, 5));
    host.frame();
    assert_eq!(host.marked(), [4, 5]);
    items.set(vec![40, 30, 7]);
    host.frame();
    assert_eq!(host.marked(), [0, 1]);
    // Below the last item is nothing.
    host.click((50, 280), CONTROL);
    assert_eq!(host.marked(), [0, 1]);
    host.click((50, 280), PLAIN);
    assert_eq!(selected.get(), keys([]));
    assert_eq!(last.get(), None);
}

#[test]
fn keys_extend_select_all_and_nothing() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let opened = state(None);
    let open = opened.clone();
    let list = list(&items, &last, &selected, &built).on_activate(move |at| open.set(Some(at)));
    let mut host = Host::new(list);
    assert!(!host.key(KeyCode::Down, PLAIN), "nothing has focus");
    host.click(row(5), PLAIN);
    host.key(KeyCode::Down, SHIFT);
    host.key(KeyCode::Down, SHIFT);
    assert_eq!(selected.get(), keys([5, 6, 7]));
    host.key(KeyCode::Up, SHIFT);
    assert_eq!(selected.get(), keys([5, 6]));
    host.key(KeyCode::Down, PLAIN);
    assert_eq!(selected.get(), keys([7]));
    host.key(KeyCode::End, SHIFT);
    assert_eq!(selected.get(), (7..100).collect());
    assert_eq!(last.get(), Some(99), "and it is in view");
    assert!(host.items().last().unwrap().bounds.bottom() <= 300.5);
    host.key(KeyCode::Char('a'), CONTROL);
    assert_eq!(selected.get().len(), 100);
    assert!(host.key(KeyCode::Escape, PLAIN));
    assert_eq!(selected.get(), keys([]));
    assert!(
        !host.key(KeyCode::Escape, PLAIN),
        "what is around can have it"
    );
    host.key(KeyCode::Home, PLAIN);
    host.key(KeyCode::Enter, PLAIN);
    assert_eq!(opened.get(), Some(0));
    host.mouse(MouseButton::Left, true, row(3), 2);
    assert_eq!(opened.get(), Some(3));
}

#[test]
fn a_press_on_several_waits_for_the_release_and_a_menu_keeps_them() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let menu = Menu::new(vec![MenuItemContent::new("Delete")]);
    let mut host = Host::new(list(&items, &last, &selected, &built).context_menu(menu));
    host.click(row(1), PLAIN);
    host.click(row(3), SHIFT);
    host.mouse(MouseButton::Left, true, row(2), 1);
    assert_eq!(selected.get(), keys([1, 2, 3]));
    host.mouse(MouseButton::Left, false, row(2), 1);
    assert_eq!(selected.get(), keys([2]));
    host.click(row(4), SHIFT);
    // The menu is about all of them, or about the one item outside.
    for (at, after) in [(3, keys([2, 3, 4])), (6, keys([6]))] {
        host.mouse(MouseButton::Right, true, row(at), 1);
        assert!(host.pipeline.context_menu_is_open());
        assert_eq!(selected.get(), after);
        host.key(KeyCode::Escape, PLAIN);
        assert_eq!(selected.get(), after, "the menu had the key");
    }
}

#[test]
fn taps_add_and_remove_while_selecting() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let selecting = state(false);
    let list = list(&items, &last, &selected, &built).selecting(selecting.clone());
    let mut host = Host::new(list);
    host.tap(row(1));
    host.tap(row(2));
    assert_eq!(selected.get(), keys([2]));
    selecting.set(true);
    host.tap(row(4));
    host.tap(row(6));
    host.tap(row(2));
    assert_eq!(selected.get(), keys([4, 6]));
    let item = host.items()[7].clone();
    assert!(host.act(&item, AccessibilityAction::Activate));
    assert_eq!(selected.get(), keys([4, 6, 7]));
    selecting.set(false);
    host.tap(row(5));
    assert_eq!(selected.get(), keys([5]));
}

#[test]
fn a_moved_item_stays_selected_with_the_others() {
    let items = state((0..10).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let mut host = Host::new(list(&items, &last, &selected, &built).reorderable(true));
    host.click(row(1), PLAIN);
    host.click(row(2), CONTROL);
    let alt = KeyModifiers { alt: true, ..PLAIN };
    assert!(host.key(KeyCode::Down, alt));
    assert_eq!(items.get()[..4], [0, 1, 3, 2]);
    assert_eq!(selected.get(), keys([1, 2]));
    assert_eq!(host.marked(), [1, 3]);
    // Dragging one of them does not end the selection.
    host.mouse(MouseButton::Left, true, row(1), 1);
    for y in [40, 60, 90] {
        (host.pipeline).handle_event(&Event::Mouse(MouseEvent::Moved {
            x: 50.0,
            y: y as f32,
        }));
        host.frame();
    }
    host.mouse(MouseButton::Left, false, row(4), 1);
    assert_eq!(items.get()[4], 1);
    assert_eq!(selected.get(), keys([1, 2]));
}

#[test]
fn a_disabled_list_ignores_clicks() {
    let items = state((0..10).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let mut host = Host::new(list(&items, &last, &selected, &built).disabled(true));
    host.click(row(1), PLAIN);
    host.tap(row(1));
    let item = host.items()[1].clone();
    assert!(item.properties.disabled);
    assert!(!host.act(&item, AccessibilityAction::Activate));
    assert_eq!(selected.get(), keys([]));
    let grid = GridView::new(items, last, 3, 40.0, |_, _, _| Rectangle::new())
        .multiple_selection(selected.clone(), |id| *id);
    let mut host = Host::new(grid.disabled(true));
    let item = host.items()[1].clone();
    assert!(!host.act(&item, AccessibilityAction::Activate));
    assert_eq!(selected.get(), keys([]));
}

#[test]
fn a_grid_selects_cells_and_nothing_between_them() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected) = (state(None), state(keys([])));
    let grid = GridView::new(items, last.clone(), 3, 40.0, |_, _, at: Option<usize>| {
        Rectangle::new().fill(if at.is_some() {
            Color::RED
        } else {
            Color::BLUE
        })
    })
    .spacing(30.0)
    .row_spacing(10.0)
    .multiple_selection(selected.clone(), |id| *id);
    let mut host = Host::new(grid);
    // Cells of 80 by 40 points, every 110 and every 50.
    host.click((130, 60), PLAIN);
    assert_eq!(selected.get(), keys([4]));
    host.click((10, 110), SHIFT);
    assert_eq!(selected.get(), keys([4, 5, 6]));
    host.key(KeyCode::Down, SHIFT);
    assert_eq!(selected.get(), (4..=9).collect());
    assert_eq!(last.get(), Some(9));
    assert_eq!(host.marked(), [4, 5, 6, 7, 8, 9]);
    host.click((100, 60), CONTROL);
    assert_eq!(host.marked().len(), 6);
    host.click((10, 45), PLAIN);
    assert_eq!(selected.get(), keys([]));
}

#[test]
fn a_range_begins_at_what_is_selected_now() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([3])), Built::default());
    let mut host = Host::new(list(&items, &last, &selected, &built));
    host.click(row(5), SHIFT);
    assert_eq!(selected.get(), keys([3, 4, 5]), "the application chose 3");
    host.click(row(9), PLAIN);
    selected.set(keys([2]));
    host.frame();
    host.key(KeyCode::Down, SHIFT);
    host.key(KeyCode::Down, SHIFT);
    assert_eq!(selected.get(), keys([2, 3, 4]), "and then 2 instead of 9");
    host.key(KeyCode::Escape, PLAIN);
    host.key(KeyCode::Down, SHIFT);
    assert_eq!(selected.get(), keys([0]), "nothing remains of the range");
    // An item that was clicked to remove it still is the end of one.
    host.click(row(6), CONTROL);
    host.click(row(6), CONTROL);
    host.click(row(8), SHIFT);
    assert_eq!(selected.get(), keys([6, 7, 8]));
}

#[test]
fn quick_clicks_do_not_open_an_item_while_selecting() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let list = list(&items, &last, &selected, &built)
        .selecting(state(true))
        .on_activate(|_| panic!("it was opened"));
    let mut host = Host::new(list);
    host.click(row(2), PLAIN);
    host.mouse(MouseButton::Left, true, row(2), 2);
    host.mouse(MouseButton::Left, false, row(2), 2);
    assert_eq!(selected.get(), keys([]));
}

#[test]
fn a_click_builds_only_the_cells_it_changes() {
    let (built, items) = (Built::default(), state((0..100).collect::<Vec<u32>>()));
    let log = built.clone();
    let grid = GridView::new(items.clone(), state(None), 3, 40.0, move |_, id, at| {
        log.borrow_mut().push((id, at.is_some()));
        Rectangle::new()
    })
    .multiple_selection(state(keys([])), |id| *id);
    let mut host = Host::new(grid);
    built.borrow_mut().clear();
    host.click((10, 10), PLAIN);
    assert_eq!(*built.borrow(), [(0, true)]);
    items.update(|items| items.insert(0, 500));
    host.frame();
    assert_eq!(host.marked(), [1]);
}

#[test]
fn arrow_keys_lose_nothing_while_selecting() {
    let items = state((0..100).collect::<Vec<u32>>());
    let (last, selected, built) = (state(None), state(keys([])), Built::default());
    let selecting = state(true);
    let view = list(&items, &last, &selected, &built).selecting(selecting.clone());
    let mut host = Host::new(view);
    host.click(row(8), PLAIN);
    host.click(row(3), PLAIN);
    host.key(KeyCode::Down, PLAIN);
    assert_eq!(selected.get(), keys([3, 4, 8]));
    assert_eq!(last.get(), Some(4));
    host.key(KeyCode::Up, PLAIN);
    assert_eq!(selected.get(), keys([3, 4, 8]), "and take nothing out");
    host.key(KeyCode::Up, PLAIN);
    assert_eq!(selected.get(), keys([2, 3, 4, 8]));
    host.key(KeyCode::Down, SHIFT);
    assert_eq!(selected.get(), keys([2, 3]), "a range is only that");
    // Otherwise there is one item again.
    selecting.set(false);
    host.key(KeyCode::Down, PLAIN);
    assert_eq!(selected.get(), keys([4]));
}
