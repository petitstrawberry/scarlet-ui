//! How the built-in controls describe themselves and carry out actions.
//!
//! Their state is split between the View, which has the callbacks, and the
//! render object, which has what is on screen.

use super::ElementId;
use super::render::{
    activate_toggle, choose_option, choose_sidebar_item, close_select, open_select,
    set_slider_value,
};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRange, AccessibilityRole, AccessibilityText,
};
use crate::event::Event;
use crate::geometry::{Point, Rect};
use crate::pipeline::PipelineId;
use crate::views::menu::MenuRenderObject;
use crate::views::navigation::NavigationSidebarRenderObject;
use crate::views::{
    Badge, Button, CanvasRenderObject, DrawingRenderObject, IconView, Image, Menu, MenuAction,
    MenuItem, ProgressView, Select, SelectRenderObject, Slider, SliderRenderObject, Text,
    TextField, TextFieldRenderObject, TextRenderObject, TextView, TextViewRenderObject, Toggle,
    ToggleRenderObject,
};
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

const FOCUS: AccessibilityActions = AccessibilityActions::FOCUS;
const ACTIVATE: AccessibilityActions = AccessibilityActions::ACTIVATE;

/// The button in a search field.
const CLEAR_TEXT: u32 = 1;
/// Parts of a select: its list, then the options.
const SELECT_LIST: u32 = 1;
const SELECT_OPTIONS: u32 = 2;

fn text_properties(
    role: AccessibilityRole,
    document: &crate::views::TextDocument,
    selection: crate::views::TextSelection,
    placeholder: &str,
) -> AccessibilityProperties {
    let mut properties = AccessibilityProperties::new(role)
        .label(placeholder)
        .actions(FOCUS.union(AccessibilityActions::EDIT_TEXT));
    properties.text = Some(AccessibilityText {
        document: document.clone(),
        selection,
    });
    properties
}

/// The items of a menu, whose parts are numbered from one.
pub(crate) fn menu_parts(menu: &MenuRenderObject) -> Vec<AccessibilityPart> {
    menu.items()
        .iter()
        .enumerate()
        .filter(|(_, item)| item.action_value() == MenuAction::Item)
        .map(|(index, item)| {
            let mut properties = AccessibilityProperties::new(AccessibilityRole::MenuItem)
                .label(item.label())
                .disabled(!item.enabled_value())
                .actions(ACTIVATE);
            if item.checked_value() {
                properties.toggled = Some(true);
            }
            let bounds = menu.item_rect(index).unwrap_or(Rect::zero());
            AccessibilityPart::new(index as u32 + 1, bounds, properties)
        })
        .collect()
}

