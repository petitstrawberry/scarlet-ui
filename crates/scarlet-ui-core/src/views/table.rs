//! Rows of a collection in columns that can be sorted and resized.

use super::style;
use super::text_fit::shorten;
use super::{LazyVStack, ScrollView, ScrollbarVisibility, Text, TextStyle, Truncation};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRole, ListItems,
};
use crate::color::ColorPalette;
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::event::{
    Event, GesturePhase, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, Phase,
    TouchDragAxis, TouchGesture,
};
use crate::geometry::{Alignment, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{
    Binding, InvalidationKind, Listenable, State, SubscriptionId, generate_state_id,
};
use crate::view::{View, ViewExt};
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};
use core::cmp::Ordering as Order;
use core::sync::atomic::{AtomicBool, Ordering};

const ROW_HEIGHT: f32 = 28.0;
const HEADER_HEIGHT: f32 = 28.0;
const CELL_PADDING: f32 = 10.0;
const MIN_COLUMN_WIDTH: f32 = 48.0;
/// How far from the edge of a column its width can be grabbed.
const EDGE_REACH: f32 = 4.0;
const EDGE_REACH_TOUCH: f32 = 14.0;

/// A column of a [`Table`]: its title, its cells and how they are arranged.
pub struct TableColumn<T: 'static> {
    title: String,
    cell: Rc<dyn Fn(&T) -> Box<dyn View>>,
    compare: Option<Rc<dyn Fn(&T, &T) -> Order>>,
    alignment: Alignment,
    width: Option<f32>,
    min_width: f32,
    resizable: bool,
}

impl<T> Clone for TableColumn<T> {
    fn clone(&self) -> Self {
        Self {
            title: self.title.clone(),
            cell: self.cell.clone(),
            compare: self.compare.clone(),
            alignment: self.alignment,
            width: self.width,
            min_width: self.min_width,
            resizable: self.resizable,
        }
    }
}

impl<T> TableColumn<T> {
    /// A column showing a view for each item. A cell is offered the width of
    /// the column and the height of the row, and is centered vertically.
    pub fn new<V: View>(title: impl Into<String>, cell: impl Fn(&T) -> V + 'static) -> Self {
        Self {
            title: title.into(),
            cell: Rc::new(move |item| Box::new(cell(item))),
            compare: None,
            alignment: Alignment::Leading,
            width: None,
            min_width: MIN_COLUMN_WIDTH,
            resizable: true,
        }
    }

    /// A column showing one line of text for each item, shortened to fit.
    pub fn text<S: Into<String>>(
        title: impl Into<String>,
        text: impl Fn(&T) -> S + 'static,
    ) -> Self {
        Self::new(title, move |item| Text::new(text(item)).line_limit(Some(1)))
    }

    /// Let people sort by this column. Items that compare equal keep the order
    /// they have in the collection.
    pub fn sort_by(mut self, compare: impl Fn(&T, &T) -> Order + 'static) -> Self {
        self.compare = Some(Rc::new(compare));
        self
    }

    /// Let people sort by this column, comparing a value of each item.
    pub fn sort_by_key<K: Ord>(self, key: impl Fn(&T) -> K + 'static) -> Self {
        self.sort_by(move |a, b| key(a).cmp(&key(b)))
    }

    /// Place the title and the cells at the start (the default), in the center
    /// or at the end of the column.
    pub fn alignment(mut self, alignment: Alignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Start with this width. Columns without one share the remaining space.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width.is_finite().then_some(width);
        self
    }

    /// Never get narrower than this. The default is 48.
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = if width.is_finite() {
            width.max(1.0)
        } else {
            1.0
        };
        self
    }

    /// Whether the title and the layout of another description are the same.
    fn looks_like(&self, other: &Self) -> bool {
        self.title == other.title
            && self.compare.is_some() == other.compare.is_some()
            && self.alignment == other.alignment
            && self.width == other.width
            && self.min_width == other.min_width
            && self.resizable == other.resizable
    }

    /// Whether dragging the edge of the title changes the width, as it does
    /// unless turned off.
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
}

/// The column that orders a [`Table`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSort {
    pub column: usize,
    pub descending: bool,
}

impl TableSort {
    pub const fn ascending(column: usize) -> Self {
        Self {
            column,
            descending: false,
        }
    }

    pub const fn descending(column: usize) -> Self {
        Self {
            column,
            descending: true,
        }
    }
}

enum Selection<K> {
    None,
    One(State<Option<K>>),
    Many(State<BTreeSet<K>>),
}

impl<K: Clone> Clone for Selection<K> {
    fn clone(&self) -> Self {
        match self {
            Self::None => Self::None,
            Self::One(state) => Self::One(state.clone()),
            Self::Many(state) => Self::Many(state.clone()),
        }
    }
}

