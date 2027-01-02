//! Collecting the nodes of a window.

use super::properties::{
    AccessibilityActions, AccessibilityInfo, AccessibilityPart, AccessibilityProperties,
    AccessibilityRole,
};
use crate::element::{Element, ElementId, Space};
use crate::geometry::{Point, Rect, Size};
use crate::views::badge::BadgeRenderObject;
use crate::views::modifiers::{
    AccessibilityChildren, AccessibilityRenderObject, ContextMenuRenderObject,
    FocusableRenderObject, OnClickRenderObject,
};
use crate::views::section_headers::{HeaderLayerElement, WithHeaderRenderObject};
use crate::views::{ItemRenderObject, MarkRenderObject};
use alloc::string::String;
use alloc::vec::Vec;

/// Identity of a node, stable while its element is mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccessibilityId(u64);

/// The part number of the item that holds a row of a virtual list.
const ROW: u32 = u32::MAX;

impl AccessibilityId {
    /// The root of every tree.
    pub const WINDOW: Self = Self(u64::MAX);
    /// The element number of a popup the pipeline draws.
    const POPUP: u32 = u32::MAX;

    /// A node of an element: zero for the element, or the number of a part.
    pub const fn new(element: ElementId, part: u32) -> Self {
        Self((element.get() as u64) << 32 | part as u64)
    }

    pub(crate) const fn popup(part: u32) -> Self {
        Self((Self::POPUP as u64) << 32 | part as u64)
    }

    /// The part of the popup this names, if it does.
    pub(crate) const fn popup_part(self) -> Option<u32> {
        if (self.0 >> 32) as u32 == Self::POPUP && self.0 != Self::WINDOW.0 {
            Some(self.0 as u32)
        } else {
            None
        }
    }

    /// The number a platform API can know the node by.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The node a platform API names. It need not exist.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// One node of a tree.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessibilityNode {
    pub id: AccessibilityId,
    /// Bounds in window coordinates. Content scrolled out of view keeps the
    /// place it would have.
    pub bounds: Rect,
    pub properties: AccessibilityProperties,
    pub children: Vec<AccessibilityId>,
}

impl AccessibilityNode {
    /// For a platform backend.
    pub const fn new(
        id: AccessibilityId,
        bounds: Rect,
        properties: AccessibilityProperties,
        children: Vec<AccessibilityId>,
    ) -> Self {
        Self {
            id,
            bounds,
            properties,
            children,
        }
    }
}

/// The nodes of a window at one moment. The first node is the window, and
/// every node comes before its children.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessibilityTree {
    pub nodes: Vec<AccessibilityNode>,
    /// The node with keyboard focus, or the window.
    pub focus: AccessibilityId,
}

impl AccessibilityTree {
    /// For a platform backend.
    pub const fn new(nodes: Vec<AccessibilityNode>, focus: AccessibilityId) -> Self {
        Self { nodes, focus }
    }

    pub fn node(&self, id: AccessibilityId) -> Option<&AccessibilityNode> {
        self.nodes.iter().find(|node| node.id == id)
    }
}

/// The element that carries out the actions of a node. Modifiers merge nodes,
/// so it need not be the element that names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Performers {
    pub source: (ElementId, u32),
    /// A modifier that supplies the primary action.
    pub activate: Option<ElementId>,
    /// A modifier that supplies increment and decrement.
    pub adjust: Option<ElementId>,
    /// A modifier with a context menu.
    pub menu: Option<ElementId>,
}

pub(crate) struct Collected {
    pub id: AccessibilityId,
    pub bounds: Rect,
    pub properties: AccessibilityProperties,
    pub performers: Performers,
    /// Whether this is one of the items of a selection mark that has not been
    /// counted yet.
    is_choice: bool,
    pub children: Vec<Collected>,
}

impl Collected {
    pub fn new(
        element: ElementId,
        part: u32,
        bounds: Rect,
        properties: AccessibilityProperties,
    ) -> Self {
        Self {
            id: AccessibilityId::new(element, part),
            bounds,
            properties,
            performers: Performers {
                source: (element, part),
                activate: None,
                adjust: None,
                menu: None,
            },
            is_choice: false,
            children: Vec::new(),
        }
    }

