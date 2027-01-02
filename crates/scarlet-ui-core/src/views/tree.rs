//! Items that contain others, shown below each other and indented.

use super::controls::disclosure::{ARROW, TURN, paint_arrow, turn};
use super::refresh::{self, Refresh};
use super::selection::{Notify, RowSelection, Rows, Selection, Selector, is_command};
use super::selection_keys::Layout;
use super::{LazyVStack, ScrollView, ScrollbarVisibility, motion, style};
use crate::accessibility::{AccessibilityAction, AccessibilityActions, AccessibilityRole};
use crate::animation::AnimatedValue;
use crate::color::ColorPalette;
use crate::element::{Element, LayoutConstraints, RenderElement, RenderObject, UpdateResult};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, Phase, TouchGesture,
};
use crate::geometry::{Point, Rect, Size};
use crate::input_environment::{InteractionMode, current_input_environment};
use crate::renderer::PaintContext;
use crate::state::{Binding, InvalidationKind, Listenable, State};
use crate::view::{View, ViewExt};
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicBool, Ordering};
use core::time::Duration;

const ROW_HEIGHT: f32 = 28.0;
const TOUCH_TARGET: f32 = 44.0;
const EDGE: f32 = 8.0;
const INDENT: f32 = 16.0;
const GAP: f32 = 4.0;
/// Room that the deepest item has at least, before the tree scrolls sideways.
const MIN_CONTENT_WIDTH: f32 = 160.0;

struct Entry<T, K> {
    item: T,
    key: K,
    depth: usize,
    /// Asked for when the item is first shown.
    expandable: Cell<Option<bool>>,
}

/// An item that is not inside of a collapsed one.
struct Node<T, K> {
    entry: Rc<Entry<T, K>>,
    expanded: bool,
}

impl<T, K> Clone for Node<T, K> {
    fn clone(&self) -> Self {
        Self {
            entry: self.entry.clone(),
            expanded: self.expanded,
        }
    }
}

/// The items from the top row down.
struct Nodes<T, K> {
    list: Vec<Node<T, K>>,
    /// The keys that are expanded in it, and others the application knows.
    expanded: BTreeSet<K>,
    deepest: usize,
}

impl<T, K: PartialEq + Clone> Rows<K> for Nodes<T, K> {
    fn count(&self) -> usize {
        self.list.len()
    }

    fn key(&self, row: usize) -> K {
        self.list[row].entry.key.clone()
    }

    fn row_of(&self, key: &K) -> Option<usize> {
        self.list.iter().position(|node| node.entry.key == *key)
    }
}

/// Where the items come from.
struct Source<T, K> {
    key: Rc<dyn Fn(&T) -> K>,
    children: Rc<dyn Fn(&T) -> Vec<T>>,
    expandable: Option<Rc<dyn Fn(&T) -> bool>>,
    row: Rc<dyn Fn(&T) -> Box<dyn View>>,
}

impl<T, K> Clone for Source<T, K> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            children: self.children.clone(),
            expandable: self.expandable.clone(),
            row: self.row.clone(),
        }
    }
}

impl<T, K: Ord + Clone> Source<T, K> {
    /// Append items and what is in those that are expanded. `around` are the
    /// rows of the items that these are in, from the outermost on.
    fn append(&self, items: Vec<T>, around: &mut Vec<usize>, nodes: &mut Nodes<T, K>) {
        let depth = around.len();
        let mut levels = vec![items.into_iter()];
        while let Some(items) = levels.last_mut() {
            let Some(item) = items.next() else {
                levels.pop();
                continue;
            };
            let depth = depth + levels.len() - 1;
            around.truncate(depth);
            let key = (self.key)(&item);
            // An item that is inside of itself would have no end.
            let expanded = nodes.expanded.contains(&key)
                && (around.iter()).all(|row| nodes.list[*row].entry.key != key);
            if expanded {
                around.push(nodes.list.len());
                levels.push((self.children)(&item).into_iter());
            }
            let entry = Rc::new(Entry {
                item,
                key,
                depth,
                expandable: Cell::new(None),
            });
            nodes.push(Node { entry, expanded });
        }
    }

