//! Which items of a collection are selected, and how clicks and keys change it.

use crate::event::{KeyCode, KeyModifiers};
use crate::state::{InvalidationKind, Listenable, State, SubscriptionId};
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicBool, Ordering};

/// The selection of a collection whose items are identified by a key.
pub(super) enum Selection<K> {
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
    pub fn contains(&self, key: &K) -> bool {
        match self {
            Self::None => false,
            Self::One(state) => state.with(|selected| selected.as_ref() == Some(key)),
            Self::Many(state) => state.with(|selected| selected.contains(key)),
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub fn is_many(&self) -> bool {
        matches!(self, Self::Many(_))
    }

    /// The number of keys, whether their items are there or not.
    fn len(&self) -> usize {
        match self {
            Self::None => 0,
            Self::One(state) => state.with(|selected| selected.is_some() as usize),
            Self::Many(state) => state.with(BTreeSet::len),
        }
    }

    pub fn set(&self, keys: impl IntoIterator<Item = K>) {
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

/// The items in the order they are shown.
pub(super) trait Rows<K> {
    fn count(&self) -> usize;
    fn key(&self, row: usize) -> K;
    fn row_of(&self, key: &K) -> Option<usize>;
}

pub(super) fn is_command(modifiers: KeyModifiers) -> bool {
    modifiers.control || modifiers.super_key
}

/// Changes a selection, and remembers what is needed for the next change.
pub(super) struct Selector<K> {
    pub selection: Selection<K>,
    /// Whether a plain click or tap adds an item or removes it.
    pub selecting: Option<State<bool>>,
    /// Where the arrow keys go on from, and the other end of a range.
    cursor: RefCell<Option<K>>,
    anchor: RefCell<Option<K>>,
    /// Whether people took the anchor itself out of the selection, from where a
    /// range can still go on.
    anchor_is_out: Cell<bool>,
    /// The selected row that was pressed. It could be dragged with the others,
    /// so they stay selected until the release.
    pressed: Cell<Option<usize>>,
}

impl<K: Ord + Clone + Send + 'static> Selector<K> {
    pub fn new(selection: Selection<K>, selecting: Option<State<bool>>) -> Self {
        Self {
            selection,
            selecting,
            cursor: RefCell::default(),
            anchor: RefCell::default(),
            anchor_is_out: Cell::default(),
            pressed: Cell::default(),
        }
    }

    /// Go on where the previous description of the same collection was.
    pub fn adopt(&self, old: &Self) {
        self.cursor.replace(old.cursor.take());
        self.anchor.replace(old.anchor.take());
        self.anchor_is_out.set(old.anchor_is_out.get());
        self.pressed.set(old.pressed.take());
    }

    pub fn is_selecting(&self) -> bool {
        self.selection.is_many() && self.selecting.as_ref().is_some_and(State::get)
    }

    /// Select a row the way a click with these modifier keys does.
    pub fn choose(&self, rows: &dyn Rows<K>, row: usize, modifiers: KeyModifiers) {
        let toggles = is_command(modifiers) || self.is_selecting();
        self.choose_as(rows, row, modifiers.shift, toggles);
    }

    /// Select a row the way an arrow key does that goes there. While each click
    /// adds an item, so does each step, and what was chosen before stays.
    pub fn go_to(&self, rows: &dyn Rows<K>, row: usize, extend: bool) {
        if extend || !self.is_selecting() {
            self.choose_as(rows, row, extend, false);
            return;
        }
        let key = rows.key(row);
        if !self.selection.contains(&key) {
            self.selection.toggle(&key);
        }
        self.anchor.replace(Some(key.clone()));
        self.anchor_is_out.set(false);
        self.cursor.replace(Some(key));
    }

    fn select_only(&self, rows: &dyn Rows<K>, row: usize) {
        self.choose_as(rows, row, false, false);
    }

    fn choose_as(&self, rows: &dyn Rows<K>, row: usize, extend: bool, toggle: bool) {
        let key = rows.key(row);
        let anchor = (self.selection.is_many() && extend)
            .then(|| self.range_start(rows))
            .flatten();
        if let Some(anchor) = anchor {
            let range = anchor.min(row)..=anchor.max(row);
            self.selection.set(range.map(|row| rows.key(row)));
        } else {
            self.anchor.replace(Some(key.clone()));
            if toggle {
                self.selection.toggle(&key);
            } else {
                self.selection.set(Some(key.clone()));
            }
            self.anchor_is_out.set(!self.selection.contains(&key));
        }
        self.cursor.replace(Some(key));
    }

    /// The other end of a range. The application can have changed the selection,
    /// and then it is one of the items that are selected now.
    fn range_start(&self, rows: &dyn Rows<K>) -> Option<usize> {
        let anchor = (self.anchor.borrow().clone())
            .filter(|key| self.anchor_is_out.get() || self.selection.contains(key));
        let row = anchor.and_then(|key| rows.row_of(&key));
        row.or_else(|| {
            let row = self.current(rows)?;
            self.anchor.replace(Some(rows.key(row)));
            self.anchor_is_out.set(false);
            Some(row)
        })
    }

    /// Select nothing, and begin anew.
    fn clear(&self) {
        self.anchor.take();
        self.anchor_is_out.set(false);
        self.selection.set(None);
    }

    /// Take a press of the mouse on a row, or below the last one.
    pub fn press(&self, rows: &dyn Rows<K>, row: Option<usize>, modifiers: KeyModifiers) {
        self.pressed.set(None);
        let plain = !modifiers.shift && !is_command(modifiers) && !self.is_selecting();
        let Some(row) = row else {
            if plain {
                self.clear();
            }
            return;
        };
        if plain && self.selection.len() > 1 && self.selection.contains(&rows.key(row)) {
            self.pressed.set(Some(row));
        } else {
            self.choose(rows, row, modifiers);
        }
    }

    /// Return whether the press is over, or turned into something else.
    pub fn release(&self, rows: &dyn Rows<K>, cancelled: bool) -> bool {
        let Some(row) = self.pressed.take() else {
            return false;
        };
        if !cancelled && row < rows.count() {
            self.select_only(rows, row);
        }
        true
    }

    /// Have a menu that opens on a row be about that row, or about everything
    /// that is selected if the row is.
    pub fn prepare_menu(&self, rows: &dyn Rows<K>, row: usize) {
        if !self.selection.contains(&rows.key(row)) {
            self.select_only(rows, row);
        }
    }

    /// Have `row` stand for the selected ones among some that are going to be
    /// hidden.
    pub fn leave(&self, rows: &dyn Rows<K>, hidden: core::ops::Range<usize>, row: usize) {
        let mut hidden = hidden.map(|row| rows.key(row));
        match &self.selection {
            Selection::Many(state) => {
                let hidden: BTreeSet<K> =
                    state.with(|selected| hidden.filter(|key| selected.contains(key)).collect());
                if hidden.is_empty() {
                    return;
                }
                let key = rows.key(row);
                state.update(|selected| {
                    selected.retain(|key| !hidden.contains(key));
                    selected.insert(key.clone());
                });
                self.anchor.replace(Some(key.clone()));
                self.anchor_is_out.set(false);
                self.cursor.replace(Some(key));
            }
            selection if hidden.any(|key| selection.contains(&key)) => {
                self.select_only(rows, row);
            }
            _ => {}
        }
    }

    /// The row that the arrow keys go on from. Only as long as it is selected
    /// does it mean anything to people.
    pub fn current(&self, rows: &dyn Rows<K>) -> Option<usize> {
        let cursor = self.cursor.borrow();
        let selected = (cursor.as_ref()).filter(|key| self.selection.contains(key));
        if let Some(row) = selected.and_then(|key| rows.row_of(key)) {
            return Some(row);
        }
        match &self.selection {
            Selection::None => None,
            Selection::One(state) => rows.row_of(&state.with(Clone::clone)?),
            Selection::Many(state) => state.with(|selected| {
                if selected.is_empty() {
                    return None;
                }
                (0..rows.count()).find(|row| selected.contains(&rows.key(*row)))
            }),
        }
    }

    /// Take the keys that are about all items: Escape selects none, and A with
    /// Command or Ctrl every one.
    pub fn key(&self, rows: &dyn Rows<K>, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
        if !self.selection.is_many() || modifiers.alt {
            return false;
        }
        match keycode {
            KeyCode::Char('a' | 'A') if is_command(modifiers) => {
                self.selection
                    .set((0..rows.count()).map(|row| rows.key(row)));
                true
            }
            // With nothing selected, it means something to what is around.
            KeyCode::Escape if modifiers == KeyModifiers::empty() && self.selection.len() > 0 => {
                self.clear();
                true
            }
            _ => false,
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

/// Whether one row is selected. Reports changes to that alone, so a selection
/// concerns the rows it changes and no others.
#[derive(Clone)]
pub(super) struct RowSelection<K> {
    selection: Selection<K>,
    key: K,
    pub selected: Arc<AtomicBool>,
    kind: InvalidationKind,
}

impl<K: Ord + Clone + Send + 'static> RowSelection<K> {
    pub fn new(selection: &Selection<K>, key: &K, kind: InvalidationKind) -> Self {
        Self {
            selection: selection.clone(),
            key: key.clone(),
            selected: Arc::new(AtomicBool::new(selection.contains(key))),
            kind,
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
        self.kind
    }
}
