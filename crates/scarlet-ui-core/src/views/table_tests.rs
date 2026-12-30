use super::*;
use crate::accessibility::{AccessibilityActionRequest, AccessibilityNode, AccessibilityTree};
use crate::event::{ScrollSource, WheelPhase};
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::views::{Button, Window};

const WIDTH: usize = 400;
const HEIGHT: usize = 228;

#[derive(Clone, Debug, PartialEq)]
struct File {
    id: u32,
    name: String,
    size: u32,
}

fn files(count: u32) -> Vec<File> {
    (0..count)
        .map(|id| File {
            id,
            name: alloc::format!("File {id:04}"),
            // Every size appears twice, to see that sorting is stable.
            size: (id / 2 * 37) % 101,
        })
        .collect()
}

fn columns() -> [TableColumn<File>; 3] {
    [
        TableColumn::text("Name", |file: &File| file.name.clone())
            .sort_by_key(|file| file.name.clone()),
        TableColumn::text("Size", |file: &File| alloc::format!("{} kB", file.size))
            .sort_by_key(|file| file.size)
            .alignment(Alignment::Trailing)
            .width(100.0),
        TableColumn::text("Kind", |_: &File| "Text").width(80.0),
    ]
}

fn table(items: &State<Vec<File>>) -> Table<File, u32> {
    Table::new(items.clone(), |file: &File| file.id, columns())
}

struct Host {
    pipeline: RenderingPipeline,
    screen: Vec<u32>,
    modifiers: KeyModifiers,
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
            modifiers: KeyModifiers::empty(),
        };
        host.frame();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return None;
        };
        let pixel = |index| buffer.get_pixel((index % WIDTH) as u32, (index / WIDTH) as u32);
        Some((0..WIDTH * HEIGHT).map(|i| pixel(i).unwrap()).collect())
    }

    /// Present, and check that partial repainting left nothing stale.
    #[track_caller]
    fn frame(&mut self) {
        for _ in 0..3 {
            if let Some(screen) = self.snapshot() {
                self.screen = screen;
            }
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        let stale: Vec<_> = (0..full.len())
            .filter(|index| full[*index] != self.screen[*index])
            .map(|index| (index % WIDTH, index / WIDTH))
            .collect();
        assert!(
            stale.is_empty(),
            "{} stale pixels from {:?} to {:?}",
            stale.len(),
            stale.first(),
            stale.last()
        );
    }

    /// Physical rows that `act` has presented again.
    fn painted(&mut self, act: impl FnOnce(&mut Self)) -> BTreeSet<usize> {
        act(self);
        let PresentedFrame::Cpu { buffer, damage } = self.pipeline.render_for_present().unwrap()
        else {
            return BTreeSet::new();
        };
        let pixel = |index| buffer.get_pixel((index % WIDTH) as u32, (index / WIDTH) as u32);
        self.screen = (0..WIDTH * HEIGHT).map(|i| pixel(i).unwrap()).collect();
        damage
            .expect("only a part is presented")
            .iter()
            .flat_map(|(_, y, _, height)| *y as usize..(y + height) as usize)
            .collect()
    }

    #[track_caller]
    fn mouse(&mut self, event: MouseEvent) -> bool {
        let handled = self.pipeline.handle_event(&Event::Mouse(event));
        self.frame();
        handled
    }

    fn press(&mut self, x: f32, y: f32, click_count: u8) {
        self.pipeline
            .handle_event(&Event::ModifiersChanged(self.modifiers));
        self.mouse(MouseEvent::Moved { x, y });
        self.mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count,
        });
    }

    fn release(&mut self, x: f32, y: f32) {
        self.mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    fn click(&mut self, x: f32, y: f32) {
        self.press(x, y, 1);
        self.release(x, y);
    }

    fn click_row(&mut self, row: usize) {
        self.click(20.0, HEADER_HEIGHT + row as f32 * 28.0 + 14.0);
    }

    #[track_caller]
    fn key(&mut self, keycode: KeyCode) -> bool {
        let modifiers = self.modifiers;
        let handled = self
            .pipeline
            .handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.frame();
        handled
    }

    #[track_caller]
    fn wheel(&mut self, delta_x: f32, delta_y: f32) {
        self.mouse(MouseEvent::Wheel {
            delta_x,
            delta_y,
            x: 50.0,
            y: 100.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        });
    }

    fn tree(&self) -> AccessibilityTree {
        self.pipeline.accessibility_tree()
    }

    fn nodes(&self, role: AccessibilityRole) -> Vec<AccessibilityNode> {
        let mut nodes = self.tree().nodes;
        nodes.retain(|node| node.properties.role == role);
        nodes
    }

    fn header(&self, title: &str) -> AccessibilityNode {
        self.nodes(AccessibilityRole::ColumnHeader)
            .into_iter()
            .find(|node| node.properties.label == title)
            .unwrap()
    }

    /// The texts of the mounted rows, by column.
    fn rows(&self) -> Vec<Vec<String>> {
        let tree = self.tree();
        self.nodes(AccessibilityRole::Row)
            .iter()
            .map(|row| {
                row.children
                    .iter()
                    .map(|cell| {
                        let cell = tree.node(*cell).unwrap();
                        assert_eq!(cell.properties.role, AccessibilityRole::Cell);
                        tree.node(cell.children[0])
                            .unwrap()
                            .properties
                            .label
                            .clone()
                    })
                    .collect()
            })
            .collect()
    }

    fn names(&self, count: usize) -> Vec<String> {
        self.rows()[..count]
            .iter()
            .map(|row| row[0].clone())
            .collect()
    }
}

