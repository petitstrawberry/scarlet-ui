use super::*;
use accesskit::{Action, ActionData, Role, TextPosition, TextSelection};
use scarlet_ui_core::accessibility::{AccessibilityAction, AccessibilityRole};
use scarlet_ui_core::geometry::Size;
use scarlet_ui_core::pipeline::RenderingPipeline;
use scarlet_ui_core::state::{State, generate_state_id};
use scarlet_ui_core::view::{View, ViewExt};
use scarlet_ui_core::views::{Button, Slider, Text, TextField, VStack, Window};

fn window(name: &State<String>, volume: &State<f32>) -> RenderingPipeline {
    let content = VStack::new((
        Text::new("Hello"),
        Button::new("Save").enabled(false),
        Slider::new(volume.clone()).accessibility_label("Volume"),
        TextField::new(name.clone()).placeholder("Name"),
    ));
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Test", content)
            .decorated(false)
            .size(Size::new(300.0, 200.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_with_damage();
    pipeline
}

fn find(tree: &AccessibilityTree, role: AccessibilityRole) -> AccessibilityId {
    tree.nodes
        .iter()
        .find(|node| node.properties.role == role)
        .unwrap()
        .id
}

fn sent(update: &TreeUpdate, id: AccessibilityId) -> &accesskit::Node {
    let id = NodeId(id.get());
    &update.nodes.iter().find(|(node, _)| *node == id).unwrap().1
}

#[test]
fn a_tree_is_sent_once_and_then_only_its_changes() {
    let name = State::new(generate_state_id(), "a b".to_string());
    let volume = State::new(generate_state_id(), 0.5_f32);
    let mut pipeline = window(&name, &volume);
    let tree = pipeline.accessibility_tree();
    let mut published = Published::default();

    let full = published.update(tree.clone(), 2.0, true);
    // Every node and the one line of the text field.
    assert_eq!(full.nodes.len(), tree.nodes.len() + 1);
    assert_eq!(
        full.tree.as_ref().unwrap().root.0,
        AccessibilityId::WINDOW.get()
    );
    assert!(sent(&full, AccessibilityId::WINDOW).transform().is_some());
    let text = sent(&full, find(&tree, AccessibilityRole::Text));
    assert_eq!((text.role(), text.value()), (Role::Label, Some("Hello")));
    let button = sent(&full, find(&tree, AccessibilityRole::Button));
    assert!(button.is_disabled() && button.label() == Some("Save"));
    let slider = find(&tree, AccessibilityRole::Slider);
    assert_eq!(sent(&full, slider).numeric_value(), Some(0.5));
    assert!(sent(&full, slider).supports_action(Action::Increment));
    let field = find(&tree, AccessibilityRole::TextField);
    let children = sent(&full, field).children().to_vec();
    assert!(full.nodes.iter().any(|(id, node)| *id == children[0]
        && node.role() == Role::TextRun
        && node.value() == Some("a b")));

    let same = published.update(pipeline.accessibility_tree(), 2.0, false);
    assert!(same.nodes.is_empty() && same.tree.is_none());

    volume.set(0.75);
    pipeline.render_with_damage();
    let change = published.update(pipeline.accessibility_tree(), 2.0, false);
    assert_eq!(change.nodes.len(), 1);
    assert_eq!(sent(&change, slider).numeric_value(), Some(0.75));

    name.set("a bc".to_string());
    pipeline.render_with_damage();
    let change = published.update(pipeline.accessibility_tree(), 2.0, false);
    assert_eq!(change.nodes.len(), 2, "the field and its line");

    let moved = published.update(pipeline.accessibility_tree(), 1.0, false);
    assert_eq!(moved.nodes.len(), 1, "only the window has the scale");
    let again = published.take_tree().unwrap();
    assert_eq!(
        published.update(again, 1.0, true).nodes.len(),
        full.nodes.len()
    );
    assert!(accepted_by_a_consumer(full));
}

/// AccessKit panics on a tree with missing or orphaned nodes.
fn accepted_by_a_consumer(update: TreeUpdate) -> bool {
    let tree = accesskit_consumer::Tree::new(update, true);
    tree.state().root().children().len() > 0
}

#[test]
fn requests_reach_the_core_in_its_own_terms() {
    let name = State::new(generate_state_id(), "a👍b".to_string());
    let volume = State::new(generate_state_id(), 0.5_f32);
    let mut pipeline = window(&name, &volume);
    let tree = pipeline.accessibility_tree();
    let mut published = Published::default();
    let full = published.update(tree.clone(), 1.0, true);
    let mut perform = |action, target_node, data| {
        let request = ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data,
        };
        convert::action(request, |id| published.texts.get(&id))
            .is_some_and(|request| pipeline.perform_accessibility_action(&request))
    };
    let slider = NodeId(find(&tree, AccessibilityRole::Slider).get());
    assert!(perform(
        Action::SetValue,
        slider,
        Some(ActionData::NumericValue(0.25))
    ));
    assert_eq!(volume.get(), 0.25);
    assert!(!perform(Action::Click, slider, None));
    assert!(!perform(Action::Blur, slider, None));

    let field = find(&tree, AccessibilityRole::TextField);
    let line = sent(&full, field).children()[0];
    let position = |character_index| TextPosition {
        node: line,
        character_index,
    };
    let selection = |anchor, focus| {
        Some(ActionData::SetTextSelection(TextSelection {
            anchor: position(anchor),
            focus: position(focus),
        }))
    };
    let field = NodeId(field.get());
    assert!(!perform(Action::SetTextSelection, field, selection(0, 9)));
    assert!(perform(Action::SetTextSelection, field, selection(1, 2)));
    let replacement = Some(ActionData::Value("--".into()));
    assert!(perform(Action::ReplaceSelectedText, field, replacement));
    assert_eq!(name.get(), "a--b");
}

#[test]
fn the_line_of_a_text_field_stands_for_the_field() {
    let name = State::new(generate_state_id(), "abc".to_string());
    let pipeline = window(&name, &State::new(generate_state_id(), 0.5));
    let tree = pipeline.accessibility_tree();
    let mut published = Published::default();
    let full = published.update(tree.clone(), 1.0, true);
    let field = find(&tree, AccessibilityRole::TextField);
    let request = ActionRequest {
        action: Action::ScrollIntoView,
        target_tree: TreeId::ROOT,
        target_node: sent(&full, field).children()[0],
        data: None,
    };
    let action = convert::action(request, |id| published.texts.get(&id)).unwrap();
    assert_eq!(action.target, field);
    assert_eq!(action.action, AccessibilityAction::ScrollIntoView);
}
