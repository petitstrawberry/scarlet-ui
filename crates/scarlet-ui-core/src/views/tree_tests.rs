use super::*;
use crate::accessibility::AccessibilityNode;
use crate::color::Color;
use crate::testing::layout_probe::LayoutProbe;
use crate::views::list_host::{CONTROL, Host, PLAIN, SHIFT, state};
use crate::views::{Menu, MenuItemContent, Rectangle};

fn keys<const N: usize>(keys: [u32; N]) -> BTreeSet<u32> {
    keys.into()
}

/// Items 1 to 9 contain 10 to 99 and so on, up to 9999.
fn inside(item: &u32) -> Vec<u32> {
    let first = item * 10;
    (first..first + 10).filter(|item| *item < 10_000).collect()
}

fn tree(expanded: &State<BTreeSet<u32>>) -> TreeView<u32, u32> {
    TreeView::new(
        state((1..10).collect::<Vec<u32>>()),
        |item| *item,
        expanded.clone(),
        inside,
        |item| {
            Rectangle::new()
                .fill(Color::BLUE)
                .frame(10.0, 10.0)
                .accessibility_label(item.to_string())
        },
    )
}

fn rows(host: &Host) -> Vec<AccessibilityNode> {
    host.nodes(AccessibilityRole::TreeItem)
}

/// The names of the mounted rows, with a level each.
fn names(host: &Host) -> Vec<(usize, u32)> {
    let tree = host.pipeline.accessibility_tree();
    let name = |row: &AccessibilityNode| {
        let content = tree.node(row.children[0]).unwrap();
        content.properties.label.parse().unwrap()
    };
    (rows(host).iter())
        .map(|row| (row.properties.level, name(row)))
        .collect()
}

fn row(index: i32) -> (i32, i32) {
    (150, index * 28 + 14)
}

fn arrow(depth: i32, index: i32) -> (i32, i32) {
    (8 + depth * 16 + 8, index * 28 + 14)
}

#[test]
fn arrows_show_and_hide_what_is_inside() {
    let expanded = state(keys([]));
    let mut host = Host::new(tree(&expanded));
    assert_eq!(names(&host).len(), 9);
    host.click(arrow(0, 1), PLAIN);
    assert_eq!(expanded.get(), keys([2]));
    assert_eq!(names(&host)[..4], [(1, 1), (1, 2), (2, 20), (2, 21)]);
    host.click(arrow(1, 3), PLAIN);
    assert_eq!(expanded.get(), keys([2, 21]));
    assert_eq!(names(&host)[3..6], [(2, 21), (3, 210), (3, 211)]);
    assert_eq!(rows(&host)[3].properties.expanded, Some(true));
    assert_eq!(rows(&host)[4].properties.expanded, Some(false));
    // The arrow is only on the item it belongs to.
    host.click(arrow(0, 3), PLAIN);
    assert_eq!(expanded.get(), keys([2, 21]));
    host.click(arrow(0, 1), PLAIN);
    assert_eq!(names(&host)[..3], [(1, 1), (1, 2), (1, 3)]);
    // It is as it was once it is shown again.
    host.click(arrow(0, 1), PLAIN);
    assert_eq!(names(&host)[3..6], [(2, 21), (3, 210), (3, 211)]);
}

