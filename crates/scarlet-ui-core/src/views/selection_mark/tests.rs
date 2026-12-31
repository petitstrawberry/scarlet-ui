use crate::accessibility::{AccessibilityAction, AccessibilityRole};
use crate::element::ElementRenderObject;
use crate::event::{
    Event, KeyCode, MouseButton, MouseEvent, TouchChange, TouchFrame, TouchPhase, TouchPhase::*,
};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::renderer::{PaintCommand, PaintContext};
use crate::state::{Listenable, State};
use crate::view::{View, ViewExt};
use crate::views::controls::tests::{Host, state};
use crate::views::rebuilt::Rebuilt;
use crate::views::{FlowStack, HStack, MarkRenderObject, ScrollView, Spacer, Text, VStack};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// A view of a known size, with a letter.
fn cell(width: f32, height: f32) -> impl View + Clone + use<> {
    Text::new("m").frame(width, height)
}

fn row(selected: &State<i32>) -> impl View + Clone + use<> {
    HStack::new((
        cell(40.0, 24.0).selection_item(1),
        cell(60.0, 34.0).selection_item(2),
        cell(100.0, 44.0).selection_item(3),
    ))
    .spacing(6.0)
    .selection_mark(selected.clone())
}

fn column(selected: &State<i32>) -> impl View + Clone + use<> {
    let rows = [1, 2, 3].map(|value| cell(160.0, 30.0).selection_item(value));
    VStack::new(rows.to_vec())
        .spacing(4.0)
        .selection_mark(selected.clone())
}

fn button(host: &Host, index: usize) -> crate::accessibility::AccessibilityNode {
    let tree = host.pipeline.accessibility_tree();
    let is_choice = |role| {
        matches!(
            role,
            AccessibilityRole::RadioButton | AccessibilityRole::Tab
        )
    };
    (tree.nodes.iter())
        .filter(|node| is_choice(node.properties.role))
        .nth(index)
        .unwrap_or_else(|| panic!("no item {index} in {tree:#?}"))
        .clone()
}

fn middle(host: &Host, index: usize) -> Point {
    button(host, index).bounds.center()
}

fn finger(host: &mut Host, phase: TouchPhase, at: Point) {
    finger_by(host, 5, phase, at);
}

fn finger_by(host: &mut Host, id: u64, phase: TouchPhase, at: Point) {
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let time_ns = serial * 16_000_000;
    let change = TouchChange {
        seat_id: 1,
        serial: serial as _,
        time_ns,
        id,
        phase,
        x: at.x,
        y: at.y,
        pressure: None,
        touch_major: None,
    };
    let frame = TouchFrame {
        seat_id: 1,
        serial: serial as _,
        time_ns,
        changes: alloc::vec![change],
    };
    host.pipeline.handle_event(&Event::TouchFrame(frame));
    host.frame();
}

fn move_to(host: &mut Host, at: Point) {
    host.mouse(MouseEvent::Moved { x: at.x, y: at.y });
}

fn settle(host: &mut Host) {
    for _ in 0..120 {
        if !host.pipeline.has_visual_animation() {
            return;
        }
        host.tick(16);
    }
    panic!("still moving");
}

fn mark(host: &Host) -> &MarkRenderObject {
    fn find(element: &dyn crate::element::Element) -> Option<&MarkRenderObject> {
        let object = element.render_object();
        let mark = object.and_then(|object| object.as_any().downcast_ref());
        mark.or_else(|| (element.children().iter()).find_map(|child| find(child.as_ref())))
    }
    find(host.pipeline.element_tree().root().unwrap()).unwrap()
}

/// What the mark draws below and above its content, and where the largest
/// filled rectangle is.
fn drawn(host: &Host) -> (Vec<PaintCommand>, Vec<PaintCommand>) {
    use crate::element::ElementRenderObject;
    let mark = mark(host);
    let (mut below, mut above) = (PaintContext::new(), PaintContext::new());
    mark.paint(&mut below, Point::ZERO);
    mark.paint_overlay(&mut above, Point::ZERO);
    let is_lens =
        |command: &PaintCommand| matches!(command, PaintCommand::BackdropFilterRoundedRect { .. });
    assert_eq!(mark.reads_backdrop(), above.commands().iter().any(is_lens));
    assert!(!below.commands().iter().any(is_lens));
    (below.commands().to_vec(), above.commands().to_vec())
}