impl<K: Ord + Clone + Send + 'static> Selection<K> {
    fn contains(&self, key: &K) -> bool {
        match self {
            Self::None => false,
            Self::One(state) => state.with(|selected| selected.as_ref() == Some(key)),
            Self::Many(state) => state.with(|selected| selected.contains(key)),
        }
    }

    fn set(&self, keys: impl IntoIterator<Item = K>) {
        let mut keys = keys.into_iter();
        match self {
            Self::None => {}
            Self::One(state) => {
                let next = keys.next();
                if state.with(|selected| *selected != next) {
                    state.set(next);
                }
            }
            Self::Many(state) => {
                let next = keys.collect();
                if state.with(|selected| *selected != next) {
                    state.set(next);
                }
            }
        }
    }

    fn toggle(&self, key: &K) {
        if let Self::Many(state) = self {
            state.update(|selected| {
                if !selected.remove(key) {
                    selected.insert(key.clone());
                }
            });
        } else if self.contains(key) {
            self.set(None);
        } else {
            self.set(Some(key.clone()));
        }
    }
}

/// A state that asks for less than a rebuild when it changes.
#[derive(Clone)]
pub(super) struct Notify<T>(pub(super) State<T>, pub(super) InvalidationKind);

impl<T: 'static> Listenable for Notify<T> {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.0.subscribe_any(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.0.unsubscribe(id)
    }

    fn invalidation_kind(&self) -> InvalidationKind {
        self.1
    }
}

/// The items as they are shown.
struct Rows<T, K> {
    items: Vec<T>,
    keys: Vec<K>,
    /// Indices into `items`, from the top row down.
    order: Vec<usize>,
}

impl<T, K: PartialEq> Rows<T, K> {
    fn key(&self, row: usize) -> &K {
        &self.keys[self.order[row]]
    }

    fn row_of(&self, key: &K) -> Option<usize> {
        self.order.iter().position(|item| self.keys[*item] == *key)
    }
}

/// What a mounted table remembers and its parts have in common.
struct Shared<T, K> {
    rows: RefCell<Rc<Rows<T, K>>>,
    selection: Selection<K>,
    activate: Option<Rc<dyn Fn(&K)>>,
    row_height: f32,
    /// Used while the application does not keep the order.
    sort: State<Option<TableSort>>,
    focused: Notify<bool>,
    scroll_x: Notify<f32>,
    reveal: State<Option<(f32, f32)>>,
    /// Widths chosen by dragging, by column.
    chosen: RefCell<Vec<Option<f32>>>,
    widths: RefCell<Vec<f32>>,
    /// Where the arrow keys go on from, and the other end of a range.
    cursor: RefCell<Option<K>>,
    anchor: RefCell<Option<K>>,
}

fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

impl<T, K: Ord + Clone + Send + 'static> Shared<T, K> {
    fn new(selection: Selection<K>, activate: Option<Rc<dyn Fn(&K)>>, row_height: f32) -> Self {
        Self {
            rows: RefCell::new(Rc::new(Rows {
                items: Vec::new(),
                keys: Vec::new(),
                order: Vec::new(),
            })),
            selection,
            activate,
            row_height,
            sort: state(None),
            focused: Notify(state(false), InvalidationKind::Paint),
            scroll_x: Notify(state(0.0), InvalidationKind::SelfPaint),
            reveal: state(None),
            chosen: RefCell::default(),
            widths: RefCell::default(),
            cursor: RefCell::default(),
            anchor: RefCell::default(),
        }
    }

    /// Go on where the previous description of the same table was.
    fn adopt(&self, old: &Self) {
        self.sort.set(old.sort.get());
        self.focused.0.set(old.focused.0.get());
        self.scroll_x.0.set(old.scroll_x.0.get());
        self.reveal.set(old.reveal.get());
        self.chosen.replace(old.chosen.take());
        self.widths.replace(old.widths.take());
        self.cursor.replace(old.cursor.take());
        self.anchor.replace(old.anchor.take());
    }

    fn total_width(&self) -> f32 {
        self.widths.borrow().iter().sum()
    }

    fn select(&self, row: usize, modifiers: KeyModifiers) {
        let rows = self.rows.borrow().clone();
        let key = rows.key(row);
        let many = matches!(self.selection, Selection::Many(_));
        let anchor = (many && modifiers.shift)
            .then(|| {
                self.anchor
                    .borrow()
                    .as_ref()
                    .and_then(|key| rows.row_of(key))
            })
            .flatten();
        if let Some(anchor) = anchor {
            let range = anchor.min(row)..=anchor.max(row);
            self.selection.set(range.map(|row| rows.key(row).clone()));
        } else {
            self.anchor.replace(Some(key.clone()));
            if modifiers.control || modifiers.super_key {
                self.selection.toggle(key);
            } else {
                self.selection.set(Some(key.clone()));
            }
        }
        self.cursor.replace(Some(key.clone()));
    }

    fn press(&self, y: f32, modifiers: KeyModifiers, clicks: u8) -> bool {
        if matches!(self.selection, Selection::None) && self.activate.is_none() {
            return false;
        }
        let rows = self.rows.borrow().clone();
        let row = (y / self.row_height) as usize;
        if row >= rows.order.len() {
            self.selection.set(None);
        } else if clicks == 2 && self.activate.is_some() {
            self.activate(rows.key(row));
        } else {
            self.select(row, modifiers);
        }
        true
    }

    fn activate(&self, key: &K) {
        if let Some(activate) = &self.activate {
            activate(key);
        }
    }

    fn key(&self, event: KeyEvent) -> bool {
        let KeyEvent::Pressed { keycode, modifiers } = event else {
            return false;
        };
        if matches!(self.selection, Selection::None) {
            return false;
        }
        let rows = self.rows.borrow().clone();
        let Some(last) = rows.order.len().checked_sub(1) else {
            return false;
        };
        // Only as long as it is selected does the cursor mean anything to users.
        let cursor = || {
            let cursor = self.cursor.borrow();
            let selected = cursor.as_ref().filter(|key| self.selection.contains(key));
            selected
                .and_then(|key| rows.row_of(key))
                .or_else(|| (0..=last).find(|row| self.selection.contains(rows.key(*row))))
        };
        let command = modifiers.control || modifiers.super_key;
        match keycode {
            KeyCode::Up | KeyCode::Down if !command && !modifiers.alt => {
                let row = match (cursor(), keycode) {
                    (None, KeyCode::Down) => 0,
                    (None, _) => last,
                    (Some(row), KeyCode::Down) => (row + 1).min(last),
                    (Some(row), _) => row.saturating_sub(1),
                };
                self.select(row, modifiers);
                let top = row as f32 * self.row_height;
                self.reveal.set(Some((top, top + self.row_height)));
                true
            }
            KeyCode::Char('a' | 'A') if command && matches!(self.selection, Selection::Many(_)) => {
                self.selection.set(rows.keys.iter().cloned());
                true
            }
            KeyCode::Enter if self.activate.is_some() => {
                let Some(row) = cursor() else {
                    return false;
                };
                self.activate(rows.key(row));
                true
            }
            _ => false,
        }
    }
}