    pub fn find(&self, id: AccessibilityId) -> Option<&Collected> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// A container that says nothing itself.
    fn is_transparent(&self) -> bool {
        let properties = &self.properties;
        properties.role == AccessibilityRole::Group
            && properties.label.is_empty()
            && properties.value.is_empty()
            && properties.actions.is_empty()
    }

    /// A picture nobody described, or text without content.
    fn is_silent(&self) -> bool {
        matches!(
            self.properties.role,
            AccessibilityRole::Image | AccessibilityRole::Text
        ) && self.properties.label.is_empty()
            && self.properties.value.is_empty()
            && self.properties.actions.is_empty()
    }
}

/// Call `then` for each item of a selection mark in these nodes that has not
/// been counted. Return how many there are.
fn choices(nodes: &mut [Collected], then: &mut dyn FnMut(&mut Collected)) -> usize {
    let mut count = 0;
    for node in nodes {
        if node.is_choice {
            count += 1;
            then(node);
        }
        count += choices(&mut node.children, then);
    }
    count
}

/// Whether the node is a control. Content can scroll and have a menu as well.
fn is_operable(node: &Collected) -> bool {
    const CONTENT: AccessibilityActions =
        AccessibilityActions::SCROLL.union(AccessibilityActions::SHOW_MENU);
    node.properties.actions.union(CONTENT) != CONTENT
}

/// The number of controls. What a control contains belongs to it.
fn count_operable(nodes: &[Collected]) -> usize {
    nodes
        .iter()
        .map(|node| {
            if is_operable(node) {
                1
            } else {
                count_operable(&node.children)
            }
        })
        .sum()
}

fn take_operable(nodes: &mut Vec<Collected>) -> Option<Collected> {
    if let Some(index) = nodes.iter().position(is_operable) {
        return Some(nodes.remove(index));
    }
    nodes
        .iter_mut()
        .find_map(|node| take_operable(&mut node.children))
}

fn contains(nodes: &[Collected], id: AccessibilityId) -> bool {
    nodes.iter().any(|node| node.find(id).is_some())
}

/// The labels and values of nodes in reading order.
fn describe(nodes: &[Collected], out: &mut String) {
    for node in nodes {
        for text in [&node.properties.label, &node.properties.value] {
            if !text.is_empty() {
                if !out.is_empty() {
                    out.push_str(", ");
                }
                out.push_str(text);
            }
        }
        describe(&node.children, out);
    }
}

fn description(nodes: &[Collected]) -> String {
    let mut text = String::new();
    describe(nodes, &mut text);
    text
}

#[derive(Default)]
pub(crate) struct Collector {
    focus: Option<AccessibilityId>,
    /// The section headers above scrolled content, each with the item that it
    /// is read before.
    headers: Vec<(ElementId, Vec<Collected>)>,
}

impl Collector {
    /// The window with everything mounted in `root`, and the focused node.
    pub fn window(
        root: Option<&dyn Element>,
        size: Size,
        title: String,
    ) -> (Collected, AccessibilityId) {
        let mut collector = Self::default();
        let mut window = Collected::new(
            ElementId::new(0),
            0,
            Rect::new(Point::ZERO, size),
            AccessibilityProperties::new(AccessibilityRole::Window).label(title),
        );
        window.id = AccessibilityId::WINDOW;
        if let Some(root) = root {
            collector.collect(root, Space::WINDOW, &mut window.children);
        }
        let focus = collector
            .focus
            .filter(|focus| contains(&window.children, *focus))
            .unwrap_or(AccessibilityId::WINDOW);
        (window, focus)
    }