    fn is_expandable(&self, entry: &Entry<T, K>) -> bool {
        entry.expandable.get().unwrap_or_else(|| {
            let expandable = match &self.expandable {
                Some(expandable) => expandable(&entry.item),
                None => !(self.children)(&entry.item).is_empty(),
            };
            entry.expandable.set(Some(expandable));
            expandable
        })
    }
}

impl<T, K> Nodes<T, K> {
    fn new(expanded: BTreeSet<K>) -> Self {
        Self {
            list: Vec::new(),
            expanded,
            deepest: 0,
        }
    }

    fn push(&mut self, node: Node<T, K>) {
        self.deepest = self.deepest.max(node.entry.depth);
        self.list.push(node);
    }

    /// The rows of everything inside of an item.
    fn inside(&self, row: usize) -> core::ops::Range<usize> {
        let depth = self.list[row].entry.depth;
        let after = self.list[row + 1..].iter();
        let count = after.take_while(|node| node.entry.depth > depth).count();
        row + 1..row + 1 + count
    }
}

/// How people use the rows.
struct Options<K> {
    expanded: State<BTreeSet<K>>,
    selection: Selection<K>,
    selecting: Option<State<bool>>,
    activate: Option<Rc<dyn Fn(&K)>>,
    row_height: Option<f32>,
    refresh: Option<Refresh>,
    /// Stable numbers for item keys, assigned as keys are first seen. They
    /// give rows an identity that survives deletions before them.
    key_ids: State<BTreeMap<K, u64>>,
}

/// What a mounted tree remembers and its parts have in common.
struct Shared<T, K> {
    source: Source<T, K>,
    nodes: RefCell<Rc<Nodes<T, K>>>,
    options: Options<K>,
    /// The selected item while the application does not keep it.
    own: State<Option<K>>,
    selector: Selector<K>,
    focused: Notify<bool>,
    reveal: State<Option<(f32, f32)>>,
    viewport_height: Cell<f32>,
    /// The height of the rows as they are now.
    row_height: State<f32>,
    /// How often the items have been arranged.
    arranged: Cell<usize>,
}

fn state<T>(value: T) -> State<T> {
    State::new(value)
}

impl<K: Clone> Clone for Options<K> {
    fn clone(&self) -> Self {
        Self {
            expanded: self.expanded.clone(),
            selection: self.selection.clone(),
            selecting: self.selecting.clone(),
            activate: self.activate.clone(),
            row_height: self.row_height,
            refresh: self.refresh.clone(),
            key_ids: self.key_ids.clone(),
        }
    }
}

impl<K> Options<K> {
    fn wanted_row_height(&self) -> f32 {
        let is_touch = current_input_environment().interaction_mode() == InteractionMode::Touch;
        let default = if is_touch { TOUCH_TARGET } else { ROW_HEIGHT };
        self.row_height.unwrap_or(default)
    }
}

impl<T: 'static, K: Ord + Clone + Send + 'static> Shared<T, K> {
    fn new(source: Source<T, K>, options: Options<K>) -> Self {
        let own = state(None);
        let selection = match &options.selection {
            Selection::None => Selection::One(own.clone()),
            given => given.clone(),
        };
        let row_height = options.wanted_row_height();
        Self {
            source,
            nodes: RefCell::new(Rc::new(Nodes::new(BTreeSet::new()))),
            selector: Selector::new(selection, options.selecting.clone()),
            options,
            own,
            focused: Notify(state(false), InvalidationKind::Paint),
            reveal: state(None),
            viewport_height: Cell::new(0.0),
            row_height: state(row_height),
            arranged: Cell::new(0),
        }
    }