/// A scrollable table of the items of a collection.
///
/// A click on the title of a sortable column orders the rows by it, and another
/// one reverses them; dragging the edge of a title changes the width of its
/// column. Rows are identified by a key, so what is selected stays selected
/// when the order or the collection changes. Only visible rows have views.
///
/// ```no_run
/// use scarlet_ui_core::prelude::*;
///
/// #[derive(Clone)]
/// struct File {
///     name: String,
///     size: u64,
/// }
///
/// # let files: State<Vec<File>> = State::new(StateId::new(1), Vec::new());
/// let selected = State::new(StateId::new(2), None);
/// let table = Table::new(
///     files,
///     |file: &File| file.name.clone(),
///     [
///         TableColumn::text("Name", |file: &File| file.name.clone())
///             .sort_by_key(|file| file.name.clone()),
///         TableColumn::text("Size", |file: &File| file.size.to_string())
///             .sort_by_key(|file| file.size)
///             .alignment(Alignment::Trailing)
///             .width(90.0),
///     ],
/// )
/// .selection(selected);
/// ```
pub struct Table<T: Clone + 'static, K: Ord + Clone + Send + 'static> {
    items: State<Vec<T>>,
    key: Rc<dyn Fn(&T) -> K>,
    columns: Rc<[TableColumn<T>]>,
    sort: Option<State<Option<TableSort>>>,
    reach_end: Option<super::list_end::ReachEnd>,
    shared: Rc<Shared<T, K>>,
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> Clone for Table<T, K> {
    /// Another description. Each mounted table has its own scroll position,
    /// column widths and order.
    fn clone(&self) -> Self {
        let shared = &self.shared;
        Self {
            items: self.items.clone(),
            key: self.key.clone(),
            columns: self.columns.clone(),
            sort: self.sort.clone(),
            reach_end: self.reach_end.clone(),
            shared: Rc::new(Shared::new(
                shared.selection.clone(),
                shared.activate.clone(),
                shared.row_height,
            )),
        }
    }
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> Table<T, K> {
    /// `key` tells the items apart and must be different for each.
    pub fn new(
        items: impl Into<Binding<Vec<T>>>,
        key: impl Fn(&T) -> K + 'static,
        columns: impl Into<Vec<TableColumn<T>>>,
    ) -> Self {
        Self {
            items: items.into().into_state(),
            key: Rc::new(key),
            columns: columns.into().into(),
            sort: None,
            reach_end: None,
            shared: Rc::new(Shared::new(Selection::None, None, ROW_HEIGHT)),
        }
    }

    fn with_shared(
        mut self,
        change: impl FnOnce(&mut Selection<K>, &mut Option<Rc<dyn Fn(&K)>>, &mut f32),
    ) -> Self {
        let mut selection = self.shared.selection.clone();
        let mut activate = self.shared.activate.clone();
        let mut row_height = self.shared.row_height;
        change(&mut selection, &mut activate, &mut row_height);
        self.shared = Rc::new(Shared::new(selection, activate, row_height));
        self
    }

    /// Let people select one row. The state holds its key.
    pub fn selection(self, selected: impl Into<Binding<Option<K>>>) -> Self {
        let selected = selected.into().into_state();
        self.with_shared(|selection, _, _| *selection = Selection::One(selected))
    }

    /// Let people select any number of rows. The state holds their keys.
    pub fn multiple_selection(self, selected: impl Into<Binding<BTreeSet<K>>>) -> Self {
        let selected = selected.into().into_state();
        self.with_shared(|selection, _, _| *selection = Selection::Many(selected))
    }

    /// Open an item on a double click on its row, and on Enter when selected.
    pub fn on_activate(self, activate: impl Fn(&K) + 'static) -> Self {
        self.with_shared(|_, callback, _| *callback = Some(Rc::new(activate)))
    }

    /// Set the height of every row. The default is 28.
    pub fn row_height(self, height: f32) -> Self {
        self.with_shared(|_, _, value| {
            if height.is_finite() {
                *value = height.max(1.0);
            }
        })
    }

    /// Keep the order in a state of the application, to choose the first one or
    /// to restore it later. `None` is the order of the collection.
    pub fn sort_order(mut self, sort: impl Into<Binding<Option<TableSort>>>) -> Self {
        self.sort = Some(sort.into().into_state());
        self
    }

    /// Call `load` when the end comes near, to add more items to the collection.
    ///
    /// Near means that less than one more viewport is left to scroll.
    /// It is called once for the items that are there, and again when others
    /// have been added and the end is still near, or when it comes near anew.
    /// An empty collection counts as well, so this also loads the first items.
    ///
    /// `load` runs on the UI thread and must not block. It can be called while
    /// it is still loading, so remember that:
    ///
    /// ```no_run
    /// # use scarlet_ui_core::{State, Table, run_on_ui_thread};
    /// # fn fetch(from: usize) -> Vec<String> { Vec::new() }
    /// # fn example(table: Table<String, String>, items: State<Vec<String>>, loading: State<bool>) {
    /// table.on_reach_end(move || {
    ///     if loading.get() {
    ///         return;
    ///     }
    ///     loading.set(true);
    ///     let (items, loading) = (items.clone(), loading.clone());
    ///     std::thread::spawn(move || {
    ///         let more = fetch(items.get().len());
    ///         run_on_ui_thread(move || {
    ///             items.update(|items| items.extend(more));
    ///             loading.set(false);
    ///         });
    ///     });
    /// });
    /// # }
    /// ```
    pub fn on_reach_end(mut self, load: impl Fn() + Send + Sync + 'static) -> Self {
        self.reach_end = Some(alloc::sync::Arc::new(load));
        self
    }

    fn sort_state(&self) -> &State<Option<TableSort>> {
        self.sort.as_ref().unwrap_or(&self.shared.sort)
    }

    /// Take the items over and put them in order.
    fn arrange(&self) {
        let items = self.items.get();
        let mut order: Vec<usize> = (0..items.len()).collect();
        if let Some(sort) = self.sort_state().get()
            && let Some(compare) = self
                .columns
                .get(sort.column)
                .and_then(|column| column.compare.as_ref())
        {
            order.sort_by(|a, b| {
                let order = compare(&items[*a], &items[*b]);
                if sort.descending {
                    order.reverse()
                } else {
                    order
                }
            });
        }
        self.shared.rows.replace(Rc::new(Rows {
            keys: items.iter().map(|item| (self.key)(item)).collect(),
            items,
            order,
        }));
    }

    fn body(&self) -> Box<dyn View> {
        let content = Content {
            shared: self.shared.clone(),
            columns: self.columns.clone(),
            reach_end: self.reach_end.clone(),
        };
        let keys = self.shared.clone();
        Box::new(
            ScrollView::new(content.focusable(self.shared.focused.0.clone()))
                .both_axes()
                .scroll_to_vertical_range_state(self.shared.reveal.clone())
                .scrollbar_visibility(ScrollbarVisibility::Automatic)
                .on_key(move |event| keys.key(event)),
        )
    }
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> View for Table<T, K> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| {
                view.arrange();
                TableRenderObject {
                    columns: view.columns.clone(),
                    sort: view.sort_state().clone(),
                    sorted: view.sort_state().get(),
                    count: view.shared.rows.borrow().order.len(),
                    shared: view.shared.clone(),
                    size: Size::ZERO,
                    hovered: None,
                    pressed: None,
                    resizing: None,
                    widths_changed: false,
                }
            },
            |object, view| {
                if !Rc::ptr_eq(&object.shared, &view.shared) {
                    view.shared.adopt(&object.shared);
                    object.shared = view.shared.clone();
                }
                view.arrange();
                let columns = core::mem::replace(&mut object.columns, view.columns.clone());
                object.sort = view.sort_state().clone();
                let sorted = object.sort.get();
                let count = object.shared.rows.borrow().order.len();
                let same = core::mem::replace(&mut object.sorted, sorted) == sorted
                    && core::mem::replace(&mut object.count, count) == count
                    && columns.len() == object.columns.len()
                    && columns
                        .iter()
                        .zip(object.columns.iter())
                        .all(|(old, new)| old.looks_like(new));
                // The rows compare themselves.
                if same {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| vec![view.body()],
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![
            &self.items,
            self.sort_state(),
            &self.shared.focused,
            &self.shared.scroll_x,
        ]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Header {
    Title(usize),
    /// The trailing edge of a column, which sets its width.
    Edge(usize),
}

struct Resizing {
    column: usize,
    /// From the pointer to the edge.
    grip: f32,
    touch: Option<u64>,
}

/// Draws the titles and handles them. The rows are below, in its child.
struct TableRenderObject<T: 'static, K> {
    columns: Rc<[TableColumn<T>]>,
    sort: State<Option<TableSort>>,
    /// The order and the number of rows at the last update.
    sorted: Option<TableSort>,
    count: usize,
    shared: Rc<Shared<T, K>>,
    size: Size,
    hovered: Option<Header>,
    pressed: Option<usize>,
    resizing: Option<Resizing>,
    /// By the last event.
    widths_changed: bool,
}

impl<T: 'static, K: Ord + Clone + Send + 'static> TableRenderObject<T, K> {
    fn resolve_widths(&self) {
        let mut chosen = self.shared.chosen.borrow_mut();
        chosen.resize(self.columns.len(), None);
        let fixed: Vec<Option<f32>> = self
            .columns
            .iter()
            .zip(chosen.iter())
            .map(|(column, chosen)| {
                let width = chosen.or(column.width)?;
                Some(width.max(column.min_width))
            })
            .collect();
        let mut left = self.size.width - fixed.iter().flatten().sum::<f32>();
        let mut widths: Vec<f32> = fixed.iter().map(|width| width.unwrap_or(0.0)).collect();
        // Columns whose minimum is more than an equal share take that first.
        let mut sharing: Vec<usize> = (0..fixed.len()).filter(|i| fixed[*i].is_none()).collect();
        sharing.sort_by(|a, b| {
            self.columns[*b]
                .min_width
                .total_cmp(&self.columns[*a].min_width)
        });
        for (taken, column) in sharing.iter().enumerate() {
            let share = left / (sharing.len() - taken) as f32;
            widths[*column] = libm::floorf(share).max(self.columns[*column].min_width);
            left -= widths[*column];
        }
        self.shared.widths.replace(widths);
    }

    /// Bounds of the titles, scrolled along with the rows.
    fn titles(&self) -> Vec<Rect> {
        let mut x = -self.shared.scroll_x.0.get();
        let widths = self.shared.widths.borrow();
        let title = |width: &f32| {
            let rect = Rect::from_xywh(x, 0.0, *width, HEADER_HEIGHT);
            x += width;
            rect
        };
        widths.iter().map(title).collect()
    }

    fn header_at(&self, point: Point, reach: f32) -> Option<Header> {
        if !Rect::from_xywh(0.0, 0.0, self.size.width, HEADER_HEIGHT).contains(point) {
            return None;
        }
        let titles = self.titles();
        // The last one first: a column squeezed to nothing can be reopened.
        let edge = (0..titles.len()).rev().find(|column| {
            self.columns[*column].resizable && (point.x - titles[*column].right()).abs() <= reach
        });
        edge.map(Header::Edge).or_else(|| {
            let hit = titles.iter().position(|title| title.contains(point))?;
            Some(Header::Title(hit))
        })
    }

    /// A header part that does something.
    fn control_at(&self, point: Point) -> Option<Header> {
        self.header_at(point, EDGE_REACH).filter(|part| match part {
            Header::Title(column) => self.columns[*column].compare.is_some(),
            Header::Edge(_) => true,
        })
    }

    fn sort_by(&self, column: usize) -> bool {
        if self.columns[column].compare.is_none() {
            return false;
        }
        let descending = self
            .sort
            .get()
            .is_some_and(|sort| sort.column == column && !sort.descending);
        self.sort.set(Some(TableSort { column, descending }));
        true
    }

    fn begin_resizing(&mut self, column: usize, x: f32, touch: Option<u64>) {
        let edge = self.titles()[column].right();
        self.resizing = Some(Resizing {
            column,
            grip: edge - x,
            touch,
        });
    }

    fn resize(&mut self, x: f32) {
        let Some(resizing) = &self.resizing else {
            return;
        };
        let column = resizing.column;
        let start = self.titles()[column].left();
        // Whole pixels keep the text of the columns after it sharp.
        let width = libm::roundf(x + resizing.grip - start).max(self.columns[column].min_width);
        self.set_width(column, Some(width));
    }

    fn set_width(&mut self, column: usize, width: Option<f32>) {
        let mut chosen = self.shared.chosen.borrow_mut();
        if chosen[column] == width {
            return;
        }
        chosen[column] = width;
        self.widths_changed = true;
        if width.is_some() {
            // The edge stays under the pointer only if no column before it
            // takes the space that this one gives.
            let widths = self.shared.widths.borrow();
            for before in 0..column {
                if self.columns[before].width.is_none() {
                    chosen[before].get_or_insert(widths[before]);
                }
            }
        }
    }

    fn handle_mouse(&mut self, event: &MouseEvent) -> bool {
        let point = |x: &i32, y: &i32| Point::new(*x as f32, *y as f32);
        match event {
            MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y } => {
                if self.resizing.is_some() {
                    self.resize(*x as f32);
                    return true;
                }
                let hovered = self.control_at(point(x, y));
                core::mem::replace(&mut self.hovered, hovered) != hovered
            }
            MouseEvent::Exited { .. } if self.resizing.is_none() => self.hovered.take().is_some(),
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count,
            } => match self.control_at(point(x, y)) {
                Some(Header::Edge(column)) if *click_count == 2 => {
                    self.set_width(column, None);
                    true
                }
                Some(Header::Edge(column)) => {
                    self.begin_resizing(column, *x as f32, None);
                    true
                }
                Some(Header::Title(column)) => {
                    self.pressed = Some(column);
                    true
                }
                None => false,
            },
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                if self.resizing.take().is_some() {
                    self.hovered = self.control_at(point(x, y));
                    return true;
                }
                let Some(pressed) = self.pressed.take() else {
                    return false;
                };
                if self.header_at(point(x, y), 0.0) == Some(Header::Title(pressed)) {
                    self.sort_by(pressed);
                }
                true
            }
            MouseEvent::ButtonCancelled { .. } => {
                self.resizing.take().is_some() | self.pressed.take().is_some()
            }
            _ => false,
        }
    }

    fn handle_touch(&mut self, gesture: &TouchGesture) -> bool {
        match gesture {
            TouchGesture::Tap { x, y, .. } => {
                match self.header_at(Point::new(*x as f32, *y as f32), 0.0) {
                    Some(Header::Title(column)) => self.sort_by(column),
                    _ => false,
                }
            }
            TouchGesture::Drag {
                id,
                phase,
                x,
                y,
                delta_x,
                delta_y,
            } => {
                if *phase == GesturePhase::Started && self.resizing.is_none() {
                    let start = Point::new((x - delta_x) as f32, (y - delta_y) as f32);
                    if let Some(Header::Edge(column)) = self.header_at(start, EDGE_REACH_TOUCH) {
                        self.begin_resizing(column, start.x, Some(*id));
                    }
                }
                if self
                    .resizing
                    .as_ref()
                    .is_none_or(|by| by.touch != Some(*id))
                {
                    return false;
                }
                self.resize(*x as f32);
                if !matches!(phase, GesturePhase::Started | GesturePhase::Moved) {
                    self.resizing = None;
                }
                true
            }
            TouchGesture::CancelPress { id } => {
                self.resizing.take_if(|by| by.touch == Some(*id)).is_some()
            }
            _ => false,
        }
    }
}

impl<T: 'static, K: Ord + Clone + Send + 'static> ElementRenderObject for TableRenderObject<T, K> {
    fn fill_width(&self) -> bool {
        true
    }