fn face(host: &Host) -> Option<Rect> {
    drawn(host).0.iter().find_map(|command| match command {
        PaintCommand::FillRoundedRect { rect, .. } => Some(*rect),
        _ => None,
    })
}

#[test]
fn a_resting_mark_is_one_rectangle_in_the_first_frame() {
    let selected = state(2);
    let mut host = Host::new(row(&selected));
    let (below, above) = drawn(&host);
    assert_eq!((below.len(), above.len()), (1, 0));
    assert_eq!(face(&host).unwrap().size, Size::new(60.0, 34.0));
    assert!(!host.pipeline.has_visual_animation());
    assert!(!host.tick(16));

    let nothing = Host::new(row(&state(9)));
    assert_eq!(drawn(&nothing), (Vec::new(), Vec::new()));
    assert!(nothing.screen != host.screen);
}

#[test]
fn a_click_chooses_once_and_the_mark_arrives() {
    let (selected, calls) = (state(1), Arc::new(AtomicUsize::new(0)));
    let mut host = Host::new(row(&selected));
    let log = calls.clone();
    let _kept = selected.subscribe_any(Arc::new(move || {
        log.fetch_add(1, Ordering::Relaxed);
    }));
    let three = middle(&host, 2);
    move_to(&mut host, three);
    let rest = host.screen.clone();
    host.press_at(three);
    assert!(host.screen != rest, "it is seen in the first frame");
    settle(&mut host);
    assert_eq!(selected.get(), 1);
    assert!(!drawn(&host).1.is_empty(), "a lens");
    assert!(face(&host).unwrap().size.width > 100.0);
    host.release_at(three);
    settle(&mut host);
    assert_eq!((selected.get(), calls.load(Ordering::Relaxed)), (3, 1));
    host.click_at(three);
    assert_eq!(calls.load(Ordering::Relaxed), 1, "it is chosen already");
    settle(&mut host);
    assert!(host.screen == Host::new(row(&selected)).screen);
}

#[test]
fn the_mark_is_moved_beside_the_items_and_chosen_where_it_is_let_go() {
    for by_touch in [false, true] {
        for is_column in [false, true] {
            let selected = state(1);
            let mut host = if is_column {
                Host::new(column(&selected))
            } else {
                Host::new(row(&selected))
            };
            let go = |host: &mut Host, phase, at: Point| match (by_touch, phase) {
                (true, _) => finger(host, phase, at),
                (_, Down) => host.press_at(at),
                (_, Move) => move_to(host, at),
                _ => host.release_at(at),
            };
            let (one, two) = (middle(&host, 0), middle(&host, 1));
            go(&mut host, Down, one);
            for step in 1..=10 {
                let share = step as f32 / 10.0;
                let x = one.x + (two.x - one.x) * share;
                let y = one.y + (two.y - one.y) * share;
                go(&mut host, Move, Point::new(x, y));
                host.tick(16);
            }
            let beside = if is_column {
                Point::new(two.x + 170.0, two.y)
            } else {
                Point::new(two.x, two.y + 170.0)
            };
            go(&mut host, Move, beside);
            settle(&mut host);
            let name = (by_touch, is_column);
            assert!(!drawn(&host).1.is_empty(), "{name:?}: still held");
            assert_eq!(selected.get(), 1, "{name:?}");
            go(&mut host, Up, beside);
            assert_eq!(selected.get(), 2, "{name:?}");
            settle(&mut host);
        }
    }
}

#[test]
fn a_tap_and_a_long_press_choose() {
    for frames in [1, 80] {
        let selected = state(1);
        let mut host = Host::new(row(&selected));
        let (rest, two) = (host.screen.clone(), middle(&host, 1));
        finger(&mut host, Down, two);
        assert!(host.screen != rest, "in the first frame");
        for _ in 0..frames {
            host.tick(16);
            finger(&mut host, Move, two);
        }
        finger(&mut host, Up, two);
        assert_eq!(selected.get(), 2, "after {frames} frames");
        settle(&mut host);
        assert!(host.screen == Host::new(row(&selected)).screen);
    }
}