    /// Go on where the previous description of the same tree was.
    fn adopt(&self, old: &Self) {
        // Item numbers must mean the same rows as before, or the scroll
        // anchor and exiting rows would point at other items.
        self.options.key_ids.set(old.options.key_ids.get());
        self.own.set(old.own.get());
        self.focused.0.set(old.focused.0.get());
        self.reveal.set(old.reveal.get());
        self.viewport_height.set(old.viewport_height.get());
        self.selector.adopt(&old.selector);
    }

    fn row_height(&self) -> f32 {
        self.row_height.get()
    }

    /// Start over with other items.
    fn arrange(&self, items: Vec<T>) {
        let mut nodes = Nodes::new(self.options.expanded.get());
        self.source.append(items, &mut Vec::new(), &mut nodes);
        self.nodes.replace(Rc::new(nodes));
        self.arranged.set(self.arranged.get() + 1);
    }

    /// The number assigned to an item key when it was first seen.
    fn stable_key(&self, key: &K) -> crate::view::ViewKey {
        if let Some(id) = self.options.key_ids.with(|ids| ids.get(key).copied()) {
            return crate::view::ViewKey::Value(id);
        }
        let mut assigned = 0;
        self.options.key_ids.update(|ids| {
            assigned = ids.len() as u64;
            ids.entry(key.clone()).or_insert(assigned);
        });
        crate::view::ViewKey::Value(
            self.options
                .key_ids
                .with(|ids| ids.get(key).copied())
                .unwrap_or(assigned),
        )
    }

    /// The items as the application wants them now. Whatever is not in an item
    /// that was expanded or collapsed stays as it is.
    fn nodes(&self) -> Rc<Nodes<T, K>> {
        let old = self.nodes.borrow().clone();
        let expanded = &self.options.expanded;
        if expanded.with(|expanded| *expanded == old.expanded) {
            return old;
        }
        let expanded = expanded.get();
        let changed: BTreeSet<K> = (expanded.symmetric_difference(&old.expanded))
            .cloned()
            .collect();
        let mut nodes = Nodes::new(expanded);
        nodes.list.reserve(old.list.len());
        let mut hidden_below = None;
        // The rows of the items around the current one.
        let mut around = Vec::new();
        for node in &old.list {
            let entry = &node.entry;
            if hidden_below.is_some_and(|depth| entry.depth > depth) {
                continue;
            }
            hidden_below = None;
            around.truncate(entry.depth);
            if node.expanded || changed.contains(&entry.key) {
                around.push(nodes.list.len());
            }
            if !changed.contains(&entry.key) {
                nodes.push(node.clone());
                continue;
            }
            nodes.push(Node {
                entry: entry.clone(),
                expanded: !node.expanded,
            });
            if node.expanded {
                hidden_below = Some(entry.depth);
            } else {
                let inside = (self.source.children)(&entry.item);
                self.source.append(inside, &mut around, &mut nodes);
            }
        }
        let nodes = Rc::new(nodes);
        self.nodes.replace(nodes.clone());
        nodes
    }

    fn set_expanded(&self, nodes: &Nodes<T, K>, row: usize, expanded: bool) {
        let node = &nodes.list[row];
        let entry = &node.entry;
        if node.expanded == expanded || (expanded && !self.source.is_expandable(entry)) {
            return;
        }
        if !expanded {
            self.selector.leave(nodes, nodes.inside(row), row);
        }
        self.options.expanded.update(|keys| {
            if expanded {
                keys.insert(entry.key.clone());
            } else {
                keys.remove(&entry.key);
            }
        });
    }

    /// Open an item, or show and hide what is in it if there is nothing to open.
    fn activate(&self, nodes: &Nodes<T, K>, row: usize) {
        match &self.options.activate {
            Some(activate) => activate(&nodes.list[row].entry.key),
            None => self.set_expanded(nodes, row, !nodes.list[row].expanded),
        }
    }