    fn fill_height(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let extent = |min: f32, max: f32| if max.is_finite() { max.max(min) } else { min };
        self.size = Size::new(
            extent(constraints.min_width, constraints.max_width),
            extent(constraints.min_height, constraints.max_height),
        );
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let size = self.layout(constraints);
        self.resolve_widths();
        if let Some(rows) = children.first_mut() {
            rows.layout(LayoutConstraints::tight(
                size.width,
                (size.height - HEADER_HEIGHT).max(0.0),
            ));
            rows.set_position(Point::new(0.0, HEADER_HEIGHT));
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

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn touch_drag_axis(&self, point: Point) -> Option<TouchDragAxis> {
        matches!(
            self.header_at(point, EDGE_REACH_TOUCH),
            Some(Header::Edge(_))
        )
        .then_some(TouchDragAxis::Horizontal)
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }
        self.widths_changed = false;
        let handled = match event {
            Event::Mouse(event) => self.handle_mouse(event),
            Event::TouchGesture(gesture) => self.handle_touch(gesture),
            _ => false,
        };
        if handled && !self.widths_changed {
            // Only the titles changed, and this has them drawn again.
            self.shared.scroll_x.0.update(|_| {});
        }
        handled
    }

    fn event_needs_update(&self) -> bool {
        self.widths_changed
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let sort = self.sort.get();
        let titles = self
            .columns
            .iter()
            .zip(self.titles())
            .enumerate()
            .map(|(index, (column, bounds))| {
                let mut title = AccessibilityProperties::new(AccessibilityRole::ColumnHeader)
                    .label(column.title.clone());
                if column.compare.is_some() {
                    title.actions = AccessibilityActions::ACTIVATE;
                    title.sorted_descending = sort
                        .filter(|sort| sort.column == index)
                        .map(|sort| sort.descending);
                }
                title.position = Some((index, self.columns.len()));
                AccessibilityPart::new(index as u32 + 1, bounds, title)
            })
            .collect();
        let table = AccessibilityProperties::new(AccessibilityRole::Table);
        Some(AccessibilityInfo::from(table).parts(titles))
    }

    fn perform_accessibility_action(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let column = (part as usize).wrapping_sub(1);
        *action == AccessibilityAction::Activate
            && column < self.columns.len()
            && self.sort_by(column)
    }

    fn self_paint_bounds(&self, origin: Point) -> Option<Rect> {
        let header = Size::new(self.size.width, HEADER_HEIGHT);
        Some(Rect::new(origin, header))
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let palette = ColorPalette::default();
        let header = Rect::from_xywh(origin.x, origin.y, self.size.width, HEADER_HEIGHT);
        let style = TextStyle::Caption;
        let font_size = style.font_size();
        let measure = crate::graphics::TextMeasure::new("", font_size);
        let baseline = style::control_text_y(HEADER_HEIGHT, font_size);
        let sort = self.sort.get();
        let line = |x: f32, inset: f32, width: f32| {
            Rect::from_xywh(x, header.top() + inset, width, HEADER_HEIGHT - 2.0 * inset)
        };

        ctx.push_clip(header);
        for (index, (column, title)) in self.columns.iter().zip(self.titles()).enumerate() {
            let title = Rect::new(
                Point::new(origin.x + title.left(), origin.y + title.top()),
                title.size,
            );
            if title.right() < header.left() || title.left() > header.right() {
                continue;
            }
            if self.hovered == Some(Header::Title(index)) || self.pressed == Some(index) {
                let strength = if self.pressed == Some(index) {
                    0.07
                } else {
                    0.035
                };
                ctx.fill_rect(title, palette.text().with_opacity(strength));
            }
            let sorted = sort.filter(|sort| sort.column == index && column.compare.is_some());
            let arrow = if sorted.is_some() { 14.0 } else { 0.0 };
            let room = (title.size.width - 2.0 * CELL_PADDING - arrow).max(0.0);
            let text = shorten(&column.title, &measure, room, Truncation::Tail);
            let width = measure.size(&text).0 as f32;
            let color = if sorted.is_some() {
                palette.text()
            } else {
                palette.text_secondary()
            };
            // The arrow is on the inner side, so titles line up with the cells.
            let place = column
                .alignment
                .apply(Size::new(room + arrow, 0.0), Size::new(width + arrow, 0.0));
            let left = title.left() + CELL_PADDING + place.x;
            let trailing = matches!(
                column.alignment,
                Alignment::Trailing | Alignment::TopTrailing | Alignment::BottomTrailing
            );
            let text_x = if trailing { left + arrow } else { left };
            ctx.draw_text(
                Point::new(text_x, title.top() + baseline),
                text,
                color,
                font_size,
            );
            if let Some(sort) = sorted {
                let center = Point::new(
                    if trailing {
                        left + 4.0
                    } else {
                        left + width + 10.0
                    },
                    title.center().y,
                );
                let tip = if sort.descending { 2.0 } else { -2.0 };
                let at = |x: f32, y: f32| Point::new(center.x + x, center.y + y);
                ctx.fill_triangle(at(-3.5, -tip), at(3.5, -tip), at(0.0, tip), color);
            }
            let active = self.hovered == Some(Header::Edge(index))
                || self.resizing.as_ref().is_some_and(|by| by.column == index);
            if active {
                ctx.fill_rect(line(title.right() - 1.0, 0.0, 2.0), palette.primary());
            } else if index + 1 < self.columns.len() {
                ctx.fill_rect(line(title.right() - 1.0, 7.0, 1.0), palette.divider());
            }
        }
        ctx.fill_rect(
            Rect::from_xywh(header.left(), header.bottom() - 1.0, header.size.width, 1.0),
            palette.divider(),
        );
        ctx.pop_clip();
        true
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let focused = self.shared.focused.0.get();
        if focused {
            style::control_focus(ctx, Rect::new(origin, self.size), &ColorPalette::default());
        }
        focused
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {}
}

/// The rows, at least as large as the visible region.
struct Content<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    columns: Rc<[TableColumn<T>]>,
    reach_end: Option<super::list_end::ReachEnd>,
}

impl<T, K> Clone for Content<T, K> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            columns: self.columns.clone(),
            reach_end: self.reach_end.clone(),
        }
    }
}

