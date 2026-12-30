use super::*;
use crate::color::Color;
use crate::event::{Event, MouseButton, MouseEvent, WindowEvent};
use crate::geometry::{Point, Rect, Size};
use crate::pipeline::RenderingPipeline;
use crate::state::{State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::modifiers::AccessibilityChildren;
use crate::views::*;
use alloc::rc::Rc;
use alloc::vec;
use core::cell::{Cell, RefCell};

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn window(content: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Test", content)
            .decorated(false)
            .size(Size::new(300., 200.))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_with_damage();
    pipeline
}

/// Check what every platform bridge depends on, then return the tree.
fn tree(pipeline: &RenderingPipeline) -> AccessibilityTree {
    let tree = pipeline.accessibility_tree();
    assert_eq!(tree.nodes[0].id, AccessibilityId::WINDOW);
    let mut seen = vec![AccessibilityId::WINDOW];
    for node in &tree.nodes {
        assert!(seen.contains(&node.id), "a node without a parent");
        for child in &node.children {
            assert!(!seen.contains(child), "a node with two parents");
            assert!(tree.node(*child).is_some(), "a missing child");
            seen.push(*child);
        }
    }
    assert_eq!(seen.len(), tree.nodes.len());
    assert!(tree.node(tree.focus).is_some());
    tree
}

fn find(tree: &AccessibilityTree, role: AccessibilityRole, label: &str) -> AccessibilityNode {
    tree.nodes
        .iter()
        .find(|node| node.properties.role == role && node.properties.label == label)
        .unwrap_or_else(|| panic!("no {role:?} {label:?} in {tree:#?}"))
        .clone()
}

fn perform(
    pipeline: &mut RenderingPipeline,
    target: AccessibilityId,
    action: AccessibilityAction,
) -> bool {
    let done =
        pipeline.perform_accessibility_action(&AccessibilityActionRequest { target, action });
    pipeline.render_with_damage();
    done
}

#[test]
fn controls_describe_themselves_and_take_actions() {
    let (on, volume, clicks) = (state(false), state(0.5_f32), Rc::new(Cell::new(0)));
    let counted = clicks.clone();
    let mut pipeline = window(VStack::new((
        Text::new("Settings").text_style(TextStyle::Title),
        Button::new("Save").on_click(move || counted.set(counted.get() + 1)),
        Button::new("Off").enabled(false),
        Toggle::new(on.clone()).accessibility_label("Wi-Fi"),
        Slider::new(volume.clone()).accessibility_label("Volume"),
        ProgressView::new(0.25).accessibility_label("Copying"),
    )));
    let before = tree(&pipeline);
    assert_eq!(before.nodes[0].properties.label, "Test");
    assert_eq!(before.focus, AccessibilityId::WINDOW);
    let title = find(&before, AccessibilityRole::Heading, "Settings");
    assert_eq!(title.properties.heading_level, 1);
    let copying = find(&before, AccessibilityRole::ProgressIndicator, "Copying");
    assert_eq!(copying.properties.range.unwrap().value, 0.25);

    let save = find(&before, AccessibilityRole::Button, "Save");
    assert!(perform(
        &mut pipeline,
        save.id,
        AccessibilityAction::Activate
    ));
    assert_eq!(clicks.get(), 1);
    let off = find(&before, AccessibilityRole::Button, "Off");
    assert!(off.properties.disabled);
    assert!(!perform(
        &mut pipeline,
        off.id,
        AccessibilityAction::Activate
    ));

    let wifi = find(&before, AccessibilityRole::Switch, "Wi-Fi");
    assert_eq!(wifi.properties.toggled, Some(false));
    assert!(perform(
        &mut pipeline,
        wifi.id,
        AccessibilityAction::Activate
    ));
    assert!(on.get());
    let after = tree(&pipeline);
    assert_eq!(after.node(wifi.id).unwrap().properties.toggled, Some(true));
    assert_eq!(after.focus, wifi.id, "using a control focuses it");

    let slider = find(&before, AccessibilityRole::Slider, "Volume");
    assert!(perform(
        &mut pipeline,
        slider.id,
        AccessibilityAction::Increment
    ));
    assert!((volume.get() - 0.51).abs() < 1e-4);
    assert!(perform(
        &mut pipeline,
        slider.id,
        AccessibilityAction::SetValue(7.0)
    ));
    assert_eq!(volume.get(), 1.0);
    assert_eq!(
        tree(&pipeline)
            .node(slider.id)
            .unwrap()
            .properties
            .range
            .unwrap()
            .value,
        1.0
    );
    assert!(!perform(
        &mut pipeline,
        slider.id,
        AccessibilityAction::Activate
    ));
}

#[test]
fn bounds_follow_layout_and_transforms() {
    let mut pipeline = window(
        Button::new("Go")
            .frame(40., 20.)
            .scale_effect(2.0)
            .offset(100., 50.)
            .alignment(crate::geometry::Alignment::TopLeading),
    );
    pipeline.render_with_damage();
    let go = find(&tree(&pipeline), AccessibilityRole::Button, "Go");
    // The scale is about the center.
    assert_eq!(go.bounds, Rect::from_xywh(80., 40., 80., 40.));
}

#[test]
fn text_can_be_read_and_edited() {
    let (name, notes) = (
        state(alloc::string::String::from("abc")),
        state(alloc::string::String::from("one\ntwo")),
    );
    let mut pipeline = window(VStack::new((
        TextField::new(name.clone()).placeholder("Name"),
        TextView::new(notes.clone(), state(TextSelection::collapsed(0))).frame(200., 80.),
    )));
    let field = find(&tree(&pipeline), AccessibilityRole::TextField, "Name");
    assert_eq!(field.properties.text.unwrap().document.as_str(), "abc");
    assert!(perform(&mut pipeline, field.id, AccessibilityAction::Focus));
    assert_eq!(tree(&pipeline).focus, field.id);

    let select = AccessibilityAction::SetSelection(TextSelection {
        anchor: TextPosition::new(1),
        caret: TextPosition::new(2),
    });
    assert!(perform(&mut pipeline, field.id, select));
    let replace = AccessibilityAction::ReplaceSelection("ZZ".into());
    assert!(perform(&mut pipeline, field.id, replace));
    assert_eq!(name.get(), "aZZc");
    let text = tree(&pipeline)
        .node(field.id)
        .unwrap()
        .properties
        .text
        .clone();
    assert_eq!(text.unwrap().selection, TextSelection::collapsed(3));

    let area = find(&tree(&pipeline), AccessibilityRole::TextArea, "").id;
    let set = |text: &str| AccessibilityAction::SetText(text.into());
    assert!(perform(&mut pipeline, area, set("x\ny")));
    assert_eq!(notes.get(), "x\ny");
    assert!(perform(&mut pipeline, area, set("")));
    assert_eq!(notes.get(), "");
    assert!(perform(&mut pipeline, field.id, set("")));
    assert_eq!(name.get(), "");
}

#[test]
fn an_open_select_lists_its_options() {
    let chosen = state(1usize);
    let mut pipeline = window(Select::new(
        vec!["Red".into(), "Green".into(), "Blue".into()],
        chosen.clone(),
    ));
    let role = AccessibilityRole::ComboBox;
    let select = find(&tree(&pipeline), role, "");
    assert_eq!(select.properties.value, "Green");
    assert_eq!(select.properties.expanded, Some(false));
    assert!(select.children.is_empty());

    assert!(perform(
        &mut pipeline,
        select.id,
        AccessibilityAction::Expand
    ));
    let open = tree(&pipeline);
    assert_eq!(
        open.node(select.id).unwrap().properties.expanded,
        Some(true)
    );
    let green = find(&open, AccessibilityRole::ListBoxOption, "Green");
    assert_eq!(green.properties.selected, Some(true));
    assert_eq!(open.focus, green.id);
    let blue = find(&open, AccessibilityRole::ListBoxOption, "Blue");
    // What is announced is where the pointer finds it.
    let center = Point::new(
        blue.bounds.origin.x + blue.bounds.size.width / 2.,
        blue.bounds.origin.y + blue.bounds.size.height / 2.,
    );
    pipeline.handle_event(&Event::Mouse(MouseEvent::Moved {
        x: center.x as i32,
        y: center.y as i32,
    }));
    assert_eq!(tree(&pipeline).focus, blue.id);

    assert!(perform(
        &mut pipeline,
        blue.id,
        AccessibilityAction::Activate
    ));
    assert_eq!(chosen.get(), 2);
    let closed = tree(&pipeline);
    assert_eq!(closed.node(select.id).unwrap().properties.value, "Blue");
    assert_eq!(closed.focus, select.id);
    assert!(!perform(
        &mut pipeline,
        blue.id,
        AccessibilityAction::Activate
    ));
}

#[test]
fn tabs_and_destinations_are_selected_by_name() {
    let mut pipeline = window(TabView::new(vec![
        TabItem::new("One", || Text::new("First")),
        TabItem::new("Two", || Text::new("Second")),
    ]));
    let before = tree(&pipeline);
    find(&before, AccessibilityRole::Text, "First");
    let two = find(&before, AccessibilityRole::Tab, "Two");
    assert_eq!(two.properties.selected, Some(false));
    assert!(perform(
        &mut pipeline,
        two.id,
        AccessibilityAction::Activate
    ));
    let after = tree(&pipeline);
    find(&after, AccessibilityRole::Text, "Second");
    assert_eq!(after.node(two.id).unwrap().properties.selected, Some(true));
}

#[test]
fn clickable_content_is_one_button_unless_it_holds_controls() {
    let log = Rc::new(RefCell::new(vec![]));
    let write = |entry: &'static str| {
        let log = log.clone();
        move || log.borrow_mut().push(entry)
    };
    let mut pipeline = window(VStack::new((
        HStack::new((Text::new("Inbox"), Text::new("3 new"))).on_click(write("row")),
        HStack::new((
            Text::new("Draft"),
            Button::new("Delete").on_click(write("delete")),
        ))
        .on_click(write("open")),
    )));
    let nodes = tree(&pipeline);
    let row = find(&nodes, AccessibilityRole::Button, "Inbox, 3 new");
    assert!(row.children.is_empty());
    assert!(perform(
        &mut pipeline,
        row.id,
        AccessibilityAction::Activate
    ));
    let delete = find(&nodes, AccessibilityRole::Button, "Delete").id;
    let open = nodes
        .nodes
        .iter()
        .find(|node| node.children.contains(&delete))
        .unwrap()
        .id;
    assert!(perform(
        &mut pipeline,
        delete,
        AccessibilityAction::Activate
    ));
    assert!(perform(&mut pipeline, open, AccessibilityAction::Activate));
    assert_eq!(*log.borrow(), ["row", "delete", "open"]);
}