    fn row_at(&self, nodes: &Nodes<T, K>, y: f32) -> Option<usize> {
        let row = (y / self.row_height()) as usize;
        (y >= 0.0 && row < nodes.list.len()).then_some(row)
    }

    /// Whether a point is on the arrow in front of an item, or as close as a
    /// finger gets.
    fn is_on_arrow(&self, nodes: &Nodes<T, K>, row: usize, x: f32, touch: bool) -> bool {
        let entry = &nodes.list[row].entry;
        let center = indent(entry.depth) + ARROW / 2.0;
        let reach = if touch { TOUCH_TARGET } else { ARROW + GAP } / 2.0;
        (x - center).abs() <= reach && self.source.is_expandable(entry)
    }

    fn press(&self, at: Point, modifiers: KeyModifiers, clicks: u8, touch: bool) {
        let nodes = self.nodes();
        let row = self.row_at(&nodes, at.y);
        if let Some(row) = row {
            if self.is_on_arrow(&nodes, row, at.x, touch) {
                self.set_expanded(&nodes, row, !nodes.list[row].expanded);
                return;
            }
            if clicks == 2 && !self.selector.is_selecting() {
                self.activate(&nodes, row);
                return;
            }
        }
        self.selector.press(&*nodes, row, modifiers);
    }

    fn release(&self, cancelled: bool) -> bool {
        self.selector.release(&*self.nodes(), cancelled)
    }

    fn go_to(&self, nodes: &Nodes<T, K>, row: usize, extend: bool) {
        self.selector.go_to(nodes, row, extend);
        let height = self.row_height();
        let top = row as f32 * height;
        self.reveal.set(Some((top, top + height)));
    }

    fn key(&self, event: KeyEvent) -> bool {
        let KeyEvent::Pressed { keycode, modifiers } = event else {
            return false;
        };
        // Keys come here as well when nothing has the focus.
        if !self.focused.0.get() {
            return false;
        }
        let nodes = self.nodes();
        if self.selector.key(&*nodes, keycode, modifiers) {
            return true;
        }
        if nodes.list.is_empty() || is_command(modifiers) || modifiers.alt {
            return false;
        }
        let current = self.selector.current(&*nodes);
        if let (Some(row), false) = (current, modifiers.shift) {
            let depth = nodes.list[row].entry.depth;
            match keycode {
                KeyCode::Left if nodes.list[row].expanded => {
                    self.set_expanded(&nodes, row, false);
                    return true;
                }
                KeyCode::Left => {
                    let mut before = nodes.list[..row].iter();
                    if let Some(parent) = before.rposition(|node| node.entry.depth < depth) {
                        self.go_to(&nodes, parent, false);
                    }
                    return true;
                }
                KeyCode::Right if !nodes.list[row].expanded => {
                    self.set_expanded(&nodes, row, true);
                    return true;
                }
                KeyCode::Right => {
                    if !nodes.inside(row).is_empty() {
                        self.go_to(&nodes, row + 1, false);
                    }
                    return true;
                }
                KeyCode::Enter => {
                    self.activate(&nodes, row);
                    return true;
                }
                _ => {}
            }
        }
        let layout = Layout {
            count: nodes.list.len(),
            columns: 1,
            page: (self.viewport_height.get() / self.row_height()) as usize,
        };
        let Some(next) = layout.step(current, keycode) else {
            return false;
        };
        self.go_to(&nodes, next, modifiers.shift);
        true
    }
}

fn indent(depth: usize) -> f32 {
    EDGE + depth as f32 * INDENT
}