impl<T: 'static, K: Ord + Clone + Send + 'static> View for Content<T, K> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| ContentRenderObject {
                shared: view.shared.clone(),
                modifiers: KeyModifiers::empty(),
                size: Size::ZERO,
            },
            |object, view| {
                object.shared = view.shared.clone();
                UpdateResult::NoChange
            },
            |view| {
                let shared = view.shared.clone();
                let columns = view.columns.clone();
                let rows = shared.rows.borrow().clone();
                let count = rows.order.len();
                let mut list = LazyVStack::new(count, shared.row_height, {
                    let (shared, rows) = (shared.clone(), rows.clone());
                    move |row| Row {
                        selected: RowSelection::new(&shared.selection, rows.key(row)),
                        shared: shared.clone(),
                        rows: rows.clone(),
                        columns: columns.clone(),
                        row,
                    }
                })
                .item_role(AccessibilityRole::Row)
                .reach_end(view.reach_end.clone());
                if !matches!(shared.selection, Selection::None) {
                    list = list.selected_items(move |row| shared.selection.contains(rows.key(row)));
                }
                vec![Box::new(list)]
            },
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct ContentRenderObject<T, K> {
    shared: Rc<Shared<T, K>>,
    modifiers: KeyModifiers,
    size: Size,
}