#[test]
fn modifiers_refine_the_tree() {
    let (on, level) = (state(false), Rc::new(Cell::new(0)));
    let adjusted = level.clone();
    let mut pipeline = window(VStack::new((
        HStack::new((Text::new("Dark mode"), Toggle::new(on.clone())))
            .accessibility_element(AccessibilityChildren::Combine),
        Text::new("secret").accessibility_hidden(true),
        Rectangle::new().fill(Color::BLACK).frame(10., 10.),
        Rectangle::new()
            .fill(Color::BLACK)
            .frame(10., 10.)
            .accessibility_label("Rating")
            .accessibility_value("0 stars")
            .accessibility_hint("Swipe to change")
            .accessibility_adjustable(move |up| {
                adjusted.set(adjusted.get() + if up { 1 } else { -1 })
            }),
        VStack::new((Text::new("a"), Text::new("b"))).accessibility_label("Pair"),
        Text::new("★")
            .accessibility_element(AccessibilityChildren::Ignore)
            .accessibility_label("Favourite"),
    )));
    let nodes = tree(&pipeline);
    let dark = find(&nodes, AccessibilityRole::Switch, "Dark mode");
    assert!(perform(
        &mut pipeline,
        dark.id,
        AccessibilityAction::Activate
    ));
    assert!(on.get());
    let rating = find(&nodes, AccessibilityRole::Slider, "Rating");
    assert_eq!(rating.properties.value, "0 stars");
    assert_eq!(rating.properties.hint, "Swipe to change");
    for action in [
        AccessibilityAction::Increment,
        AccessibilityAction::Increment,
        AccessibilityAction::Decrement,
    ] {
        assert!(perform(&mut pipeline, rating.id, action));
    }
    assert_eq!(level.get(), 1);
    assert_eq!(
        find(&nodes, AccessibilityRole::Group, "Pair")
            .children
            .len(),
        2
    );
    find(&nodes, AccessibilityRole::Text, "Favourite");
    assert!(
        !nodes
            .nodes
            .iter()
            .any(|node| node.properties.label.contains("secret") || node.properties.label == "★")
    );
    // The window, the five described views and the two texts of the pair.
    assert_eq!(nodes.nodes.len(), 7, "{nodes:#?}");
}