#[test]
fn what_cancels_a_press_writes_nothing() {
    let (selected, enabled) = (state(1), state(true));
    let (value, shown) = (selected.clone(), enabled.clone());
    let mut host = Host::new(Rebuilt::new(enabled.clone(), move |_| {
        row(&value).disabled(!shown.get())
    }));
    let (one, three) = (middle(&host, 0), middle(&host, 2));
    let rest = host.screen.clone();
    finger(&mut host, Down, three);
    host.tick(48);
    finger(&mut host, Cancel, three);
    settle(&mut host);
    assert!(host.screen == rest);

    move_to(&mut host, one);
    let press = |host: &mut Host| {
        host.press_at(one);
        move_to(host, three);
        host.tick(48);
        assert!(!drawn(host).1.is_empty());
    };
    press(&mut host);
    host.key(KeyCode::Escape);
    settle(&mut host);
    assert!(drawn(&host).1.is_empty(), "Escape");
    host.release_at(three);

    press(&mut host);
    host.mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Right,
        x: three.x,
        y: three.y,
        click_count: 1,
    });
    settle(&mut host);
    host.release_at(three);
    host.mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Right,
        x: three.x,
        y: three.y,
        click_count: 1,
    });
    assert!(drawn(&host).1.is_empty(), "another button");

    press(&mut host);
    enabled.set(false);
    host.frame();
    settle(&mut host);
    host.release_at(three);
    assert!(drawn(&host).1.is_empty(), "disabled");
    host.click_at(three);
    assert!(button(&host, 0).properties.disabled);
    assert_eq!(selected.get(), 1);
}

#[test]
fn a_mark_goes_to_the_next_row_without_a_way() {
    let selected = state(1);
    let words = [1, 2, 3, 4].map(|value| cell(100.0, 30.0).selection_item(value));
    let flow = FlowStack::new(words.to_vec())
        .spacing(6.0)
        .frame_width(220.0)
        .selection_mark(selected.clone());
    let mut host = Host::new(flow);
    let first = face(&host).unwrap();
    selected.set(4);
    host.frame();
    let last = face(&host).unwrap();
    assert!((last.center().y - first.center().y - 36.0).abs() < 1.0);
    assert!((last.center().x - first.center().x - 106.0).abs() < 1.0);
    settle(&mut host);

    // The arrows go along the row and to the one above.
    host.key(KeyCode::Tab);
    for (key, chosen) in [
        (KeyCode::Up, 2),
        (KeyCode::Right, 2),
        (KeyCode::Left, 1),
        (KeyCode::Down, 3),
        (KeyCode::Down, 3),
        (KeyCode::End, 4),
        (KeyCode::Home, 1),
    ] {
        assert!(host.key(key));
        assert_eq!(selected.get(), chosen, "{key:?}");
        settle(&mut host);
    }
}

#[test]
fn the_arrows_know_a_row_of_different_heights() {
    let selected = state(1);
    let words = [20.0, 40.0, 20.0, 20.0].into_iter().zip(1..);
    let words = words.map(|(height, value)| cell(100.0, height).selection_item(value));
    let flow = FlowStack::new(words.collect::<Vec<_>>())
        .spacing(6.0)
        .frame_width(220.0)
        .selection_mark(selected.clone());
    let mut host = Host::new(flow);
    host.key(KeyCode::Tab);
    for (key, chosen) in [
        (KeyCode::Right, 2),
        (KeyCode::Down, 4),
        (KeyCode::Left, 3),
        (KeyCode::Up, 1),
        (KeyCode::Down, 3),
    ] {
        assert!(host.key(key));
        assert_eq!(selected.get(), chosen, "{key:?}");
        settle(&mut host);
    }
}