#[test]
fn the_application_expands_and_changes_the_items() {
    let (items, expanded) = (state(vec![1_u32, 2, 3]), state(keys([2, 20])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let ask = asked.clone();
    let tree = TreeView::new(
        items.clone(),
        |item| *item,
        expanded.clone(),
        move |item| {
            ask.borrow_mut().push(*item);
            inside(item)
        },
        |item| Rectangle::new().accessibility_label(item.to_string()),
    )
    .expandable(|item| *item < 1000);
    let mut host = Host::new(tree);
    assert_eq!(names(&host)[1..4], [(1, 2), (2, 20), (3, 200)]);
    assert_eq!(*asked.borrow(), [2, 20], "nothing else is looked at");
    asked.borrow_mut().clear();
    expanded.set(keys([1, 2, 200, 99]));
    host.frame();
    assert_eq!(*asked.borrow(), [1], "200 is not visible");
    assert_eq!(names(&host)[..3], [(1, 1), (2, 10), (2, 11)]);
    assert_eq!(names(&host)[11..14], [(1, 2), (2, 20), (2, 21)]);
    items.set(vec![3, 2]);
    host.frame();
    assert_eq!(names(&host)[..3], [(1, 3), (1, 2), (2, 20)]);
    items.set(vec![]);
    host.frame();
    assert!(names(&host).is_empty());
}

#[test]
fn keys_walk_through_the_tree() {
    let (expanded, selected) = (state(keys([])), state(None));
    let mut host = Host::new(tree(&expanded).selection(selected.clone()));
    host.click(row(1), PLAIN);
    assert_eq!(selected.get(), Some(2));
    host.key(KeyCode::Right, PLAIN);
    assert_eq!((expanded.get(), selected.get()), (keys([2]), Some(2)));
    host.key(KeyCode::Right, PLAIN);
    assert_eq!(selected.get(), Some(20));
    host.key(KeyCode::Down, PLAIN);
    host.key(KeyCode::Down, PLAIN);
    assert_eq!(selected.get(), Some(22));
    host.key(KeyCode::Left, PLAIN);
    assert_eq!(selected.get(), Some(2));
    host.key(KeyCode::Left, PLAIN);
    assert_eq!((expanded.get(), selected.get()), (keys([]), Some(2)));
    host.key(KeyCode::Left, PLAIN);
    assert_eq!(selected.get(), Some(2), "there is nothing around it");
    host.key(KeyCode::Enter, PLAIN);
    assert_eq!(expanded.get(), keys([2]));
    host.key(KeyCode::End, PLAIN);
    assert_eq!(selected.get(), Some(9));
    assert!(rows(&host).last().unwrap().bounds.bottom() <= 300.5);
    host.key(KeyCode::Home, PLAIN);
    host.key(KeyCode::PageDown, PLAIN);
    assert_eq!(selected.get(), Some(28), "ten rows are visible");
    // What is selected cannot be left where nobody sees it.
    host.key(KeyCode::Home, PLAIN);
    host.key(KeyCode::Down, PLAIN);
    host.key(KeyCode::Down, PLAIN);
    host.click(arrow(0, 1), PLAIN);
    assert_eq!((expanded.get(), selected.get()), (keys([]), Some(2)));
    assert!(!host.key(KeyCode::Tab, CONTROL));
}

#[test]
fn several_are_selected_and_hidden_ones_are_not() {
    let (expanded, selected) = (state(keys([2])), state(keys([])));
    let menu = Menu::new(vec![MenuItemContent::new("Delete")]);
    let tree = tree(&expanded).multiple_selection(selected.clone());
    let mut host = Host::new(tree.context_menu(menu));
    host.click(row(0), PLAIN);
    host.click(row(3), SHIFT);
    assert_eq!(selected.get(), keys([1, 2, 20, 21]));
    host.click(row(3), CONTROL);
    host.click(row(4), CONTROL);
    host.click(row(1), CONTROL);
    assert_eq!(selected.get(), keys([1, 20, 22]));
    host.click(arrow(0, 1), PLAIN);
    assert_eq!(selected.get(), keys([1, 2]));
    host.key(KeyCode::Down, SHIFT);
    assert_eq!(selected.get(), keys([2, 3]));
    host.mouse(MouseButton::Right, true, row(1), 1);
    assert_eq!(selected.get(), keys([2, 3]));
    host.key(KeyCode::Escape, PLAIN);
    host.mouse(MouseButton::Right, true, row(5), 1);
    assert_eq!(selected.get(), keys([6]));
}

#[test]
fn taps_and_assistive_technology_expand() {
    let (expanded, selected) = (state(keys([])), state(None));
    let mut host = Host::new(tree(&expanded).selection(selected.clone()));
    // A finger reaches the arrow from 22 points away.
    host.tap((36, 14));
    assert_eq!((expanded.get(), selected.get()), (keys([1]), None));
    host.tap((40, 14));
    assert_eq!((expanded.get(), selected.get()), (keys([1]), Some(1)));
    let second = rows(&host)[1].clone();
    assert!(host.act(&second, AccessibilityAction::Expand));
    assert_eq!(expanded.get(), keys([1, 10]));
    let third = rows(&host)[2].clone();
    assert_eq!(third.properties.level, 3);
    assert!(host.act(&third, AccessibilityAction::Activate));
    assert_eq!(selected.get(), Some(100));
    let first = rows(&host)[0].clone();
    assert!(host.act(&first, AccessibilityAction::Collapse));
    assert_eq!(expanded.get(), keys([10]));
    assert_eq!(selected.get(), Some(1));
}

#[test]
fn the_arrow_turns_and_then_rests() {
    let expanded = state(keys([]));
    let mut host = Host::new(tree(&expanded));
    assert!(!host.pipeline.has_visual_animation());
    host.click(arrow(0, 1), PLAIN);
    assert!(host.pipeline.has_visual_animation());
    (host.pipeline).advance_animations(Duration::from_millis(400));
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn without_a_selection_of_the_application_it_has_its_own() {
    let expanded = state(keys([]));
    let opened = state(Vec::new());
    let open = opened.clone();
    let open = move |item: &u32| open.update(|opened| opened.push(*item));
    let mut host = Host::new(tree(&expanded).on_activate(open));
    host.click(row(2), PLAIN);
    host.key(KeyCode::Up, PLAIN);
    host.key(KeyCode::Enter, PLAIN);
    host.mouse(MouseButton::Left, true, row(4), 2);
    assert_eq!(opened.get(), [2, 5]);
    assert_eq!(expanded.get(), keys([]));
}

#[test]
fn a_disabled_tree_ignores_clicks() {
    let expanded = state(keys([]));
    let mut host = Host::new(tree(&expanded).disabled(true));
    host.click(arrow(0, 1), PLAIN);
    host.tap(arrow(0, 1));
    let second = rows(&host)[1].clone();
    assert!(!host.act(&second, AccessibilityAction::Expand));
    assert_eq!(expanded.get(), keys([]));
}

#[test]
fn a_hundred_thousand_visible_items_cost_what_a_screen_of_them_does() {
    let built = Rc::new(Cell::new(0));
    let (layouts, count) = (Rc::new(Cell::new(0)), built.clone());
    let probe = LayoutProbe(layouts.clone());
    let expanded = state((0..1000).collect::<BTreeSet<u32>>());
    let tree = TreeView::new(
        state((0..1000).collect::<Vec<u32>>()),
        |item| *item,
        expanded.clone(),
        |item| match item {
            0..1000 => (0..100).map(|index| (item + 1) * 1000 + index).collect(),
            _ => Vec::new(),
        },
        move |_| {
            count.set(count.get() + 1);
            probe.clone()
        },
    );
    let mut host = Host::new(tree);
    let root = &rows(&host)[0];
    assert_eq!(root.properties.level, 1);
    assert!(built.get() < 50, "{} rows were built", built.get());
    let at_start = built.replace(0);
    let laid_out = layouts.get();
    host.frame();
    assert_eq!((built.get(), layouts.get()), (0, laid_out), "idle");
    host.click(row(3), PLAIN);
    host.key(KeyCode::Down, PLAIN);
    assert_eq!(built.get(), 0, "a selection builds nothing");
    host.key(KeyCode::End, PLAIN);
    assert!(built.replace(0) <= at_start + 10);
    host.key(KeyCode::Home, PLAIN);
    built.set(0);
    host.key(KeyCode::Left, PLAIN);
    assert_eq!(expanded.get().len(), 999);
    assert!(built.get() <= at_start + 10, "{} for one", built.get());
}

#[test]
fn a_very_deep_tree_scrolls_sideways() {
    // Each item contains one other.
    let expanded = state((0..50_000).collect::<BTreeSet<u32>>());
    let tree = TreeView::new(
        state(vec![0_u32]),
        |item| *item,
        expanded,
        |item| vec![item + 1],
        |item| Rectangle::new().accessibility_label(item.to_string()),
    );
    let host = Host::new(tree);
    assert_eq!(names(&host)[2], (3, 2));
    assert!(rows(&host)[0].bounds.size.width > 50_000.0 * INDENT);
}

#[test]
fn describing_it_again_the_same_changes_nothing() {
    use crate::element::ComponentElement;
    #[derive(Clone)]
    struct Page(State<u32>, State<BTreeSet<u32>>);
    impl View for Page {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |page| {
                page.0.get();
                Box::new(tree(&page.1))
            }))
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.0]
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let (other, expanded) = (state(0), state(keys([2, 21])));
    let mut host = Host::new(Page(other.clone(), expanded.clone()));
    let before = rows(&host);
    other.set(1);
    host.pipeline.render_for_present().unwrap();
    assert!(host.pipeline.pipeline_owner().last_paint_ids().is_empty());
    assert_eq!(rows(&host).len(), before.len());
    expanded.set(keys([2]));
    host.frame();
    assert_eq!(names(&host)[3..5], [(2, 21), (2, 22)]);
}

#[test]
fn rows_grow_when_people_begin_to_use_their_fingers() {
    use crate::input_environment::{
        InputEnvironment, install_input_environment, install_test_input_environment,
    };
    let _guard = install_test_input_environment(InputEnvironment::desktop());
    let (expanded, selected) = (state(keys([])), state(None));
    let mut host = Host::new(tree(&expanded).selection(selected.clone()));
    assert_eq!(rows(&host)[3].bounds.size.height, ROW_HEIGHT);
    let tablet = InputEnvironment::new(1, Some(true), None, true, false, false, false);
    install_input_environment(tablet);
    host.pipeline.invalidate_input_environment();
    host.frame();
    let bounds = rows(&host)[3].bounds;
    assert_eq!(bounds.size.height, TOUCH_TARGET);
    host.tap((150, bounds.center().y as i32));
    assert_eq!(selected.get(), Some(4));
}

#[test]
fn an_item_inside_of_itself_is_not_expanded_there() {
    // 1 contains 2, which contains 3 and 1 again.
    let inside = |item: &u32| match item {
        1 => vec![2],
        2 => vec![3, 1],
        _ => vec![],
    };
    let expanded = state(keys([1, 2]));
    let tree = TreeView::new(
        state(vec![1, 4]),
        |item| *item,
        expanded.clone(),
        inside,
        |item| Rectangle::new().accessibility_label(item.to_string()),
    );
    let mut host = Host::new(tree);
    let all = [(1, 1), (2, 2), (3, 3), (3, 1), (1, 4)];
    assert_eq!(names(&host), all);
    // Asking for it does nothing, and the rest goes on as usual.
    host.click(arrow(2, 3), PLAIN);
    assert_eq!(names(&host), all);
    expanded.set(keys([2]));
    host.frame();
    assert_eq!(names(&host), [(1, 1), (1, 4)]);
    host.click(arrow(0, 0), PLAIN);
    assert_eq!(names(&host), all, "when it is expanded later, too");
    host.click(arrow(1, 1), PLAIN);
    assert_eq!(names(&host), [(1, 1), (2, 2), (1, 4)]);
    host.click(arrow(1, 1), PLAIN);
    assert_eq!(names(&host), all);
}

#[test]
fn a_selected_row_stands_out_from_what_it_is_on() {
    use crate::color::{AdaptiveColor, ColorScheme, SystemColor};
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let _scope = crate::environment::Values::default()
            .with_color_scheme(scheme)
            .enter();
        let palette = ColorPalette::current();
        for ground in [palette.background(), Color::rgb(40, 40, 40), Color::WHITE] {
            let items = tree(&state(keys([]))).selection(state(Some(2)));
            let mut host = Host::new(items.background(AdaptiveColor::from(ground)));
            host.pipeline.request_redraw();
            let (buffer, _) = host.pipeline.render_with_damage().unwrap();
            let shown = buffer.get_pixel(250, 28 + 14).unwrap();
            // As a row of a list that an application marks with the same color.
            let marked = AdaptiveColor::from(SystemColor::Primary.with_opacity(0.16))
                .resolve(&palette)
                .blend_over(ground)
                .to_bgra();
            for shift in [0, 8, 16] {
                let part = |color: u32| (color >> shift & 0xff) as i32;
                assert!(
                    (part(shown) - part(marked)).abs() <= 7,
                    "{shown:x} {marked:x}"
                );
            }
        }
    }
}