fn shift() -> KeyModifiers {
    KeyModifiers {
        shift: true,
        ..KeyModifiers::empty()
    }
}

fn control() -> KeyModifiers {
    KeyModifiers {
        control: true,
        ..KeyModifiers::empty()
    }
}

fn set<const N: usize>(keys: [u32; N]) -> BTreeSet<u32> {
    keys.into()
}

#[test]
fn only_visible_rows_are_mounted_and_described() {
    let items = state(files(10_000));
    let mut host = Host::new(table(&items));
    let rows = host.rows();
    assert_eq!(rows[1], ["File 0001", "0 kB", "Text"]);
    assert_eq!(rows[2], ["File 0002", "37 kB", "Text"]);
    assert!(rows.len() < 40);
    let row = &host.nodes(AccessibilityRole::Row)[2];
    assert_eq!(row.properties.position, Some((2, 10_000)));
    assert_eq!(host.nodes(AccessibilityRole::Table).len(), 1);
    // The column without a width takes what the others leave.
    let widths = ["Name", "Size", "Kind"].map(|title| host.header(title).bounds.size.width);
    assert_eq!(widths, [220.0, 100.0, 80.0]);
    host.wheel(0.0, -2_000_000.0);
    assert_eq!(host.rows().last().unwrap()[0], "File 9999");
}

#[test]
fn titles_sort_and_reverse_and_keep_equal_items_in_order() {
    let items = state(files(20));
    let mut host = Host::new(table(&items));
    let unsorted = host.screen.clone();
    let size = |host: &Host| host.header("Size").bounds.center();
    let at = size(&host);
    host.click(at.x, at.y);
    assert_eq!(
        host.header("Size").properties.sorted_descending,
        Some(false)
    );
    let mut expected = items.get();
    expected.sort_by_key(|file| file.size);
    let names = |files: &[File]| files.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    assert_eq!(host.names(8), names(&expected[..8]));

    host.click(at.x, at.y);
    assert_eq!(host.header("Size").properties.sorted_descending, Some(true));
    expected.sort_by_key(|file| core::cmp::Reverse(file.size));
    // Equal ones follow the collection, not the previous order.
    assert!(expected[0].id < expected[1].id);
    assert_eq!(host.names(8), names(&expected[..8]));
    assert!(host.screen != unsorted);

    // New items take their place.
    items.update(|items| {
        items.push(File {
            id: 99,
            name: "Largest".into(),
            size: 5000,
        })
    });
    host.frame();
    assert_eq!(host.names(1), ["Largest"]);

    // A column that cannot be compared does nothing.
    let kind = host.header("Kind");
    assert!(kind.properties.actions.is_empty());
    host.click(kind.bounds.center().x, 10.0);
    assert_eq!(host.header("Size").properties.sorted_descending, Some(true));
    // Neither does a press that ends elsewhere.
    host.press(20.0, 10.0, 1);
    host.release(20.0, 100.0);
    assert_eq!(host.header("Name").properties.sorted_descending, None);
}

#[test]
fn the_order_can_belong_to_the_application() {
    let (items, sort) = (state(files(9)), state(Some(TableSort::descending(0))));
    let mut host = Host::new(table(&items).sort_order(sort.clone()));
    assert_eq!(host.names(1), ["File 0008"]);
    host.click(20.0, 10.0);
    assert_eq!(sort.get(), Some(TableSort::ascending(0)));
    sort.set(None);
    host.frame();
    assert_eq!(host.header("Name").properties.sorted_descending, None);
    // Columns that are not there or not sortable leave the order alone.
    for column in [2, 7] {
        sort.set(Some(TableSort::descending(column)));
        host.frame();
        assert_eq!(host.names(1), ["File 0000"]);
    }
}