impl<T: 'static, K: Ord + Clone + Send + 'static> ElementRenderObject
    for ContentRenderObject<T, K>
{
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(
            self.shared.total_width().max(constraints.min_width),
            constraints.min_height,
        );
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

    fn depends_on_viewport(&self) -> bool {
        true
    }

    fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
        // The titles follow horizontal scrolling.
        let scroll_x = &self.shared.scroll_x.0;
        if scroll_x.get() != viewport.left() {
            scroll_x.set(viewport.left());
        }
        false
    }

    fn set_pointer_modifiers(&mut self, modifiers: KeyModifiers) {
        self.modifiers = modifiers;
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }
        match event {
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                y,
                click_count,
                ..
            }) => self.shared.press(*y as f32, self.modifiers, *click_count),
            Event::TouchGesture(TouchGesture::Tap { y, .. }) => {
                self.shared.press(*y as f32, KeyModifiers::empty(), 1)
            }
            _ => false,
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

    fn render(&mut self) {}
}

/// Whether one row is selected. Reports changes to that alone, so a selection
/// repaints the rows it changes and no others.
#[derive(Clone)]
struct RowSelection<K> {
    selection: Selection<K>,
    key: K,
    selected: Arc<AtomicBool>,
}

impl<K: Ord + Clone + Send + 'static> RowSelection<K> {
    fn new(selection: &Selection<K>, key: &K) -> Self {
        Self {
            selection: selection.clone(),
            key: key.clone(),
            selected: Arc::new(AtomicBool::new(selection.contains(key))),
        }
    }
}