#[test]
fn the_keyboard_moves_the_mark_and_shows_where_it_is() {
    let selected = state(9);
    let mut host = Host::new(row(&selected));
    let rest = host.screen.clone();
    host.key(KeyCode::Tab);
    assert!(host.screen != rest, "a ring is around the first item");
    assert_eq!(selected.get(), 9);
    assert!(host.key(KeyCode::Space));
    assert_eq!(selected.get(), 1);
    // Both pairs of arrows work in a row.
    host.key(KeyCode::Down);
    assert_eq!(selected.get(), 2);
    host.key(KeyCode::Right);
    host.key(KeyCode::Right);
    assert_eq!(selected.get(), 3);
    settle(&mut host);
    assert_eq!(drawn(&host).1.len(), 1, "only the ring");

    // Not while it is held.
    let one = middle(&host, 0);
    host.press_at(one);
    host.pipeline
        .handle_event(&Event::Keyboard(crate::event::KeyEvent::Pressed {
            keycode: KeyCode::Left,
            modifiers: Default::default(),
        }));
    host.frame();
    assert_eq!(selected.get(), 3);
    host.release_at(one);
    assert_eq!(selected.get(), 1);
}

#[test]
fn items_are_radio_buttons_with_the_name_of_their_content() {
    let selected = state(1);
    let named = |name: &str, value: i32| Text::new(name).padding(6.0).selection_item(value);
    let bar = HStack::new((named("Week", 1), named("Month", 2)))
        .selection_mark(selected.clone())
        .accessibility_label("Days");
    let mut host = Host::new(bar.clone());
    host.find(AccessibilityRole::RadioGroup, "Days");
    let month = host.find(AccessibilityRole::RadioButton, "Month");
    assert_eq!(month.properties.position, Some((1, 2)));
    assert_eq!(month.properties.toggled, Some(false));
    assert!(host.act(&month, AccessibilityAction::Activate));
    assert_eq!(selected.get(), 2);
    host.frame();
    let month = host.find(AccessibilityRole::RadioButton, "Month");
    assert_eq!(month.properties.toggled, Some(true));
    assert_eq!(month.properties.selected, Some(true));

    let tab = |name: &str, value| named(name, value).accessibility_role(AccessibilityRole::Tab);
    let tabs = HStack::new((tab("Week", 1), tab("Month", 2)))
        .selection_mark(selected.clone())
        .accessibility_role(AccessibilityRole::TabList)
        .accessibility_label("Pages");
    let host = Host::new(tabs);
    host.find(AccessibilityRole::TabList, "Pages");
    let month = host.find(AccessibilityRole::Tab, "Month");
    assert_eq!(month.properties.toggled, None);
    assert_eq!(month.properties.selected, Some(true));
    assert_eq!(month.properties.position, Some((1, 2)));
}

#[test]
fn a_mark_in_another_one_keeps_its_own_items() {
    let (outer, inner) = (state(1), state(1));
    let small = HStack::new((
        cell(30.0, 20.0).selection_item(1),
        cell(30.0, 20.0).selection_item(2),
    ))
    .selection_mark(inner.clone());
    let all = VStack::new((small, cell(80.0, 30.0).selection_item(1)))
        .spacing(10.0)
        .selection_mark(outer.clone());
    let mut host = Host::new(all);
    assert_eq!(face(&host).unwrap().size, Size::new(80.0, 30.0), "outside");
    let second = middle(&host, 1);
    host.click_at(second);
    assert_eq!((outer.get(), inner.get()), (1, 2));
    // Of the outer mark only its own item counts.
    let last = button(&host, 2);
    assert_eq!(last.properties.position, Some((0, 1)));
}