#[test]
fn edges_resize_their_column() {
    let items = state(files(50));
    let mut host = Host::new(table(&items));
    let layout =
        |host: &Host| ["Name", "Size", "Kind"].map(|title| host.header(title).bounds.size.width);
    host.press(318.0, 10.0, 1);
    host.mouse(MouseEvent::Moved { x: 278.0, y: 60.0 });
    // The columns before it stay, so the edge follows the pointer.
    assert_eq!(layout(&host), [220.0, 60.0, 80.0]);
    host.mouse(MouseEvent::Moved { x: 0.0, y: 60.0 });
    assert_eq!(
        layout(&host),
        [220.0, 48.0, 80.0],
        "never below the minimum"
    );
    host.release(0.0, 60.0);
    host.mouse(MouseEvent::Moved { x: 200.0, y: 10.0 });
    assert_eq!(layout(&host), [220.0, 48.0, 80.0]);
    // It did not sort.
    assert_eq!(host.header("Size").properties.sorted_descending, None);

    host.press(220.0, 10.0, 1);
    host.mouse(MouseEvent::Moved { x: 180.0, y: 10.0 });
    host.mouse(MouseEvent::Moved { x: 220.0, y: 10.0 });
    host.release(220.0, 10.0);

    // Wider than the window, the rows scroll and the titles go along.
    host.press(220.0, 10.0, 1);
    host.mouse(MouseEvent::Moved { x: 390.0, y: 10.0 });
    host.mouse(MouseEvent::Moved { x: 572.0, y: 10.0 });
    host.release(572.0, 10.0);
    assert_eq!(layout(&host), [572.0, 48.0, 80.0]);
    host.wheel(-10_000.0, 0.0);
    assert_eq!(host.header("Kind").bounds.right(), WIDTH as f32);
    let cell = host.nodes(AccessibilityRole::Cell)[2].clone();
    assert_eq!(cell.properties.position, Some((2, 3)));
    assert!(
        host.header("Kind")
            .bounds
            .contains(Point::new(cell.bounds.center().x, 10.0))
    );
    // Other changes keep the width.
    items.set(files(5));
    host.frame();
    assert_eq!(layout(&host), [572.0, 48.0, 80.0]);
    // A double click returns to the first width.
    let edge = host.header("Name").bounds.right();
    host.press(edge, 10.0, 2);
    host.release(edge, 10.0);
    assert_eq!(layout(&host), [272.0, 48.0, 80.0]);
    assert_eq!(host.header("Name").bounds.left(), 0.0);
}

#[test]
fn a_selected_item_stays_selected_wherever_it_goes() {
    let (items, selected) = (state(files(100)), state(None));
    let mut host = Host::new(table(&items).selection(selected.clone()));
    let before = host.screen.clone();
    host.click_row(3);
    assert_eq!(selected.get(), Some(3));
    let chosen = |host: &Host| -> Vec<usize> {
        host.nodes(AccessibilityRole::Row)
            .iter()
            .filter(|row| row.properties.selected == Some(true))
            .map(|row| row.properties.position.unwrap().0)
            .collect()
    };
    assert_eq!(chosen(&host), [3]);
    let changed: BTreeSet<usize> = (0..before.len())
        .filter(|i| before[*i] != host.screen[*i])
        .map(|i| i / WIDTH)
        .collect();
    // Apart from the focus ring at the sides, only that row looks different.
    let inside = |y: usize| (before[y * WIDTH + 200], host.screen[y * WIDTH + 200]);
    assert!(changed.iter().any(|y| inside(*y).0 != inside(*y).1));
    for y in 30..226 {
        let in_row = (28 + 3 * 28..28 + 4 * 28).contains(&y);
        assert!(in_row || inside(y).0 == inside(y).1, "row {y}");
    }

    items.update(|items| items.rotate_right(4));
    host.frame();
    assert_eq!(chosen(&host), [7]);
    assert_eq!(selected.get(), Some(3));
    selected.set(Some(0));
    host.frame();
    assert_eq!(chosen(&host), [4]);
    host.modifiers = control();
    host.click_row(4);
    assert_eq!(selected.get(), None);
}