#[test]
fn a_deleted_tree_row_finishes_its_exit_transition() {
    use crate::views::Text;
    fn leaving(element: &dyn Element) -> bool {
        element.is_leaving()
            || element
                .children()
                .iter()
                .any(|child| leaving(child.as_ref()))
    }
    fn root<'a>(host: &'a Host) -> &'a dyn Element {
        host.pipeline.element_tree().root().unwrap()
    }
    let items = state(vec![1_u32, 2, 3, 4]);
    let expanded = state(keys([]));
    let tree = TreeView::new(
        items.clone(),
        |item| *item,
        expanded,
        |_| Vec::new(),
        |item| Text::new(item.to_string()),
    );
    let mut host = Host::new(tree);
    assert!(!leaving(root(&host)));
    crate::with_animation(crate::animation::Animation::linear(core::time::Duration::from_millis(100)), || {
        items.update(|items| {
            items.remove(1);
        });
    });
    host.frame();
    assert!(leaving(root(&host)), "the row is leaving, not gone");
    // Reading accessibility mid-exit must not panic or invent items.
    assert_eq!(names(&host), [(1, 1), (1, 3), (1, 4)]);
    host.pipeline
        .advance_animations(core::time::Duration::from_millis(50));
    host.frame();
    assert!(leaving(root(&host)), "still leaving halfway");
    host.pipeline
        .advance_animations(core::time::Duration::from_millis(100));
    host.frame();
    assert!(!leaving(root(&host)), "gone after its exit");
    assert_eq!(names(&host), [(1, 1), (1, 3), (1, 4)]);
}