#[test]
fn a_hold_goes_on_when_items_come_and_go() {
    let (selected, all) = (state(1), state(alloc::vec![1, 2, 3, 4]));
    let (value, shown) = (selected.clone(), all.clone());
    let mut host = Host::new(Rebuilt::new(all.clone(), move |_| {
        let cells = shown.get().into_iter();
        let cells = cells.map(|item| cell(40.0, 24.0).selection_item(item));
        HStack::new(cells.collect::<Vec<_>>()).selection_mark(value.clone())
    }));
    let (one, two) = (middle(&host, 0), middle(&host, 1));
    host.press_at(one);
    move_to(&mut host, two);
    host.tick(100);
    all.set(alloc::vec![0, 1, 2, 3, 4]);
    host.frame();
    settle(&mut host);
    assert!(!drawn(&host).1.is_empty(), "still held");
    host.release_at(two);
    assert_eq!(selected.get(), 1, "what is below the pointer now");

    all.set(alloc::vec![2, 3]);
    host.frame();
    assert_eq!(face(&host), None, "the chosen item is gone");
    all.set(Vec::new());
    host.frame();
    all.set(alloc::vec![3, 1]);
    host.frame();
    assert_eq!(face(&host).unwrap().size, Size::new(40.0, 24.0));
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn a_scroll_view_goes_before_a_mark_along_it() {
    let selected = state(1);
    let wide = HStack::new((row(&selected), Spacer::new().frame(600.0, 30.0)));
    let mut host = Host::new(ScrollView::new(wide).horizontal().frame_height(90.0));
    let two = middle(&host, 1);
    finger(&mut host, Down, two);
    for x in [6.0, 14.0, 40.0] {
        finger(&mut host, Move, Point::new(two.x - x, two.y));
    }
    finger(&mut host, Up, Point::new(two.x - 40.0, two.y));
    host.tick(3000);
    let moved = middle(&host, 1);
    assert!(moved.x < two.x - 20.0, "it scrolls");
    assert_eq!(selected.get(), 1);
    settle(&mut host);
    finger(&mut host, Down, moved);
    finger(&mut host, Up, moved);
    assert_eq!(selected.get(), 2);
    settle(&mut host);
    // The mark is still on its item.
    assert_eq!(face(&host).unwrap().size, Size::new(60.0, 34.0));
}

#[test]
fn what_is_between_the_items_is_not_theirs() {
    let (selected, clicks) = (state(1), state(0));
    let count = clicks.clone();
    let other = cell(40.0, 24.0).on_click(move || count.update(|count| *count += 1));
    let items = HStack::new((
        cell(40.0, 24.0).selection_item(1),
        other,
        cell(40.0, 24.0).selection_item(2),
    ));
    let mut host = Host::new(items.spacing(10.0).selection_mark(selected.clone()));
    let (one, two) = (button(&host, 0).bounds, button(&host, 1).bounds);
    let y = one.center().y;
    host.click_at(Point::new((one.center().x + two.center().x) / 2.0, y));
    assert_eq!((clicks.get(), selected.get()), (1, 1));
    host.click_at(Point::new(one.right() + 5.0, y));
    assert_eq!((clicks.get(), selected.get()), (1, 1));
    host.click_at(two.center());
    assert_eq!((clicks.get(), selected.get()), (1, 2));
}

#[test]
fn an_item_without_a_mark_is_a_plain_view() {
    let host = Host::new(Text::new("Alone").selection_item(4));
    host.find(AccessibilityRole::Text, "Alone");
    let insets = EdgeInsets::ZERO;
    let plain = Host::new(Text::new("Alone").padding_insets(insets));
    assert!(host.screen == plain.screen);
}

#[test]
fn where_motion_is_reduced_the_mark_is_in_its_new_place_at_once() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let selected = state(1);
    let mut host = Host::new(row(&selected));
    let rest = host.screen.clone();
    let three = middle(&host, 2);
    host.press_at(three);
    assert!(host.screen != rest, "the item is lit");
    assert!(drawn(&host).1.is_empty(), "no lens");
    host.release_at(three);
    assert_eq!(selected.get(), 3);
    assert_eq!(face(&host).unwrap().size, Size::new(100.0, 44.0));
    settle(&mut host);
}

fn focus_lost(host: &mut Host) {
    host.pipeline
        .handle_event(&Event::Focus(crate::event::FocusEvent::Lost));
    host.frame();
}