pub(super) fn describe(view: &dyn Any, object: &dyn Any) -> Option<AccessibilityInfo> {
    if let Some(text) = object.downcast_ref::<TextRenderObject>() {
        let heading = view
            .downcast_ref::<Text>()
            .and_then(|text| text.heading_level());
        let mut properties = AccessibilityProperties::new(match heading {
            Some(_) => AccessibilityRole::Heading,
            None => AccessibilityRole::Text,
        })
        .label(text.content());
        properties.heading_level = heading.unwrap_or(0);
        return Some(properties.into());
    }
    if let Some(button) = view.downcast_ref::<Button>() {
        return Some(
            AccessibilityProperties::new(AccessibilityRole::Button)
                .label(button.label())
                .disabled(!button.is_enabled())
                .actions(ACTIVATE.union(FOCUS))
                .into(),
        );
    }
    if view.is::<Image>()
        || view.is::<IconView>()
        || object.is::<CanvasRenderObject>()
        || object.is::<DrawingRenderObject>()
    {
        return Some(AccessibilityProperties::new(AccessibilityRole::Image).into());
    }
    if let (Some(toggle), Some(object)) = (
        view.downcast_ref::<Toggle>(),
        object.downcast_ref::<ToggleRenderObject>(),
    ) {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Switch)
            .disabled(!toggle.is_enabled())
            .actions(ACTIVATE.union(FOCUS));
        properties.toggled = Some(object.get_is_on());
        return Some(properties.into());
    }
    if let (Some(slider), Some(object)) = (
        view.downcast_ref::<Slider>(),
        object.downcast_ref::<SliderRenderObject>(),
    ) {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Slider)
            .disabled(!slider.is_enabled())
            .actions(
                FOCUS
                    .union(AccessibilityActions::ADJUST)
                    .union(AccessibilityActions::SET_VALUE),
            );
        properties.range = Some(AccessibilityRange {
            value: object.get_value(),
            min: slider.get_min(),
            max: slider.get_max(),
            step: slider.keyboard_step(),
        });
        return Some(properties.into());
    }
    if let Some(progress) = view.downcast_ref::<ProgressView>() {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::ProgressIndicator);
        properties.range = Some(AccessibilityRange {
            value: progress.get_value(),
            min: 0.0,
            max: 1.0,
            step: 0.0,
        });
        return Some(properties.into());
    }
    if let (Some(field), Some(object)) = (
        view.downcast_ref::<TextField>(),
        object.downcast_ref::<TextFieldRenderObject>(),
    ) {
        let (document, selection, placeholder) = object.accessibility_text();
        let clear = field.clear_button(object).map(|(label, place)| {
            let button = AccessibilityProperties::new(AccessibilityRole::Button)
                .label(label)
                .actions(ACTIVATE);
            AccessibilityPart::new(CLEAR_TEXT, place, button)
        });
        let info = AccessibilityInfo::from(
            text_properties(
                if field.is_secure() {
                    AccessibilityRole::PasswordField
                } else if field.is_search() {
                    AccessibilityRole::SearchField
                } else {
                    AccessibilityRole::TextField
                },
                document,
                selection,
                placeholder,
            )
            .disabled(!field.is_enabled()),
        );
        return Some(info.parts(clear.into_iter().collect()));
    }
    if let (true, Some(object)) = (
        view.is::<TextView>(),
        object.downcast_ref::<TextViewRenderObject>(),
    ) {
        let (document, selection, placeholder) = object.accessibility_text();
        return Some(
            text_properties(
                AccessibilityRole::TextArea,
                document,
                selection,
                placeholder,
            )
            .into(),
        );
    }
    if let (Some(select), Some(object)) = (
        view.downcast_ref::<Select>(),
        object.downcast_ref::<SelectRenderObject>(),
    ) {
        return Some(describe_select(select, object));
    }
    if let Some(sidebar) = object.downcast_ref::<NavigationSidebarRenderObject>() {
        let selected = sidebar.selected_index().get();
        let tabs = sidebar
            .labels()
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let badge = sidebar.badge(index).map(Badge::spoken).unwrap_or_default();
                AccessibilityPart::new(
                    index as u32 + 1,
                    sidebar.item_rect(index),
                    AccessibilityProperties::new(AccessibilityRole::Tab)
                        .label(label.as_str())
                        .value(badge)
                        .selected(index == selected)
                        .actions(ACTIVATE),
                )
            })
            .collect();
        return Some(
            AccessibilityInfo::from(AccessibilityProperties::new(AccessibilityRole::TabList))
                .parts(tabs),
        );
    }
    if let Some(item) = view.downcast_ref::<MenuItem>() {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::MenuItem)
            .label(item.label())
            .actions(ACTIVATE);
        if item.is_selected() {
            properties.selected = Some(true);
        }
        return Some(properties.into());
    }
    if let (true, Some(menu)) = (view.is::<Menu>(), object.downcast_ref::<MenuRenderObject>()) {
        let mut info =
            AccessibilityInfo::from(AccessibilityProperties::new(AccessibilityRole::Menu))
                .parts(menu_parts(menu));
        info.focused_part = menu.hovered().map(|index| index as u32 + 1);
        return Some(info);
    }
    None
}

fn describe_select(select: &Select, object: &SelectRenderObject) -> AccessibilityInfo {
    let selected = select.selected_index().get();
    let mut properties = AccessibilityProperties::new(AccessibilityRole::ComboBox)
        .value(object.shown_label())
        .disabled(!select.is_enabled() || select.option_count() == 0)
        .actions(FOCUS.union(ACTIVATE).union(AccessibilityActions::EXPAND));
    properties.expanded = Some(object.is_expanded());
    let mut info = AccessibilityInfo::from(properties);
    if object.is_expanded() {
        let mut list = AccessibilityPart::new(
            SELECT_LIST,
            object.popup_rect(),
            AccessibilityProperties::new(AccessibilityRole::ListBox),
        );
        list.children = object
            .options()
            .iter()
            .enumerate()
            .map(|(index, option)| {
                AccessibilityPart::new(
                    SELECT_OPTIONS + index as u32,
                    object.option_rect(index),
                    AccessibilityProperties::new(AccessibilityRole::ListBoxOption)
                        .label(option.as_str())
                        .selected(index == selected)
                        .actions(ACTIVATE),
                )
            })
            .collect();
        info.parts.push(list);
        info.focused_part = Some(match object.hovered_index() {
            Some(index) => SELECT_OPTIONS + index as u32,
            None if select.option_count() == 0 || selected == usize::MAX => 0,
            None => SELECT_OPTIONS + selected.min(select.option_count() - 1) as u32,
        });
    }
    info
}

/// The events by which a platform text service would make the same edit.
fn text_events(
    action: &AccessibilityAction,
    length: usize,
) -> Option<(Option<Event>, Option<&str>)> {
    let selection = |anchor: usize, caret: usize| Event::TextInputSelection {
        cursor_byte: u32::try_from(caret).unwrap_or(u32::MAX),
        anchor_byte: u32::try_from(anchor).unwrap_or(u32::MAX),
    };
    match action {
        AccessibilityAction::SetText(text) => Some((Some(selection(0, length)), Some(text))),
        AccessibilityAction::ReplaceSelection(text) => Some((None, Some(text))),
        AccessibilityAction::SetSelection(range) => {
            Some((Some(selection(range.anchor.byte, range.caret.byte)), None))
        }
        _ => None,
    }
}

