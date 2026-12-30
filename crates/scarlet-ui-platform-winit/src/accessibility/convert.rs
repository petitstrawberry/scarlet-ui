//! Between the core's nodes and actions and those of AccessKit.

use super::text::TextRuns;
use accesskit::{
    Action, ActionData, ActionRequest, Affine, HasPopup, Live, Node, NodeId, Rect, Role,
    ScrollUnit, SortDirection, Toggled,
};
use scarlet_ui_core::accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityActions, AccessibilityId,
    AccessibilityLive, AccessibilityNode, AccessibilityRole,
};
use scarlet_ui_core::geometry::Point;
use scarlet_ui_core::views::{TextPosition, TextSelection};

fn role(role: AccessibilityRole) -> Role {
    match role {
        AccessibilityRole::Window => Role::Window,
        AccessibilityRole::Text => Role::Label,
        AccessibilityRole::Heading => Role::Heading,
        AccessibilityRole::Button => Role::Button,
        AccessibilityRole::Link => Role::Link,
        AccessibilityRole::Switch => Role::Switch,
        AccessibilityRole::CheckBox => Role::CheckBox,
        AccessibilityRole::RadioGroup => Role::RadioGroup,
        AccessibilityRole::RadioButton => Role::RadioButton,
        AccessibilityRole::Slider => Role::Slider,
        AccessibilityRole::Stepper => Role::SpinButton,
        AccessibilityRole::ProgressIndicator => Role::ProgressIndicator,
        AccessibilityRole::Meter => Role::Meter,
        AccessibilityRole::TextField => Role::TextInput,
        AccessibilityRole::PasswordField => Role::PasswordInput,
        AccessibilityRole::SearchField => Role::SearchInput,
        AccessibilityRole::TextArea => Role::MultilineTextInput,
        AccessibilityRole::Image => Role::Image,
        AccessibilityRole::List => Role::List,
        AccessibilityRole::ListItem => Role::ListItem,
        AccessibilityRole::Tree => Role::Tree,
        AccessibilityRole::TreeItem => Role::TreeItem,
        AccessibilityRole::Table => Role::Table,
        AccessibilityRole::ColumnHeader => Role::ColumnHeader,
        AccessibilityRole::Row => Role::Row,
        AccessibilityRole::Cell => Role::Cell,
        AccessibilityRole::TabList => Role::TabList,
        AccessibilityRole::Tab => Role::Tab,
        AccessibilityRole::ComboBox => Role::ComboBox,
        AccessibilityRole::ListBox => Role::ListBox,
        AccessibilityRole::ListBoxOption => Role::ListBoxOption,
        AccessibilityRole::MenuBar => Role::MenuBar,
        AccessibilityRole::Menu => Role::Menu,
        AccessibilityRole::MenuItem => Role::MenuItem,
        AccessibilityRole::ScrollView => Role::ScrollView,
        AccessibilityRole::Dialog => Role::Dialog,
        AccessibilityRole::Alert => Role::AlertDialog,
        AccessibilityRole::Terminal => Role::Terminal,
        _ => Role::Group,
    }
}