    /// Append the nodes of an element. Those of its descendants are appended
    /// directly unless the element is a node itself.
    fn collect(&mut self, element: &dyn Element, around: Space, out: &mut Vec<Collected>) {
        if element.is_leaving() || !element.occupies_layout() {
            return;
        }
        if HeaderLayerElement::of(element).is_some() {
            // Its headers are read with the items below them.
            return;
        }
        let object = element.render_object();
        if object.is_some_and(|object| object.subtree_opacity() <= 0.0) {
            return;
        }
        let modifier = object.and_then(|object| {
            object
                .as_any()
                .downcast_ref::<AccessibilityRenderObject>()
                .map(|object| object.attributes())
        });
        if modifier.is_some_and(|attributes| attributes.hidden) {
            return;
        }

        let id = element.id();
        let space = around.enter(element);
        let window_rect = |rect: Rect| {
            space.to_window(Rect::new(
                Point::new(
                    space.origin.x + rect.origin.x,
                    space.origin.y + rect.origin.y,
                ),
                rect.size,
            ))
        };
        let bounds = window_rect(Rect::new(Point::ZERO, element.bounds().size));
        let start = out.len();
        let info = element.accessibility().unwrap_or_default();
        let AccessibilityInfo {
            properties,
            parts,
            focused_part,
            items,
            front_first,
            visible,
        } = info;
        let bounds = visible.map_or(bounds, window_rect);

        for part in parts {
            Self::collect_part(id, part, &window_rect, out);
        }
        if !modifier.is_some_and(|attributes| attributes.children == AccessibilityChildren::Ignore)
            && !object.is_some_and(|object| object.speaks_for_content())
        {
            let inside = space.children_of(element);
            let around_headers = self.headers.len();
            let layer = element.children().get(1);
            let layer = layer.and_then(|layer| HeaderLayerElement::of(layer.as_ref()));
            if let Some(layer) = layer {
                let inside = inside.enter(layer).children_of(layer);
                for (header, item) in layer.headers() {
                    let mut nodes = Vec::new();
                    self.collect_header(header, inside, &mut nodes);
                    self.headers.push((item, nodes));
                }
            }
            let children = &element.children()[element.modal_start()..];
            let mut item_index = 0usize;
            for index in 0..children.len() {
                let child = &children[if front_first {
                    children.len() - 1 - index
                } else {
                    index
                }];
                // Leaving rows are not items (they would take the index of
                // the row that replaced them).
                if child.is_leaving() {
                    continue;
                }
                let first = out.len();
                let Some(items) = &items else {
                    self.collect(child.as_ref(), inside, out);
                    continue;
                };
                while let Some(header) = (self.headers.iter()).position(|it| it.0 == child.id()) {
                    out.extend(self.headers.remove(header).1);
                }
                let mut child = child;
                let mut inside = inside;
                if let [header, item] = child.children()
                    && let Some(object) = child.render_object()
                    && object.as_any().is::<WithHeaderRenderObject>()
                {
                    // The header is no part of the item.
                    inside = inside.enter(child.as_ref()).children_of(child.as_ref());
                    self.collect_header(header.as_ref(), inside, out);
                    child = item;
                }
                let first = first.max(out.len());
                self.collect(child.as_ref(), inside, out);
                // A row is one item however many nodes it draws.
                let row = items.first + item_index;
                item_index += 1;
                let mut properties = AccessibilityProperties::new(items.role);
                properties.actions = items.actions;
                properties.position = Some((row, items.count));
                properties.selected = items.selected.as_ref().map(|selected| selected(row));
                properties.disabled = items.disabled;
                if let Some(describe) = &items.describe {
                    describe(row, &mut properties);
                }
                let position = child.bounds();
                let row_bounds = inside.to_window(Rect::new(
                    Point::new(
                        inside.origin.x + position.origin.x,
                        inside.origin.y + position.origin.y,
                    ),
                    position.size,
                ));
                let mut item = Collected::new(child.id(), ROW, row_bounds, properties);
                item.children = out.split_off(first);
                out.push(item);
            }
            if layer.is_some() {
                // Those of items that are not there.
                let left = self
                    .headers
                    .split_off(around_headers.min(self.headers.len()));
                out.extend(left.into_iter().flat_map(|(_, nodes)| nodes));
            }
        }

        let own = Collected::new(id, 0, bounds, properties);
        if !own.is_transparent() {
            Self::wrap(own, start, out);
        }

        if let Some(object) = object {
            let any = object.as_any();
            if let Some(click) = any.downcast_ref::<OnClickRenderObject>() {
                let mut button = Collected::new(
                    id,
                    0,
                    bounds,
                    AccessibilityProperties::default()
                        .actions(AccessibilityActions::ACTIVATE)
                        .disabled(!click.is_enabled()),
                );
                if count_operable(&out[start..]) == 0 {
                    // Everything inside is what the button says.
                    button.properties.role = AccessibilityRole::Button;
                    button.properties.label = description(&out[start..]);
                    out.truncate(start);
                }
                Self::wrap(button, start, out);
            } else if let Some(button) = any
                .downcast_ref::<ItemRenderObject>()
                .and_then(ItemRenderObject::button)
            {
                let mut item = Collected::new(id, 0, bounds, button);
                item.properties.label = description(&out[start..]);
                item.is_choice = true;
                out.truncate(start);
                out.push(item);
            } else if any.is::<MarkRenderObject>() {
                let count = choices(&mut out[start..], &mut |_| {});
                let mut index = 0;
                choices(&mut out[start..], &mut |choice| {
                    choice.is_choice = false;
                    choice.properties.position = Some((index, count));
                    index += 1;
                });
            } else if any.is::<ContextMenuRenderObject>()
                || (object.can_be_swiped() && object.context_menu().is_some())
            {
                let node = Self::single(id, bounds, start, out);
                node.performers.menu = Some(id);
                node.properties.actions = node
                    .properties
                    .actions
                    .union(AccessibilityActions::SHOW_MENU);
            } else if let Some(BadgeRenderObject { badge, .. }) = any.downcast_ref()
                && badge.is_shown()
            {
                let node = Self::single(id, bounds, start, out);
                let is_group = !node.children.is_empty();
                let properties = &mut node.properties;
                let is_plain = matches!(
                    properties.role,
                    AccessibilityRole::Group | AccessibilityRole::Image
                );
                if is_plain && properties.label.is_empty() {
                    // Such as an icon, which is left out without a name.
                    if !is_group {
                        properties.role = AccessibilityRole::Text;
                    }
                    properties.label = badge.spoken();
                } else {
                    if !properties.value.is_empty() {
                        properties.value.push_str(", ");
                    }
                    properties.value.push_str(&badge.spoken());
                }
            } else if any
                .downcast_ref::<FocusableRenderObject>()
                .is_some_and(FocusableRenderObject::is_enabled)
            {
                let node = Self::single(id, bounds, start, out);
                node.properties.actions =
                    node.properties.actions.union(AccessibilityActions::FOCUS);
            }
        }
        if let Some(attributes) = modifier {
            self.apply(attributes, id, bounds, start, out);
        }

        if element.wants_keyboard_focus() {
            self.focus = match (focused_part, out.get(start)) {
                (Some(part), _) => Some(AccessibilityId::new(id, part)),
                // A wrapper has the focus of the one node it stands for.
                (None, Some(node)) => Some(node.id),
                (None, None) => None,
            };
        }
    }