impl<K: Ord + Clone + Send + 'static> Listenable for RowSelection<K> {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        let changed = {
            let selected = self.selected.clone();
            move |now: bool| {
                if selected.swap(now, Ordering::Relaxed) != now {
                    callback();
                }
            }
        };
        let key = self.key.clone();
        // The key is only read, in a callback that one thread at a time runs.
        let key = crate::os::Mutex::new(key);
        match &self.selection {
            Selection::None => crate::state::generate_subscription_id(),
            Selection::One(state) => {
                let read = state.downgrade();
                state.subscribe_any(Arc::new(move || {
                    let key = key.lock();
                    if let Some(now) = read.with(|selected| selected.as_ref() == Some(&*key)) {
                        changed(now);
                    }
                }))
            }
            Selection::Many(state) => {
                let read = state.downgrade();
                state.subscribe_any(Arc::new(move || {
                    let key = key.lock();
                    if let Some(now) = read.with(|selected| selected.contains(&*key)) {
                        changed(now);
                    }
                }))
            }
        }
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        match &self.selection {
            Selection::None => false,
            Selection::One(state) => state.unsubscribe(id),
            Selection::Many(state) => state.unsubscribe(id),
        }
    }

    fn invalidation_kind(&self) -> InvalidationKind {
        InvalidationKind::SelfPaint
    }
}