/// Items that contain others, such as folders and what is in them.
///
/// The arrow in front of an item shows and hides what it contains, and so do
/// the right and left arrow keys. The application gives the outermost items and
/// a function for what is in one of them, which is asked for only once that is
/// to be shown. The state `expanded` holds the keys of the items that are open.
///
/// ```no_run
/// use scarlet_ui_core::prelude::*;
/// use std::collections::BTreeSet;
///
/// #[derive(Clone)]
/// struct Place {
///     name: String,
///     inside: Vec<Place>,
/// }
///
/// # let places: State<Vec<Place>> = State::new(Vec::new());
/// let expanded = State::new(BTreeSet::new());
/// let selected = State::new(None);
/// let tree = TreeView::new(
///     places,
///     |place: &Place| place.name.clone(),
///     expanded,
///     |place| place.inside.clone(),
///     |place| Text::new(place.name.clone()),
/// )
/// .selection(selected);
/// ```
pub struct TreeView<T: Clone + 'static, K: Ord + Clone + Send + 'static> {
    items: State<Vec<T>>,
    shared: Rc<Shared<T, K>>,
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> Clone for TreeView<T, K> {
    /// Another description. Each mounted tree has its own scroll position.
    fn clone(&self) -> Self {
        let (source, options) = (self.shared.source.clone(), self.shared.options.clone());
        Self {
            items: self.items.clone(),
            shared: Rc::new(Shared::new(source, options)),
        }
    }
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> TreeView<T, K> {
    /// `items` are the outermost items and `children` gives those inside of
    /// one. `key` tells them apart and must be different for each in the whole
    /// tree. `row` builds what an item looks like, next to its arrow.
    ///
    /// `children` must be quick. It can start to load what is not there yet and
    /// return nothing: updating `items` asks for everything that is expanded
    /// again. See [`Self::expandable`] for that.
    pub fn new<V: View>(
        items: impl Into<Binding<Vec<T>>>,
        key: impl Fn(&T) -> K + 'static,
        expanded: impl Into<Binding<BTreeSet<K>>>,
        children: impl Fn(&T) -> Vec<T> + 'static,
        row: impl Fn(&T) -> V + 'static,
    ) -> Self {
        let source = Source {
            key: Rc::new(key),
            children: Rc::new(children),
            expandable: None,
            row: Rc::new(move |item| Box::new(row(item))),
        };
        let options = Options {
            expanded: expanded.into().into_state(),
            selection: Selection::None,
            selecting: None,
            activate: None,
            row_height: None,
            refresh: None,
            key_ids: State::new(BTreeMap::new()),
        };
        Self {
            items: items.into().into_state(),
            shared: Rc::new(Shared::new(source, options)),
        }
    }

    fn with(mut self, change: impl FnOnce(&mut Source<T, K>, &mut Options<K>)) -> Self {
        let (mut source, mut options) = (self.shared.source.clone(), self.shared.options.clone());
        change(&mut source, &mut options);
        self.shared = Rc::new(Shared::new(source, options));
        self
    }

    /// Tell whether an item has an arrow, without looking at what is in it.
    /// Otherwise an item that is shown has one if `children` returns any.
    pub fn expandable(self, expandable: impl Fn(&T) -> bool + 'static) -> Self {
        self.with(|source, _| source.expandable = Some(Rc::new(expandable)))
    }

    /// Keep the key of the selected item in a state of the application.
    pub fn selection(self, selected: impl Into<Binding<Option<K>>>) -> Self {
        let selected = selected.into().into_state();
        self.with(|_, options| options.selection = Selection::One(selected))
    }

    /// Let people select any number of items. The state holds their keys.
    pub fn multiple_selection(self, selected: impl Into<Binding<BTreeSet<K>>>) -> Self {
        let selected = selected.into().into_state();
        self.with(|_, options| options.selection = Selection::Many(selected))
    }

    /// While the state is true, a click or a tap adds an item to those selected
    /// with [`Self::multiple_selection`] or removes it, without a modifier key.
    pub fn selecting(self, selecting: impl Into<Binding<bool>>) -> Self {
        let selecting = selecting.into().into_state();
        self.with(|_, options| options.selecting = Some(selecting))
    }

    /// Open an item on a double click, and on Enter when it is selected.
    /// Otherwise these show and hide what is in it.
    pub fn on_activate(self, activate: impl Fn(&K) + 'static) -> Self {
        self.with(|_, options| options.activate = Some(Rc::new(activate)))
    }

    /// Let people refresh the items by pulling the tree down from its top, as
    /// with [`ScrollView::refreshable`](super::ScrollView::refreshable).
    pub fn refreshable(
        self,
        refreshing: impl Into<Binding<bool>>,
        action: impl Fn() + 'static,
    ) -> Self {
        self.with(|_, options| options.refresh = Some(Refresh::new(refreshing, action)))
    }

    /// Set the height of every row. The default is 28, and 44 where people use
    /// their fingers.
    pub fn row_height(self, height: f32) -> Self {
        self.with(|_, options| {
            if height.is_finite() {
                options.row_height = Some(height.max(1.0));
            }
        })
    }
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> View for TreeView<T, K> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| {
                view.shared.arrange(view.items.get());
                TreeRenderObject {
                    shared: view.shared.clone(),
                    size: Size::ZERO,
                }
            },
            |object, view| {
                if !Rc::ptr_eq(&object.shared, &view.shared) {
                    view.shared.adopt(&object.shared);
                    object.shared = view.shared.clone();
                }
                view.shared.arrange(view.items.get());
                // The rows compare themselves.
                UpdateResult::NoChange
            },
            |view| {
                let shared = &view.shared;
                let content = Content {
                    shared: shared.clone(),
                    arranged: shared.arranged.get(),
                };
                let keys = shared.clone();
                vec![refresh::around(
                    shared.options.refresh.as_ref(),
                    |scrolled| {
                        let rows = ScrollView::new(content)
                            .both_axes()
                            .scroll_to_vertical_range_state(shared.reveal.clone())
                            .scrollbar_visibility(ScrollbarVisibility::Automatic)
                            .report_scrolled(scrolled)
                            // Before the scroll view, which has a use for some.
                            .on_key(move |event| keys.key(event))
                            .focusable(shared.focused.0.clone());
                        Box::new(rows)
                    },
                )]
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.items, &self.shared.focused]
    }

    fn content_consumes_safe_area(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Fills the space it is given, and shows whether the keys go to it.
struct TreeRenderObject<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    size: Size,
}

impl<T: 'static, K: Ord + Clone + Send + 'static> RenderObject for TreeRenderObject<T, K> {
    fn fill_width(&self) -> bool {
        true
    }

    fn fill_height(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        // People can have changed to using their fingers.
        let row_height = self.shared.options.wanted_row_height();
        if self.shared.row_height() != row_height {
            self.shared.row_height.set(row_height);
        }
        self.size = constraints.constrain(Size::new(constraints.max_width, constraints.max_height));
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let size = self.layout(constraints);
        if let Some(body) = children.first_mut() {
            body.layout(LayoutConstraints::tight(size.width, size.height));
            body.set_position(Point::ZERO);
        }
        size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) {
        if self.shared.focused.0.get() {
            style::control_focus(ctx, Rect::new(origin, self.size), &ColorPalette::current());
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The rows, at least as large as the visible region.
struct Content<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    arranged: usize,
}

impl<T, K> Clone for Content<T, K> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            arranged: self.arranged,
        }
    }
}

impl<T: 'static, K: Ord + Clone + Send + 'static> View for Content<T, K> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| ContentRenderObject {
                shared: view.shared.clone(),
                enabled: IsEnabled::current(),
                deepest: view.shared.nodes().deepest,
                modifiers: KeyModifiers::empty(),
                size: Size::ZERO,
            },
            |object, view| {
                object.shared = view.shared.clone();
                object.enabled = IsEnabled::current();
                let deepest = view.shared.nodes().deepest;
                if core::mem::replace(&mut object.deepest, deepest) == deepest {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| {
                let shared = view.shared.clone();
                let nodes = shared.nodes();
                let list = LazyVStack::new(nodes.list.len(), shared.row_height(), {
                    let (shared, nodes) = (shared.clone(), nodes.clone());
                    move |row| {
                        let node = nodes.list[row].clone();
                        // The whole row (highlight and arrow included) fades
                        // out when it is removed; appearing is unchanged.
                        Row {
                            selected: RowSelection::new(
                                &shared.selector.selection,
                                &node.entry.key,
                                InvalidationKind::SelfPaint,
                            ),
                            expandable: shared.source.is_expandable(&node.entry),
                            shared: shared.clone(),
                            node,
                        }
                        .transition(crate::animation::Transition::asymmetric(
                            crate::animation::Transition::identity(),
                            crate::animation::Transition::opacity(),
                        ))
                    }
                })
                .item_key({
                    let shared = shared.clone();
                    let nodes = nodes.clone();
                    move |row| shared.stable_key(&nodes.key(row))
                })
                .item_role(AccessibilityRole::TreeItem)
                .selected_items({
                    let (shared, nodes) = (shared.clone(), nodes.clone());
                    move |row| shared.selector.selection.contains(&nodes.key(row))
                })
                .describe_items(move |row, properties| {
                    let node = &nodes.list[row];
                    properties.level = node.entry.depth + 1;
                    // Not the place among all rows, which is no help in a tree.
                    properties.position = None;
                    properties.actions = AccessibilityActions::ACTIVATE;
                    if shared.source.is_expandable(&node.entry) {
                        properties.expanded = Some(node.expanded);
                        properties.actions =
                            (properties.actions).union(AccessibilityActions::EXPAND);
                    }
                });
                vec![Box::new(list)]
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.shared.options.expanded, &self.shared.row_height]
    }

    /// Scrolling to an item or having the focus does not concern the rows.
    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>()).is_some_and(|previous| {
            Rc::ptr_eq(&self.shared, &previous.shared) && self.arranged == previous.arranged
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct ContentRenderObject<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    enabled: bool,
    deepest: usize,
    modifiers: KeyModifiers,
    size: Size,
}

impl<T: 'static, K: Ord + Clone + Send + 'static> RenderObject for ContentRenderObject<T, K> {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let width = if self.deepest == 0 {
            0.0
        } else {
            indent(self.deepest) + ARROW + GAP + MIN_CONTENT_WIDTH
        };
        self.size = Size::new(width.max(constraints.min_width), constraints.min_height);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.layout(constraints);
        if let Some(rows) = children.first_mut() {
            let width = self.size.width;
            let height = rows
                .layout(LayoutConstraints::new(width, width, 0.0, f32::INFINITY))
                .height;
            rows.set_position(Point::ZERO);
            self.size.height = self.size.height.max(height);
        }
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn depends_on_viewport(&self) -> bool {
        true
    }

    fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
        self.shared.viewport_height.set(viewport.size.height);
        false
    }

    fn set_pointer_modifiers(&mut self, modifiers: KeyModifiers) {
        self.modifiers = modifiers;
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !self.enabled || !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }
        match event {
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count,
            }) => {
                let at = Point::new(*x as f32, *y as f32);
                self.shared.press(at, self.modifiers, *click_count, false);
                true
            }
            Event::TouchGesture(TouchGesture::Tap { x, y, .. }) => {
                let at = Point::new(*x as f32, *y as f32);
                self.shared.press(at, KeyModifiers::empty(), 1, true);
                self.shared.release(false);
                true
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                ..
            }) => self.shared.release(false),
            Event::Mouse(MouseEvent::ButtonCancelled { .. }) => self.shared.release(true),
            _ => false,
        }
    }

    fn context_menu_opens(&self, point: Point) {
        let nodes = self.shared.nodes();
        let row = self.shared.row_at(&nodes, point.y);
        if let Some(row) = row.filter(|_| self.enabled) {
            self.shared.selector.prepare_menu(&*nodes, row);
        }
    }

    /// The rows it changed draw themselves again.
    fn event_needs_update(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

struct Row<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    node: Node<T, K>,
    expandable: bool,
    selected: RowSelection<K>,
}