    fn collect_header(&mut self, header: &dyn Element, around: Space, out: &mut Vec<Collected>) {
        let start = out.len();
        self.collect(header, around, out);
        if let [node] = &mut out[start..]
            && node.properties.role == AccessibilityRole::Text
        {
            node.properties.role = AccessibilityRole::Heading;
        }
    }

    fn collect_part(
        element: ElementId,
        part: AccessibilityPart,
        window_rect: &dyn Fn(Rect) -> Rect,
        out: &mut Vec<Collected>,
    ) {
        let mut node = Collected::new(
            element,
            part.part,
            window_rect(part.bounds),
            part.properties,
        );
        for child in part.children {
            Self::collect_part(element, child, window_rect, &mut node.children);
        }
        out.push(node);
    }

    /// Put the nodes from `start` on into `node`.
    fn wrap(mut node: Collected, start: usize, out: &mut Vec<Collected>) {
        node.children = out.split_off(start);
        out.push(node);
    }

    /// The one node that stands for everything from `start` on.
    fn single(
        element: ElementId,
        bounds: Rect,
        start: usize,
        out: &mut Vec<Collected>,
    ) -> &mut Collected {
        if out.len() != start + 1 {
            Self::wrap(
                Collected::new(element, 0, bounds, AccessibilityProperties::default()),
                start,
                out,
            );
        }
        &mut out[start]
    }