#[test]
fn a_mark_that_goes_away_while_it_is_held_leaves_nothing() {
    for by_touch in [false, true] {
        let (selected, shown) = (state(1), state(true));
        let (value, is_shown) = (selected.clone(), shown.clone());
        let mut host = Host::new(Rebuilt::new(shown.clone(), move |_| {
            if is_shown.get() {
                crate::views::AnyView::new(row(&value))
            } else {
                crate::views::AnyView::new(cell(40.0, 24.0))
            }
        }));
        let (two, three) = (middle(&host, 1), middle(&host, 2));
        if by_touch {
            finger(&mut host, Down, two);
        } else {
            host.press_at(two);
            move_to(&mut host, three);
        }
        host.tick(100);
        shown.set(false);
        host.frame();
        assert!(!host.pipeline.has_visual_animation());
        if by_touch {
            finger(&mut host, Up, two);
        } else {
            move_to(&mut host, two);
            host.release_at(two);
        }
        assert_eq!(selected.get(), 1);
        shown.set(true);
        host.frame();
        assert!(drawn(&host).1.is_empty(), "touch: {by_touch}");
        let fresh = Host::new(row(&selected));
        assert!(host.screen == fresh.screen);
        let two = middle(&host, 1);
        host.click_at(two);
        assert_eq!(selected.get(), 2, "it still works");
    }
}

#[test]
fn a_press_whose_item_is_removed_chooses_what_is_below_the_pointer() {
    let (selected, all) = (state(4), state(alloc::vec![1, 2, 3, 4]));
    let (value, shown) = (selected.clone(), all.clone());
    let mut host = Host::new(Rebuilt::new(all.clone(), move |_| {
        let cells = shown.get().into_iter().map(|item| {
            let width = if item == 9 { 150.0 } else { 40.0 };
            cell(width, 24.0).selection_item(item)
        });
        HStack::new(cells.collect::<Vec<_>>())
            .spacing(6.0)
            .frame_width(260.0)
            .content_alignment(crate::Alignment::Leading)
            .selection_mark(value.clone())
    }));
    let three = middle(&host, 2);
    host.press_at(three);
    host.tick(100);
    all.set(alloc::vec![9, 5, 4]);
    host.frame();
    assert!(button(&host, 0).bounds.contains(three));
    host.release_at(three);
    assert_eq!(selected.get(), 9);
}

#[test]
fn a_lost_focus_ends_a_hold() {
    for by_touch in [false, true] {
        let selected = state(1);
        let mut host = Host::new(row(&selected));
        let rest = host.screen.clone();
        let (two, three) = (middle(&host, 1), middle(&host, 2));
        if by_touch {
            finger(&mut host, Down, two);
            finger(&mut host, Move, three);
        } else {
            host.press_at(two);
            move_to(&mut host, three);
        }
        host.tick(100);
        focus_lost(&mut host);
        settle(&mut host);
        assert!(drawn(&host).1.is_empty(), "touch: {by_touch}");
        if by_touch {
            finger(&mut host, Up, three);
        } else {
            host.release_at(three);
        }
        settle(&mut host);
        assert_eq!(selected.get(), 1, "touch: {by_touch}");
        assert!(host.screen == rest);
    }
}

/// Drag the mark from the first item to the last one.
fn drag_across(host: &mut Host, selected: &State<i32>) {
    let (one, three) = (middle(host, 0), middle(host, 2));
    host.press_at(one);
    host.tick(100);
    for step in 1..=8 {
        let x = one.x + (three.x - one.x) * step as f32 / 8.0;
        move_to(host, Point::new(x, one.y));
        host.tick(16);
    }
    host.release_at(three);
    assert_eq!(selected.get(), 3);
    settle(host);
}

#[test]
fn a_mark_is_picked_up_where_it_is_in_a_moved_view() {
    let selected = state(1);
    let mut host = Host::new(row(&selected).offset(12.0, 30.0));
    drag_across(&mut host, &selected);
}

#[test]
fn a_mark_is_picked_up_where_it_is_in_a_scaled_view() {
    let selected = state(1);
    let mut host = Host::new(row(&selected).scale_effect(0.8));
    drag_across(&mut host, &selected);
}