#[test]
fn a_rebuilt_tree_keeps_its_scroll_position() {
    use crate::event::{Event, MouseEvent, ScrollSource, WheelPhase};
    use crate::state::Listenable;
    use crate::views::Text;
    #[derive(Clone)]
    struct Parent {
        tick: State<u32>,
        build: Rc<dyn Fn() -> Box<dyn View>>,
    }
    impl View for Parent {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                |view: &Parent| (view.build)(),
            ))
        }
        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.tick]
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }
    fn placed(host: &Host) -> Vec<(String, f32)> {
        let tree = host.pipeline.accessibility_tree();
        let name = |row: &AccessibilityNode| {
            let content = tree.node(row.children[0]).unwrap();
            content.properties.label.clone()
        };
        (rows(host).iter())
            .map(|row| (name(row), row.bounds.top()))
            .collect()
    }
    let items = state((1..=500_u32).collect::<Vec<_>>());
    let tick = state(0_u32);
    let it = items.clone();
    let mut host = Host::new(Parent {
        tick: tick.clone(),
        build: Rc::new(move || {
            Box::new(TreeView::new(
                it.clone(),
                |item| *item,
                state(keys([])),
                |_| Vec::new(),
                |item| Text::new(item.to_string()),
            ))
        }),
    });
    host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
        x: 150.0,
        y: 150.0,
        delta_x: 0.0,
        delta_y: -3000.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    }));
    host.frame();
    let before = placed(&host);
    assert!(!before.is_empty() && before[0].0 != "1", "scrolled: {before:?}");
    tick.set(1);
    host.frame();
    assert_eq!(placed(&host), before, "a rebuild must not move the tree");
}