impl<T, K: Clone> Clone for Row<T, K> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            node: self.node.clone(),
            expandable: self.expandable,
            selected: self.selected.clone(),
        }
    }
}

impl<T: 'static, K: Ord + Clone + Send + 'static> View for Row<T, K> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| RowRenderObject {
                shared: view.shared.clone(),
                turn: AnimatedValue::new(turn(view.node.expanded)),
                node: view.node.clone(),
                expandable: view.expandable,
                selected: view.selected.selected.clone(),
                painted: Cell::new(false),
                size: Size::ZERO,
            },
            |object, view| {
                let turn = turn(view.node.expanded);
                let is_same = object.node.entry.key == view.node.entry.key;
                let changed = !is_same
                    || object.node.expanded != view.node.expanded
                    || object.node.entry.depth != view.node.entry.depth
                    || object.expandable != view.expandable;
                if is_same {
                    motion::move_to(&mut object.turn, turn, Some(TURN));
                } else {
                    object.turn = AnimatedValue::new(turn);
                }
                object.shared = view.shared.clone();
                object.node = view.node.clone();
                object.expandable = view.expandable;
                object.selected = view.selected.selected.clone();
                if changed || object.selected.load(Ordering::Relaxed) != object.painted.get() {
                    UpdateResult::Updated
                } else {
                    UpdateResult::NoChange
                }
            },
            |view| vec![(view.shared.source.row)(&view.node.entry.item)],
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.selected]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct RowRenderObject<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    node: Node<T, K>,
    expandable: bool,
    turn: AnimatedValue<f32>,
    selected: Arc<AtomicBool>,
    painted: Cell<bool>,
    size: Size,
}