struct Row<T: 'static, K> {
    shared: Rc<Shared<T, K>>,
    rows: Rc<Rows<T, K>>,
    columns: Rc<[TableColumn<T>]>,
    row: usize,
    selected: RowSelection<K>,
}

impl<T, K: Clone> Clone for Row<T, K> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            rows: self.rows.clone(),
            columns: self.columns.clone(),
            row: self.row,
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
                columns: view.columns.clone(),
                row: view.row,
                selected: view.selected.selected.clone(),
                painted: Cell::new(false),
                size: Size::ZERO,
            },
            |object, view| {
                object.shared = view.shared.clone();
                object.columns = view.columns.clone();
                object.row = view.row;
                object.selected = view.selected.selected.clone();
                if object.selected.load(Ordering::Relaxed) == object.painted.get() {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| {
                let item = &view.rows.items[view.rows.order[view.row]];
                view.columns
                    .iter()
                    .map(|column| (column.cell)(item))
                    .collect()
            },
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
    columns: Rc<[TableColumn<T>]>,
    row: usize,
    selected: Arc<AtomicBool>,
    painted: Cell<bool>,
    size: Size,
}

impl<T: 'static, K: Ord + Clone + Send + 'static> ElementRenderObject for RowRenderObject<T, K> {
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
        let widths = self.shared.widths.borrow();
        let mut x = 0.0;
        for ((cell, column), width) in children
            .iter_mut()
            .zip(self.columns.iter())
            .zip(widths.iter())
        {
            let room = Size::new((width - 2.0 * CELL_PADDING).max(0.0), size.height);
            let taken = cell.layout(LayoutConstraints::loose(room.width, room.height));
            let place = column.alignment.apply(room, taken);
            // Whole pixels keep the text sharp.
            cell.set_position(Point::new(
                x + CELL_PADDING + libm::roundf(place.x),
                libm::roundf(place.y),
            ));
            x += width;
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

    /// Each cell is an item of the row.
    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let mut info = AccessibilityInfo::default();
        info.items = Some(ListItems {
            first: 0,
            count: self.columns.len(),
            role: AccessibilityRole::Cell,
            actions: AccessibilityActions::NONE,
            selected: None,
        });
        Some(info)
    }

    fn perform_accessibility_action(&mut self, _: u32, action: &AccessibilityAction) -> bool {
        let activate = *action == AccessibilityAction::Activate;
        if activate {
            self.shared.select(self.row, KeyModifiers::empty());
        }
        activate
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let selected = self.selected.load(Ordering::Relaxed);
        self.painted.set(selected);
        if selected {
            let palette = ColorPalette::default();
            let rect = Rect::from_xywh(
                origin.x + 3.0,
                origin.y + 1.0,
                (self.size.width - 6.0).max(0.0),
                (self.size.height - 2.0).max(0.0),
            );
            let color = style::selected_item_surface(palette.primary(), palette.background());
            style::item_highlight(ctx, rect, color);
        }
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {}
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