    fn apply(
        &mut self,
        attributes: &crate::views::modifiers::AccessibilityAttributes,
        element: ElementId,
        bounds: Rect,
        start: usize,
        out: &mut Vec<Collected>,
    ) {
        let was_empty = out.len() == start;
        match attributes.children {
            AccessibilityChildren::Automatic => {}
            AccessibilityChildren::Contain => Self::wrap(
                Collected::new(element, 0, bounds, AccessibilityProperties::default()),
                start,
                out,
            ),
            AccessibilityChildren::Ignore => {
                out.truncate(start);
                out.push(Collected::new(
                    element,
                    0,
                    bounds,
                    AccessibilityProperties::new(AccessibilityRole::Text),
                ));
            }
            AccessibilityChildren::Combine => match count_operable(&out[start..]) {
                0 => {
                    let label = description(&out[start..]);
                    out.truncate(start);
                    out.push(Collected::new(
                        element,
                        0,
                        bounds,
                        AccessibilityProperties::new(AccessibilityRole::Text).label(label),
                    ));
                }
                1 => {
                    // The one control inside speaks for the text around it.
                    let mut rest = out.split_off(start);
                    if let Some(mut node) = take_operable(&mut rest) {
                        let around = description(&rest);
                        if !around.is_empty() {
                            if node.properties.label.is_empty() {
                                node.properties.label = around;
                            } else {
                                node.properties.label =
                                    alloc::format!("{around}, {}", node.properties.label);
                            }
                        }
                        node.bounds = bounds;
                        out.push(node);
                    }
                }
                _ => Self::wrap(
                    Collected::new(element, 0, bounds, AccessibilityProperties::default()),
                    start,
                    out,
                ),
            },
        }

        let node = Self::single(element, bounds, start, out);
        let properties = &mut node.properties;
        if was_empty && properties.role == AccessibilityRole::Group {
            // Something was drawn here that did not describe itself.
            properties.role = AccessibilityRole::Image;
        }
        let plain = matches!(
            properties.role,
            AccessibilityRole::Group | AccessibilityRole::Text | AccessibilityRole::Image
        );
        if attributes.activate.is_some() {
            node.performers.activate = Some(element);
            properties.actions = properties.actions.union(AccessibilityActions::ACTIVATE);
            if plain {
                properties.role = AccessibilityRole::Button;
            }
        }
        if attributes.adjust.is_some() {
            node.performers.adjust = Some(element);
            properties.actions = properties.actions.union(AccessibilityActions::ADJUST);
            if plain {
                properties.role = AccessibilityRole::Slider;
            }
        }
        if let Some(role) = attributes.role {
            properties.role = role;
            if role == AccessibilityRole::Tab {
                // A tab is selected, and not switched on.
                properties.toggled = None;
            }
        }
        if let Some(level) = attributes.heading_level {
            properties.role = AccessibilityRole::Heading;
            properties.heading_level = level;
        }
        if let Some(label) = &attributes.label {
            properties.label.clone_from(label);
        }
        if let Some(value) = &attributes.value {
            properties.value.clone_from(value);
        }
        if let Some(hint) = &attributes.hint {
            properties.hint.clone_from(hint);
        }
        if let Some(selected) = attributes.selected {
            properties.selected = Some(selected);
        }
        if let Some(live) = attributes.live {
            properties.live = live;
        }
    }
}

impl AccessibilityTree {
    pub(crate) fn flatten(window: Collected, focus: AccessibilityId) -> Self {
        /// Append `node` and what is below it, and name it in `siblings`.
        fn append(
            node: Collected,
            siblings: &mut Vec<AccessibilityId>,
            out: &mut Vec<AccessibilityNode>,
        ) {
            if node.is_silent() {
                return;
            }
            if node.is_transparent() {
                for child in node.children {
                    append(child, siblings, out);
                }
                return;
            }
            siblings.push(node.id);
            let index = out.len();
            out.push(AccessibilityNode {
                id: node.id,
                bounds: node.bounds,
                properties: node.properties,
                children: Vec::new(),
            });
            let mut children = Vec::with_capacity(node.children.len());
            for child in node.children {
                append(child, &mut children, out);
            }
            out[index].children = children;
        }
        let mut nodes = Vec::new();
        append(window, &mut Vec::new(), &mut nodes);
        let focus = if nodes.iter().any(|node| node.id == focus) {
            focus
        } else {
            AccessibilityId::WINDOW
        };
        Self { nodes, focus }
    }
}