impl<T: 'static, K: Ord + Clone + Send + 'static> RenderObject for RowRenderObject<T, K> {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(constraints.max_width, constraints.max_height);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let size = self.layout(constraints);
        if let Some(content) = children.first_mut() {
            let left = indent(self.node.entry.depth) + ARROW + GAP;
            let room = (size.width - left - EDGE).max(0.0);
            let taken = content.layout(LayoutConstraints::loose(room, size.height));
            // Whole pixels keep the text sharp.
            let top = libm::roundf((size.height - taken.height) / 2.0);
            content.set_position(Point::new(left, top));
        }
        size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn has_visual_animation(&self) -> bool {
        self.turn.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        motion::advance(&mut self.turn, Some(elapsed))
    }

    fn finish_visual_animation(&mut self) -> bool {
        motion::advance(&mut self.turn, None)
    }

    fn perform_accessibility_action(&mut self, _: u32, action: &AccessibilityAction) -> bool {
        let nodes = self.shared.nodes();
        let Some(row) = nodes.row_of(&self.node.entry.key) else {
            return false;
        };
        match action {
            AccessibilityAction::Activate => {
                (self.shared.selector).choose(&*nodes, row, KeyModifiers::empty());
            }
            AccessibilityAction::Expand => self.shared.set_expanded(&nodes, row, true),
            AccessibilityAction::Collapse => self.shared.set_expanded(&nodes, row, false),
            _ => return false,
        }
        true
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
        let palette = ColorPalette::current();
        let selected = self.selected.load(Ordering::Relaxed);
        self.painted.set(selected);
        if selected {
            let rect = Rect::from_xywh(
                origin.x + 3.0,
                origin.y + 1.0,
                (self.size.width - 6.0).max(0.0),
                (self.size.height - 2.0).max(0.0),
            );
            let color = style::selected_item_tint(palette.primary());
            style::item_highlight(ctx, rect, color);
        }
        if self.expandable {
            let center = Point::new(
                origin.x + indent(self.node.entry.depth) + ARROW / 2.0,
                origin.y + self.size.height / 2.0,
            );
            paint_arrow(ctx, center, self.turn.value(), palette.text_secondary());
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