/// Carry out an action. `None` means the control is not a built-in one or does
/// not take the action.
pub(super) fn perform(
    view: &dyn Any,
    object: &mut dyn Any,
    pipeline_id: PipelineId,
    id: ElementId,
    part: u32,
    action: &AccessibilityAction,
) -> Option<bool> {
    use crate::clipboard::TextEditAction;
    use AccessibilityAction as Action;

    let repaint = || crate::pipeline::mark_element_needs_paint(pipeline_id, id);
    if let Some(button) = view.downcast_ref::<Button>()
        && *action == Action::Activate
    {
        button.invoke_on_click();
        repaint();
        return Some(true);
    }
    if let Some(item) = view.downcast_ref::<MenuItem>()
        && *action == Action::Activate
    {
        item.invoke_on_click();
        repaint();
        return Some(true);
    }
    if let Some(toggle) = view.downcast_ref::<Toggle>()
        && let Some(object) = object.downcast_mut::<ToggleRenderObject>()
        && *action == Action::Activate
    {
        activate_toggle(toggle, object, pipeline_id, id);
        return Some(true);
    }
    if let Some(slider) = view.downcast_ref::<Slider>()
        && let Some(object) = object.downcast_mut::<SliderRenderObject>()
    {
        let current = slider.get_value().get();
        let value = match action {
            Action::Increment => current + slider.keyboard_step(),
            Action::Decrement => current - slider.keyboard_step(),
            Action::SetValue(value) if value.is_finite() => *value,
            _ => return None,
        };
        let value = value.clamp(slider.get_min(), slider.get_max());
        set_slider_value(object, slider, pipeline_id, id, value);
        return Some(true);
    }
    if let Some(select) = view.downcast_ref::<Select>()
        && let Some(object) = object.downcast_mut::<SelectRenderObject>()
    {
        match action {
            Action::Activate if part >= SELECT_OPTIONS => {
                let index = (part - SELECT_OPTIONS) as usize;
                if index >= select.option_count() {
                    return Some(false);
                }
                choose_option(select, index);
                close_select(select, object);
            }
            Action::Collapse => close_select(select, object),
            Action::Activate if object.is_expanded() => close_select(select, object),
            Action::Activate | Action::Expand if select.option_count() > 0 => {
                open_select(select, object, true);
            }
            _ => return None,
        }
        repaint();
        return Some(true);
    }
    if let Some(sidebar) = object.downcast_mut::<NavigationSidebarRenderObject>()
        && *action == Action::Activate
        && part > 0
    {
        let index = part as usize - 1;
        if index >= sidebar.labels().len() {
            return Some(false);
        }
        choose_sidebar_item(sidebar, index, pipeline_id, id);
        return Some(true);
    }
    if let Some(menu) = object.downcast_mut::<MenuRenderObject>()
        && *action == Action::Activate
        && part > 0
    {
        menu.invoke_item(part as usize - 1);
        repaint();
        return Some(true);
    }

    if let Some(field) = view.downcast_ref::<TextField>()
        && let Some(object) = object.downcast_mut::<TextFieldRenderObject>()
    {
        if part == CLEAR_TEXT && *action == Action::Activate {
            let can_clear = field.clear_button(object).is_some();
            if can_clear {
                field.clear(object);
                repaint();
            }
            return Some(can_clear);
        }
        let (selection, text) = text_events(action, object.accessibility_text().0.len())?;
        let mut done = true;
        if let Some(selection) = selection {
            done &=
                crate::views::text_field::handle_text_field_text_input(field, object, &selection);
        }
        if let Some(text) = text {
            // Inserting nothing would keep the selected text.
            let edit = if text.is_empty() {
                TextEditAction::Cut
            } else {
                TextEditAction::Paste
            };
            done &= crate::views::text_field::apply_text_edit(field, object, edit, Some(text));
        }
        repaint();
        return Some(done);
    }
    if let Some(view) = view.downcast_ref::<TextView>()
        && let Some(object) = object.downcast_mut::<TextViewRenderObject>()
    {
        let (selection, text) = text_events(action, object.accessibility_text().0.len())?;
        let mut done = true;
        if let Some(selection) = selection {
            done &= crate::views::text_view::handle_text_view_text_input(view, object, &selection);
        }
        if let Some(text) = text {
            done &= crate::views::text_view::handle_text_view_text_input(
                view,
                object,
                &Event::TextInputCommit {
                    context_id: 0,
                    serial: 0,
                    text: String::from(text),
                },
            );
        }
        repaint();
        return Some(done);
    }
    None
}

/// The part of a viewport to move by when a page is asked for, so that some
/// of what was visible stays.
const PAGE: f32 = 0.9;

/// The scroll offset an action asks for.
pub(crate) fn scroll_target(
    action: &AccessibilityAction,
    offset: Point,
    viewport: crate::geometry::Size,
) -> Option<Point> {
    let target = match action {
        AccessibilityAction::ScrollTo(target) => *target,
        AccessibilityAction::ScrollPages(pages) => Point::new(
            offset.x + pages.x * viewport.width * PAGE,
            offset.y + pages.y * viewport.height * PAGE,
        ),
        _ => return None,
    };
    (target.x.is_finite() && target.y.is_finite()).then_some(target)
}