#[test]
fn virtual_lists_name_positions_and_scroll_rows_into_view() {
    let selected = state(Some(2usize));
    let mut pipeline = window(
        ListView::new(
            state((0..1000usize).collect::<vec::Vec<_>>()),
            selected,
            20.,
            // As high as the row whatever the font of the system.
            |_, item, _| Text::new(alloc::format!("Row {item}")).frame(200., 20.),
        )
        .frame(200., 100.),
    );
    let nodes = tree(&pipeline);
    let scroll = nodes
        .nodes
        .iter()
        .find(|node| node.properties.scroll.is_some())
        .unwrap()
        .clone();
    assert_eq!(scroll.properties.role, AccessibilityRole::ScrollView);
    let row = |tree: &AccessibilityTree, label: &str| {
        let text = find(tree, AccessibilityRole::Text, label).id;
        tree.nodes
            .iter()
            .find(|node| node.children.contains(&text))
            .unwrap()
            .clone()
    };
    let third = row(&nodes, "Row 2");
    assert_eq!(third.properties.role, AccessibilityRole::ListItem);
    assert_eq!(third.properties.position, Some((2, 1000)));
    assert_eq!(third.properties.selected, Some(true));
    let hidden = row(&nodes, "Row 10");
    assert_eq!(hidden.properties.selected, Some(false));
    assert!(hidden.bounds.top() >= scroll.bounds.bottom());

    let reveal = AccessibilityAction::ScrollIntoView;
    assert!(perform(&mut pipeline, hidden.id, reveal.clone()));
    let nodes = tree(&pipeline);
    let shown = nodes.node(hidden.id).unwrap().bounds;
    assert_eq!(shown.bottom(), scroll.bounds.bottom());
    assert!(
        !perform(&mut pipeline, hidden.id, reveal),
        "already in view"
    );

    let page = AccessibilityAction::ScrollPages(Point::new(0., 1.));
    assert!(perform(&mut pipeline, scroll.id, page));
    let offset = |pipeline: &RenderingPipeline| {
        let node = tree(pipeline).node(scroll.id).unwrap().clone();
        node.properties.scroll.unwrap().offset.y
    };
    assert_eq!(offset(&pipeline), 210.);
    let end = AccessibilityAction::ScrollTo(Point::new(0., f32::MAX));
    assert!(perform(&mut pipeline, scroll.id, end));
    assert_eq!(offset(&pipeline), 19900.);
    let last = row(&tree(&pipeline), "Row 999");
    assert_eq!(last.properties.position, Some((999, 1000)));
}