#[test]
fn several_rows_are_selected_with_modifier_keys() {
    let (items, selected) = (state(files(100)), state(BTreeSet::new()));
    let mut host = Host::new(table(&items).multiple_selection(selected.clone()));
    host.click_row(1);
    host.modifiers = shift();
    host.click_row(4);
    assert_eq!(selected.get(), set([1, 2, 3, 4]));
    host.click_row(0);
    assert_eq!(selected.get(), set([0, 1]), "from the same row as before");
    host.modifiers = control();
    host.click_row(5);
    host.click_row(1);
    assert_eq!(selected.get(), set([0, 5]));
    host.modifiers = KeyModifiers::empty();
    host.click_row(2);
    assert_eq!(selected.get(), set([2]));

    host.modifiers = shift();
    assert!(host.key(KeyCode::Down));
    assert!(host.key(KeyCode::Down));
    assert_eq!(selected.get(), set([2, 3, 4]));
    assert!(host.key(KeyCode::Up));
    assert_eq!(selected.get(), set([2, 3]));
    host.modifiers = control();
    assert!(host.key(KeyCode::Char('a')));
    assert_eq!(selected.get().len(), 100);
}

#[test]
fn arrow_keys_move_the_selection_into_view_and_enter_opens_it() {
    let (items, selected) = (state(files(100)), state(None));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let log = opened.clone();
    let mut host = Host::new(
        table(&items)
            .selection(selected.clone())
            .on_activate(move |id| log.borrow_mut().push(*id)),
    );
    host.key(KeyCode::Tab);
    assert!(host.key(KeyCode::Down));
    assert_eq!(selected.get(), Some(0));
    for _ in 0..30 {
        host.key(KeyCode::Down);
    }
    assert_eq!(selected.get(), Some(30));
    let row = host
        .nodes(AccessibilityRole::Row)
        .into_iter()
        .find(|row| row.properties.selected == Some(true))
        .unwrap();
    assert!(row.bounds.top() >= 28.0 && row.bounds.bottom() <= HEIGHT as f32);
    assert!(host.key(KeyCode::Enter));
    assert_eq!(*opened.borrow(), [30]);

    selected.set(Some(12));
    assert!(
        host.key(KeyCode::Up),
        "it goes on from a selection set elsewhere"
    );
    assert_eq!(selected.get(), Some(11));
    assert!(host.key(KeyCode::Home));
    assert_eq!(selected.get(), Some(11), "paging scrolls");
    host.press(20.0, 28.0 + 14.0, 1);
    host.release(20.0, 28.0 + 14.0);
    host.press(20.0, 28.0 + 14.0, 2);
    host.release(20.0, 28.0 + 14.0);
    assert_eq!(*opened.borrow(), [30, 0]);
    // Below the last row there is nothing to select.
    items.set(files(2));
    host.frame();
    host.click(20.0, 200.0);
    assert_eq!(selected.get(), None);
}

#[test]
fn cells_hold_controls_and_assistive_technology_operates_the_table() {
    let (items, selected) = (state(files(3)), state(None));
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let log = pressed.clone();
    let mut columns = columns().to_vec();
    columns.push(TableColumn::new("Action", move |file: &File| {
        let (id, log) = (file.id, log.clone());
        Button::new(alloc::format!("Open {id}")).on_click(move || log.borrow_mut().push(id))
    }));
    let table = Table::new(items, |file: &File| file.id, columns).selection(selected.clone());
    let mut host = Host::new(table);
    let button = host
        .nodes(AccessibilityRole::Button)
        .into_iter()
        .find(|node| node.properties.label == "Open 1")
        .unwrap();
    let center = button.bounds.center();
    host.click(center.x, center.y);
    assert_eq!(*pressed.borrow(), [1]);
    assert_eq!(selected.get(), None, "the button used the click");

    let mut perform = |host: &mut Host, target| {
        let action = AccessibilityAction::Activate;
        let request = AccessibilityActionRequest { target, action };
        assert!(host.pipeline.perform_accessibility_action(&request));
        host.frame();
    };
    let row = host.nodes(AccessibilityRole::Row)[2].id;
    perform(&mut host, row);
    assert_eq!(selected.get(), Some(2));
    let name = host.header("Name").id;
    perform(&mut host, name);
    perform(&mut host, name);
    assert_eq!(host.names(1), ["File 0002"]);
}