#[test]
fn a_held_mark_is_scrolled_with_its_items() {
    let selected = state(1);
    let long = VStack::new((column(&selected), Spacer::new().frame(60.0, 700.0)));
    // The edge of a scroll bar differs by a trace after a partial frame while
    // there is any glass in the window. That has nothing to do with the mark.
    let hidden = crate::views::ScrollbarVisibility::Never;
    let page = ScrollView::new(long).scrollbar_visibility(hidden);
    let mut host = Host::new(page.frame_height(130.0));
    let one = middle(&host, 0);
    let wheel = |host: &mut Host, delta_y| {
        host.mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y,
            x: one.x,
            y: one.y,
            phase: crate::event::WheelPhase::Moved,
            source: crate::event::ScrollSource::Notches,
        });
        for _ in 0..30 {
            host.tick(16);
        }
    };
    host.press_at(one);
    host.tick(60);
    wheel(&mut host, -34.0);
    host.release_at(one);
    settle(&mut host);
    assert_eq!(face(&host).unwrap().size, Size::new(160.0, 30.0));
    let chosen = selected.get();
    wheel(&mut host, 60.0);
    settle(&mut host);
    assert_eq!(selected.get(), chosen);
}

#[test]
fn two_fingers_and_a_mouse_leave_no_mark_held() {
    let selected = state(1);
    let mut host = Host::new(row(&selected));
    let (one, two, three) = (middle(&host, 0), middle(&host, 1), middle(&host, 2));
    finger(&mut host, Down, two);
    host.press_at(three);
    host.tick(50);
    finger(&mut host, Up, two);
    host.release_at(three);
    settle(&mut host);
    assert!(drawn(&host).1.is_empty());

    host.press_at(one);
    finger(&mut host, Down, two);
    finger(&mut host, Move, Point::new(two.x + 30.0, two.y));
    host.tick(50);
    host.release_at(one);
    finger(&mut host, Up, two);
    settle(&mut host);
    assert!(drawn(&host).1.is_empty());

    let other = |host: &mut Host, id: u64, phase, at: Point| finger_by(host, id, phase, at);
    other(&mut host, 1, Down, one);
    other(&mut host, 2, Down, three);
    other(&mut host, 1, Up, one);
    host.tick(50);
    other(&mut host, 2, Up, three);
    settle(&mut host);
    assert!(drawn(&host).1.is_empty());
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn a_binding_made_in_each_description_costs_nothing_at_rest() {
    let (selected, turn) = (state((1, 0)), state(0));
    let value = selected.clone();
    let builds = Arc::new(AtomicUsize::new(0));
    let count = builds.clone();
    let mut host = Host::new(Rebuilt::new(turn.clone(), move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        let binding = value.bind_map(|all| all.0, |all, new| all.0 = new);
        HStack::new((
            cell(40.0, 24.0).selection_item(1),
            cell(60.0, 34.0).selection_item(2),
        ))
        .selection_mark(binding)
    }));
    let before = builds.load(Ordering::Relaxed);
    turn.set(1);
    host.frame();
    for _ in 0..5 {
        assert!(!host.tick(16));
        assert!(!host.pipeline.has_visual_animation());
    }
    assert_eq!(builds.load(Ordering::Relaxed), before + 1);
    let two = middle(&host, 1);
    host.click_at(two);
    assert_eq!(selected.get().0, 2);
    turn.set(2);
    host.frame();
    settle(&mut host);
    assert_eq!(face(&host).unwrap().size, Size::new(60.0, 34.0));
}

#[test]
fn motion_that_becomes_reduced_during_a_hold_ends_it_well() {
    let selected = state(1);
    let mut host = Host::new(row(&selected));
    let (two, three) = (middle(&host, 1), middle(&host, 2));
    host.press_at(two);
    host.tick(60);
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    host.frame();
    move_to(&mut host, three);
    host.tick(60);
    host.release_at(three);
    settle(&mut host);
    assert_eq!(selected.get(), 3);
    assert!(drawn(&host).1.is_empty());
    assert!(host.screen == Host::new(row(&selected)).screen);
}

/// Five items of 40 by 24 points in a row, of which some can be chosen.
fn some_of_five(selected: &State<i32>, enabled: &[i32]) -> impl View + Clone + use<> {
    let item = |value: i32| {
        let is_off = !enabled.contains(&value);
        cell(40.0, 24.0).selection_item(value).disabled(is_off)
    };
    let items: Vec<_> = (1..=5).map(item).collect();
    HStack::new(items)
        .spacing(4.0)
        .selection_mark(selected.clone())
}