#[test]
fn terminals_expose_their_screen_as_text() {
    let cell = |ch| TextGridCell::new(ch, Color::WHITE, Color::BLACK);
    let mut grid = TextGridBuffer::new(8, 3, cell(' '));
    for (column, ch) in "ls é".chars().enumerate() {
        grid.set_cell(column, 1, cell(ch));
    }
    let pipeline = window(TextGrid::new(state(grid)).cursor(Some(TextGridCursor::new(4, 1))));
    let node = tree(&pipeline)
        .nodes
        .into_iter()
        .find(|node| node.properties.role == AccessibilityRole::Terminal)
        .unwrap();
    let text = node.properties.text.unwrap();
    assert_eq!(text.document.as_str(), "\nls é");
    assert_eq!(text.selection, TextSelection::collapsed(6));
}

#[test]
fn navigation_reads_its_destinations_before_their_content() {
    let pipeline = window(NavigationView::new((
        NavigationLink::new("Home", || Text::new("Welcome")),
        NavigationLink::new("About", || Text::new("Version 1")),
    )));
    let nodes = tree(&pipeline).nodes;
    let at = |label: &str| {
        nodes
            .iter()
            .position(|node| node.properties.label == label)
            .unwrap()
    };
    assert!(at("Home") < at("About") && at("About") < at("Welcome"));
    assert_eq!(nodes[at("Home")].properties.selected, Some(true));
}