#[test]
fn a_table_described_anew_keeps_what_people_changed() {
    let items = state(files(50));
    let window = |height: f32| {
        Window::new("Test", table(&items).row_height(height))
            .decorated(false)
            .size(Size::new(WIDTH as f32, HEIGHT as f32))
    };
    let mut host = Host::new(table(&items).row_height(28.0));
    host.click(20.0, 10.0);
    host.click(20.0, 10.0);
    host.press(220.0, 10.0, 1);
    host.mouse(MouseEvent::Moved { x: 200.0, y: 10.0 });
    host.release(200.0, 10.0);
    host.wheel(0.0, -280.0);
    let top = host.nodes(AccessibilityRole::Row)[0].bounds.top();
    host.pipeline
        .element_tree_mut()
        .root_mut()
        .unwrap()
        .update(&window(28.0));
    assert!(host.snapshot().is_none(), "nothing is painted again");
    host.frame();
    assert_eq!(host.header("Name").properties.sorted_descending, Some(true));
    assert_eq!(host.header("Name").bounds.size.width, 200.0);
    assert_eq!(host.nodes(AccessibilityRole::Row)[0].bounds.top(), top);
    // Two from one description do not share anything.
    let both = table(&items).row_height(20.0);
    let mut host = Host::new(crate::views::VStack::new((
        both.clone().frame(400.0, 100.0),
        both.frame(400.0, 100.0),
    )));
    host.click(20.0, 10.0);
    let sorted: Vec<_> = host
        .nodes(AccessibilityRole::ColumnHeader)
        .iter()
        .map(|node| node.properties.sorted_descending.is_some())
        .collect();
    assert_eq!(sorted, [true, false, false, false, false, false]);
}

#[test]
fn hovering_a_title_or_selecting_a_row_repaints_nothing_else() {
    let (items, selected) = (state(files(100)), state(None));
    let mut host = Host::new(table(&items).selection(selected.clone()));
    host.click_row(0);
    let moved = |x, y| Event::Mouse(MouseEvent::Moved { x, y });
    let rows = host.painted(|host| {
        host.pipeline.handle_event(&moved(40.0, 10.0));
    });
    assert!(
        rows.contains(&10) && rows.iter().all(|y| *y < 30),
        "{rows:?}"
    );
    host.frame();
    let rows = host.painted(|host| {
        host.pipeline
            .handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 40.0,
                y: 28.0 + 3.0 * 28.0 + 10.0,
                click_count: 1,
            }));
    });
    assert_eq!(selected.get(), Some(3));
    // The one that was selected, and the one that is.
    assert!(rows.contains(&40) && rows.contains(&120), "{rows:?}");
    assert!(!rows.contains(&70) && !rows.contains(&160), "{rows:?}");
    host.frame();
}

#[test]
fn a_menu_and_a_press_keep_several_rows_and_escape_ends_them() {
    use crate::views::{Menu, MenuItemContent};
    let (items, selected) = (state(files(100)), state(BTreeSet::new()));
    let selecting = state(false);
    let menu = Menu::new(vec![MenuItemContent::new("Delete")]);
    let mut host = Host::new(
        table(&items)
            .multiple_selection(selected.clone())
            .selecting(selecting.clone())
            .context_menu(menu),
    );
    let right = |host: &mut Host, row: i32| {
        host.mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Right,
            x: 20.0,
            y: (28 + row * 28 + 14) as f32,
            click_count: 1,
        });
        host.frame();
        host.key(KeyCode::Escape);
    };
    host.click_row(1);
    host.modifiers = shift();
    host.click_row(3);
    host.modifiers = KeyModifiers::empty();
    right(&mut host, 2);
    assert_eq!(selected.get(), set([1, 2, 3]));
    host.press(20.0, 28.0 + 2.0 * 28.0 + 14.0, 1);
    assert_eq!(selected.get(), set([1, 2, 3]), "they could be dragged");
    host.release(20.0, 28.0 + 2.0 * 28.0 + 14.0);
    assert_eq!(selected.get(), set([2]));
    right(&mut host, 5);
    assert_eq!(selected.get(), set([5]));
    selecting.set(true);
    host.click_row(2);
    host.click_row(4);
    host.click_row(5);
    assert_eq!(selected.get(), set([2, 4]));
    assert!(host.key(KeyCode::Escape));
    assert_eq!(selected.get(), set([]));
    assert!(!host.key(KeyCode::Escape));
}

#[test]
fn a_disabled_table_selects_nothing() {
    use crate::views::{Menu, MenuItemContent};
    let (items, selected) = (state(files(10)), state(Some(3)));
    let menu = Menu::new(vec![MenuItemContent::new("Delete")]);
    let table = table(&items)
        .selection(selected.clone())
        .on_activate(|_| panic!("it was opened"));
    let mut host = Host::new(table.disabled(true).context_menu(menu));
    host.click_row(1);
    host.press(20.0, 28.0 + 28.0 + 14.0, 2);
    host.mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Right,
        x: 20.0,
        y: 28.0 + 28.0 + 14.0,
        click_count: 1,
    });
    host.frame();
    assert_eq!(selected.get(), Some(3));
}