/// `scale` is the size of a logical pixel, applied once at the root.
pub(super) fn node(node: &AccessibilityNode, runs: Option<&TextRuns>, scale: f64) -> Node {
    let properties = &node.properties;
    let mut role = role(properties.role);
    if role == Role::MenuItem && properties.toggled.is_some() {
        role = Role::MenuItemCheckBox;
    }
    let mut out = Node::new(role);
    let bounds = node.bounds;
    out.set_bounds(Rect {
        x0: bounds.left().into(),
        y0: bounds.top().into(),
        x1: bounds.right().into(),
        y1: bounds.bottom().into(),
    });
    if node.id == AccessibilityId::WINDOW {
        if scale != 1.0 {
            out.set_transform(Affine::scale(scale));
        }
    } else {
        out.add_action(Action::ScrollIntoView);
    }

    if role == Role::Label {
        // Static text is its own value.
        out.set_value(if properties.value.is_empty() {
            properties.label.clone()
        } else {
            format!("{}, {}", properties.label, properties.value)
        });
    } else {
        // AT-SPI has no place for a value in words except the name.
        let in_name = cfg!(not(any(target_os = "macos", target_os = "windows")))
            && !properties.value.is_empty();
        if in_name && !properties.label.is_empty() {
            out.set_label(format!("{}, {}", properties.label, properties.value));
        } else if in_name {
            out.set_label(properties.value.as_str());
        } else if !properties.label.is_empty() {
            out.set_label(properties.label.as_str());
        }
        if !properties.value.is_empty() {
            out.set_value(properties.value.as_str());
        }
    }
    if !properties.hint.is_empty() {
        out.set_description(properties.hint.as_str());
    }
    if properties.disabled {
        out.set_disabled();
    }
    if let Some(selected) = properties.selected {
        out.set_selected(selected);
    }
    if let Some(toggled) = properties.toggled {
        out.set_toggled(Toggled::from(toggled));
    } else if role == Role::CheckBox {
        out.set_toggled(Toggled::Mixed);
    }
    if let Some(expanded) = properties.expanded {
        out.set_expanded(expanded);
    }
    if role == Role::ComboBox {
        out.set_has_popup(HasPopup::Listbox);
    }
    if let Some(range) = properties.range {
        out.set_numeric_value(range.value.into());
        out.set_min_numeric_value(range.min.into());
        out.set_max_numeric_value(range.max.into());
        if range.step > 0.0 {
            out.set_numeric_value_step(range.step.into());
        }
    }
    if let Some(scroll) = properties.scroll {
        out.set_clips_children();
        if scroll.max.x > 0.0 {
            out.set_scroll_x(scroll.offset.x.into());
            out.set_scroll_x_min(0.0);
            out.set_scroll_x_max(scroll.max.x.into());
        }
        if scroll.max.y > 0.0 {
            out.set_scroll_y(scroll.offset.y.into());
            out.set_scroll_y_min(0.0);
            out.set_scroll_y_max(scroll.max.y.into());
        }
    }
    if properties.heading_level > 0 {
        out.set_level(properties.heading_level.into());
    }
    if properties.level > 0 {
        out.set_level(properties.level);
    }
    match properties.live {
        AccessibilityLive::Off => {}
        AccessibilityLive::Polite => out.set_live(Live::Polite),
        AccessibilityLive::Assertive => out.set_live(Live::Assertive),
    }
    if let Some((index, count)) = properties.position {
        match role {
            Role::Row => out.set_row_index(index),
            Role::Cell | Role::ColumnHeader => out.set_column_index(index),
            _ => {}
        }
        out.set_position_in_set(index);
        out.set_size_of_set(count);
    }
    if let Some(descending) = properties.sorted_descending {
        out.set_sort_direction(if descending {
            SortDirection::Descending
        } else {
            SortDirection::Ascending
        });
    }

    let mut children: Vec<_> = node.children.iter().map(|id| NodeId(id.get())).collect();
    if let (Some(text), Some(runs)) = (&properties.text, runs) {
        children.extend(runs.ids());
        out.set_text_selection(runs.selection(text));
    }
    if !children.is_empty() {
        out.set_children(children);
    }

    for (offered, actions) in [
        (AccessibilityActions::ACTIVATE, &[Action::Click][..]),
        (AccessibilityActions::FOCUS, &[Action::Focus]),
        (
            AccessibilityActions::EXPAND,
            &[Action::Expand, Action::Collapse],
        ),
        (
            AccessibilityActions::ADJUST,
            &[Action::Increment, Action::Decrement],
        ),
        (AccessibilityActions::SET_VALUE, &[Action::SetValue]),
        (
            AccessibilityActions::EDIT_TEXT,
            &[
                Action::SetValue,
                Action::ReplaceSelectedText,
                Action::SetTextSelection,
            ],
        ),
        (AccessibilityActions::SHOW_MENU, &[Action::ShowContextMenu]),
    ] {
        if properties.actions.contains(offered) {
            for action in actions {
                out.add_action(*action);
            }
        }
    }
    if let Some(scroll) = properties.scroll
        && properties.actions.contains(AccessibilityActions::SCROLL)
    {
        out.add_action(Action::SetScrollOffset);
        for (possible, action) in [
            (scroll.offset.x > 0.0, Action::ScrollLeft),
            (scroll.offset.x < scroll.max.x, Action::ScrollRight),
            (scroll.offset.y > 0.0, Action::ScrollUp),
            (scroll.offset.y < scroll.max.y, Action::ScrollDown),
        ] {
            if possible {
                out.add_action(action);
            }
        }
    }
    out
}

/// The part of a page that one item is taken to be.
const ITEM: f32 = 0.1;

/// The core's form of a request. `runs` finds the text a node shows.
pub(super) fn action<'a>(
    request: ActionRequest,
    runs: impl Fn(AccessibilityId) -> Option<&'a TextRuns>,
) -> Option<AccessibilityActionRequest> {
    let mut target = AccessibilityId::from_raw(request.target_node.0);
    if let Some(owner) = TextRuns::owner_of(request.target_node)
        && target != AccessibilityId::WINDOW
        && runs(owner).is_some()
    {
        target = owner;
    }
    let pages = |x: f32, y: f32| {
        let amount = match request.data {
            Some(ActionData::ScrollUnit(ScrollUnit::Item)) => ITEM,
            _ => 1.0,
        };
        AccessibilityAction::ScrollPages(Point::new(x * amount, y * amount))
    };
    let action = match (request.action, &request.data) {
        (Action::Click, _) => AccessibilityAction::Activate,
        (Action::Focus, _) => AccessibilityAction::Focus,
        (Action::Expand, _) => AccessibilityAction::Expand,
        (Action::Collapse, _) => AccessibilityAction::Collapse,
        (Action::Increment, _) => AccessibilityAction::Increment,
        (Action::Decrement, _) => AccessibilityAction::Decrement,
        (Action::ShowContextMenu, _) => AccessibilityAction::ShowMenu,
        (Action::ScrollIntoView, _) => AccessibilityAction::ScrollIntoView,
        (Action::ScrollLeft, _) => pages(-1.0, 0.0),
        (Action::ScrollRight, _) => pages(1.0, 0.0),
        (Action::ScrollUp, _) => pages(0.0, -1.0),
        (Action::ScrollDown, _) => pages(0.0, 1.0),
        (Action::SetValue, Some(ActionData::NumericValue(value))) => {
            AccessibilityAction::SetValue(*value as f32)
        }
        (Action::SetValue, Some(ActionData::Value(text))) => {
            AccessibilityAction::SetText(text.to_string())
        }
        (Action::ReplaceSelectedText, Some(ActionData::Value(text))) => {
            AccessibilityAction::ReplaceSelection(text.to_string())
        }
        (Action::SetScrollOffset, Some(ActionData::SetScrollOffset(offset))) => {
            AccessibilityAction::ScrollTo(Point::new(offset.x as f32, offset.y as f32))
        }
        (Action::SetTextSelection, Some(ActionData::SetTextSelection(selection))) => {
            let runs = runs(target)?;
            AccessibilityAction::SetSelection(TextSelection {
                anchor: TextPosition::new(runs.byte(selection.anchor)?),
                caret: TextPosition::new(runs.byte(selection.focus)?),
            })
        }
        _ => return None,
    };
    Some(AccessibilityActionRequest { target, action })
}