#[test]
fn an_open_context_menu_is_all_there_is() {
    let copied = Rc::new(Cell::new(false));
    let copy = copied.clone();
    let mut pipeline = window(
        Text::new("Target")
            .frame(200., 100.)
            .context_menu(Menu::new(vec![
                MenuItemContent::new("Copy").callback(move || copy.set(true)),
                MenuItemContent::separator(),
                MenuItemContent::new("Paste").enabled(false),
            ])),
    );
    let target = find(&tree(&pipeline), AccessibilityRole::Text, "Target");
    let text = target.id;
    let center = Point::new(
        target.bounds.origin.x + target.bounds.size.width / 2.,
        target.bounds.origin.y + target.bounds.size.height / 2.,
    );
    pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Right,
        x: center.x as i32,
        y: center.y as i32,
        click_count: 1,
    }));
    let open = tree(&pipeline);
    assert!(open.node(text).is_none());
    let menu = find(&open, AccessibilityRole::Menu, "");
    assert_eq!((menu.children.len(), open.focus), (2, menu.id));
    let item = |label| find(&open, AccessibilityRole::MenuItem, label).id;
    let paste = item("Paste");
    assert!(!perform(
        &mut pipeline,
        paste,
        AccessibilityAction::Activate
    ));
    assert!(pipeline.context_menu_is_open());
    let copy = item("Copy");
    assert!(perform(&mut pipeline, copy, AccessibilityAction::Activate));
    assert!(copied.get() && !pipeline.context_menu_is_open());
    assert!(tree(&pipeline).node(text).is_some());
    assert!(perform(&mut pipeline, text, AccessibilityAction::ShowMenu));
    assert!(pipeline.context_menu_is_open());
}

#[test]
fn drawn_title_bar_buttons_control_the_window() {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Editor", Text::new("Body"))
            .size(Size::new(300., 200.))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_with_damage();
    let nodes = tree(&pipeline);
    let close = find(&nodes, AccessibilityRole::Button, "Close");
    find(&nodes, AccessibilityRole::Button, "Minimize");
    assert!(close.bounds.right() <= 300. && close.bounds.left() > 200.);
    assert!(perform(
        &mut pipeline,
        close.id,
        AccessibilityAction::Activate
    ));
    assert_eq!(
        pipeline.take_emitted_events().len(),
        1,
        "the runner closes the window"
    );
    let maximize = find(&nodes, AccessibilityRole::Button, "Maximize").id;
    assert!(perform(
        &mut pipeline,
        maximize,
        AccessibilityAction::Activate
    ));
    assert!(matches!(
        pipeline.take_emitted_events()[..],
        [Event::Window(WindowEvent::MaximizeRequested)]
    ));
    find(&tree(&pipeline), AccessibilityRole::Button, "Restore");
}

#[test]
fn a_disabled_focusable_offers_no_focus() {
    for disabled in [false, true] {
        let focused = state(false);
        let mut pipeline = window(
            Rectangle::new()
                .fill(Color::BLACK)
                .frame(50., 50.)
                .accessibility_label("Board")
                .focusable(focused.clone())
                .disabled(disabled),
        );
        let board = find(&tree(&pipeline), AccessibilityRole::Image, "Board");
        let offered = board
            .properties
            .actions
            .contains(AccessibilityActions::FOCUS);
        assert_eq!(offered, !disabled);
        perform(&mut pipeline, board.id, AccessibilityAction::Focus);
        assert_eq!(focused.get(), !disabled);
    }
}

#[test]
fn focusable_wrappers_lend_focus_to_their_content() {
    let focused = state(false);
    let mut pipeline = window(
        Rectangle::new()
            .fill(Color::BLACK)
            .frame(50., 50.)
            .accessibility_label("Board")
            .focusable(focused.clone()),
    );
    let board = find(&tree(&pipeline), AccessibilityRole::Image, "Board");
    assert!(perform(&mut pipeline, board.id, AccessibilityAction::Focus));
    assert!(focused.get());
    assert_eq!(tree(&pipeline).focus, board.id);
}