#[test]
fn a_disabled_item_takes_no_click_and_no_tap() {
    let selected = state(1);
    let mut host = Host::new(some_of_five(&selected, &[1, 2, 4]));
    assert!(button(&host, 2).properties.disabled);
    let at = middle(&host, 2);
    host.click_at(at);
    assert_eq!(selected.get(), 1);
    assert!(!host.pipeline.has_visual_animation(), "nothing moves");
    finger(&mut host, Down, at);
    assert!(!host.pipeline.has_visual_animation());
    finger(&mut host, Up, at);
    assert_eq!(selected.get(), 1);
    let at = middle(&host, 3);
    host.click_at(at);
    assert_eq!(selected.get(), 4);
}

#[test]
fn the_keyboard_passes_over_disabled_items() {
    let selected = state(2);
    let mut host = Host::new(some_of_five(&selected, &[2, 4]));
    let at = middle(&host, 1);
    host.click_at(at);
    for (key, expected) in [
        (KeyCode::Right, 4),
        (KeyCode::Right, 4),
        (KeyCode::Left, 2),
        (KeyCode::Left, 2),
        (KeyCode::End, 4),
        (KeyCode::Home, 2),
    ] {
        assert!(host.key(key));
        assert_eq!(selected.get(), expected, "{key:?}");
    }
    // From one that was chosen before it was disabled, and from none.
    for (from, key, expected) in [
        (3, KeyCode::Right, 4),
        (3, KeyCode::Left, 2),
        (5, KeyCode::Right, 5),
        (9, KeyCode::Space, 2),
        (9, KeyCode::Left, 4),
    ] {
        selected.set(from);
        host.frame();
        host.key(key);
        assert_eq!(selected.get(), expected, "{key:?} from {from}");
    }
}

#[test]
fn a_dragged_mark_ends_on_an_item_that_can_be_chosen() {
    // Let go left and right in the third item, and beside the last one.
    for (target, off, expected) in [(2, -15.0, 2), (2, 15.0, 4), (4, 60.0, 4)] {
        let selected = state(2);
        let mut host = Host::new(some_of_five(&selected, &[2, 4]));
        let (from, over) = (middle(&host, 1), middle(&host, target));
        host.press_at(from);
        for step in 1..=5 {
            let way = (over.x + off - from.x) * step as f32 / 5.0;
            move_to(&mut host, Point::new(from.x + way, from.y));
            host.tick(16);
        }
        host.release_at(Point::new(over.x + off, over.y));
        assert_eq!(selected.get(), expected, "{off} in {target}");
        settle(&mut host);
        let place = button(&host, expected as usize - 1).bounds;
        assert_eq!(face(&host).unwrap().size, place.size);
    }
}

#[test]
fn a_held_mark_does_not_choose_what_is_disabled_meanwhile() {
    let selected = state(1);
    let enabled = state(alloc::vec![1, 2, 3, 4, 5]);
    let view = {
        let selected = selected.clone();
        Rebuilt::new(enabled.clone(), move |enabled: Vec<i32>| {
            some_of_five(&selected, &enabled)
        })
    };
    let mut host = Host::new(view);
    let at = middle(&host, 2);
    host.press_at(at);
    enabled.set(alloc::vec![1, 2]);
    host.frame();
    host.release_at(at);
    assert_eq!(selected.get(), 1);
    settle(&mut host);
    // And it can be chosen again.
    enabled.set(alloc::vec![1, 3]);
    host.frame();
    host.click_at(at);
    assert_eq!(selected.get(), 3);
}

#[test]
fn a_mark_with_nothing_to_choose_takes_no_focus() {
    let selected = state(1);
    let mut host = Host::new(some_of_five(&selected, &[]));
    host.key(KeyCode::Tab);
    assert!(!mark(&host).has_focus());
    let at = middle(&host, 1);
    host.click_at(at);
    host.key(KeyCode::Right);
    assert_eq!(selected.get(), 1);
}
