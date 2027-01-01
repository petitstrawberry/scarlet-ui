//! Moving the rows of a list by dragging them.
//!
//! The rows make room while one is dragged: whenever it comes above another
//! row, the item moves there. Letting go keeps that, anything else puts the
//! item back.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::Cell;

use crate::element::{Element, LayoutConstraints, RenderElement, RenderObject, UpdateResult};
use crate::geometry::Size;
use crate::os::Mutex;
use crate::state::{Listenable, State, StateId};
use crate::view::{View, ViewExt};
use crate::views::section_headers::HeadersOfList;

/// How much of a row is left in the list while it is dragged.
const LEFT_OPACITY: f32 = 0.35;

type Callback = Rc<dyn Fn(usize, usize)>;

/// What a list with movable rows needs for that.
pub(super) struct Reorder<T: Clone + 'static> {
    pub items: State<Vec<T>>,
    pub selected: State<Option<usize>>,
    pub on_reorder: Option<Callback>,
    /// The sections, which the items stay in.
    pub headers: Option<HeadersOfList>,
    pub known: Rc<Known>,
}

impl<T: Clone + 'static> Clone for Reorder<T> {
    fn clone(&self) -> Self {
        Self {
            items: self.items.clone(),
            selected: self.selected.clone(),
            on_reorder: self.on_reorder.clone(),
            headers: self.headers.clone(),
            known: self.known.clone(),
        }
    }
}

/// The dragged row.
struct Lifted {
    list: StateId,
    from: usize,
    at: Cell<usize>,
    dropped: Cell<bool>,
    /// A drag can outlive the list.
    _known: Rc<Known>,
}

/// What is known of a list beyond its descriptions, which can be made anew at
/// any time during a drag.
struct Record {
    list: StateId,
    /// How many [`Known`] there are.
    uses: usize,
    /// Where the dragged row is now.
    lifted: Option<usize>,
    /// The selection after it went along with its item. That is no reason to
    /// scroll to it.
    followed: Option<usize>,
    /// How often an item was moved.
    moves: usize,
}

static RECORDS: Mutex<Vec<Record>> = Mutex::new(Vec::new());

/// Keeps the record of a list for as long as a description of it is in use.
/// A new description is made before the one that it replaces goes away.
pub(super) struct Known(StateId);

impl Known {
    pub fn new(list: StateId) -> Rc<Self> {
        let mut records = RECORDS.lock();
        match records.iter_mut().find(|record| record.list == list) {
            Some(record) => record.uses += 1,
            None => records.push(Record {
                list,
                uses: 1,
                lifted: None,
                followed: None,
                moves: 0,
            }),
        }
        Rc::new(Self(list))
    }
}

impl Drop for Known {
    fn drop(&mut self) {
        let mut records = RECORDS.lock();
        if let Some(index) = records.iter().position(|record| record.list == self.0) {
            records[index].uses -= 1;
            if records[index].uses == 0 {
                records.swap_remove(index);
            }
        }
    }
}

/// Change the record of a list, if it is still there.
fn change(list: StateId, change: impl FnOnce(&mut Record)) {
    let mut records = RECORDS.lock();
    if let Some(record) = records.iter_mut().find(|record| record.list == list) {
        change(record);
    }
}

/// How often items of the list were moved. What was seen in one place before
/// that can be somewhere else, without a reason to scroll there.
pub(super) fn moves(list: StateId) -> usize {
    let records = RECORDS.lock();
    (records.iter().find(|record| record.list == list)).map_or(0, |record| record.moves)
}

fn lifted(list: StateId) -> Option<usize> {
    let records = RECORDS.lock();
    records.iter().find(|record| record.list == list)?.lifted
}

/// Whether the selection is where it is because its item moved there.
pub(super) fn selection_followed(list: StateId, selected: Option<usize>) -> bool {
    let mut followed = false;
    change(list, |record| {
        followed = selected.is_some() && record.followed == selected;
        if !followed {
            record.followed = None;
        }
    });
    followed
}

/// Where an item is after another went from one place to another.
fn after_move(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

impl<T: Clone + 'static> Reorder<T> {
    /// Move an item and the selection with it.
    fn shift(&self, from: usize, to: usize) -> bool {
        let count = self.items.len();
        if from == to || from >= count || to >= count {
            return false;
        }
        let headers = self.headers.as_ref().and_then(|it| it.borrow().clone());
        if headers.is_some_and(|headers| !headers.section(from, count).contains(&to)) {
            return false;
        }
        self.items.update(|items| {
            let item = items.remove(from);
            items.insert(to, item);
        });
        change(self.items.id(), |record| record.moves += 1);
        if let Some(selected) = self.selected.get() {
            let moved = after_move(selected, from, to);
            if moved != selected {
                self.selected.set(Some(moved));
            }
        }
        true
    }

    /// Move the item to a neighboring place, for the keyboard.
    pub fn step(&self, from: usize, up: bool) -> bool {
        let to = if up {
            from.checked_sub(1)
        } else {
            Some(from + 1)
        };
        let moved = to.is_some_and(|to| self.shift(from, to));
        if let (true, Some(to), Some(callback)) = (moved, to, &self.on_reorder) {
            callback(from, to);
        }
        moved
    }

    fn drag_to(&self, lifted: &Lifted, to: usize) {
        if !self.shift(lifted.at.get(), to) {
            return;
        }
        lifted.at.set(to);
        change(lifted.list, |record| {
            record.lifted = Some(to);
            record.followed = self.selected.get();
        });
    }

    fn drop(&self, lifted: &Lifted) {
        lifted.dropped.set(true);
        let (from, to) = (lifted.from, lifted.at.get());
        if from != to
            && let Some(callback) = &self.on_reorder
        {
            callback(from, to);
        }
    }

    fn set_active(&self, lifted: &Lifted, active: bool) {
        if !active && !lifted.dropped.get() {
            self.drag_to(lifted, lifted.from);
        }
        change(lifted.list, |record| {
            record.lifted = active.then(|| lifted.at.get());
        });
        // Have the rows built again, as one looks different.
        self.items.update(|_| {});
    }

    /// The row at `index`, which can be dragged and makes room for others.
    pub fn row(&self, index: usize, row: impl View + Clone) -> Box<dyn View> {
        let list = self.items.id();
        let payload = Rc::new(Lifted {
            list,
            from: index,
            at: Cell::new(index),
            dropped: Cell::new(false),
            _known: self.known.clone(),
        });
        let (item, dragged) = (self.clone(), payload.clone());
        let source = WholeRow(row)
            .opacity(if lifted(list) == Some(index) {
                LEFT_OPACITY
            } else {
                1.0
            })
            .draggable(payload)
            .row()
            .on_drag(move |active| item.set_active(&dragged, active));
        let (dropped, entered) = (self.clone(), self.clone());
        Box::new(
            source
                .drop_destination(move |lifted: Rc<Lifted>, _| dropped.drop(&lifted))
                .accepts(move |lifted| lifted.list == list)
                .on_enter(move |lifted| entered.drag_to(lifted, index)),
        )
    }

    /// A section header, on which a row can be let go where it already is.
    pub fn header(&self, header: super::list::AnyView) -> Box<dyn View> {
        let list = self.items.id();
        let dropped = self.clone();
        Box::new(
            header
                .drop_destination(move |lifted: Rc<Lifted>, _| dropped.drop(&lifted))
                .accepts(move |lifted| lifted.list == list),
        )
    }

    /// What is around the rows takes them as well, at the end of the list.
    pub fn around(&self, rows: impl View + Clone) -> super::list::AnyView {
        let list = self.items.id();
        let (dropped, entered) = (self.clone(), self.clone());
        super::list::AnyView::new(Box::new(
            rows.drop_destination(move |lifted: Rc<Lifted>, _| dropped.drop(&lifted))
                .accepts(move |lifted| lifted.list == list)
                .on_enter(move |lifted| {
                    entered.drag_to(lifted, entered.items.len().saturating_sub(1));
                }),
        ))
    }
}

/// A row that can be grabbed beside its content as well.
#[derive(Clone)]
struct WholeRow<V: View + Clone>(V);

impl<V: View + Clone> View for WholeRow<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |_| WholeRowRenderObject(Size::ZERO),
            |_, _| UpdateResult::NoChange,
            |view| alloc::vec![Box::new(view.0.clone())],
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.0.listenables()
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.0.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct WholeRowRenderObject(Size);

impl RenderObject for WholeRowRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.0 = constraints.constrain(Size::ZERO);
        self.0
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let content = (children.first_mut()).map_or(Size::ZERO, |child| child.layout(constraints));
        self.0 = constraints.constrain(content);
        self.0
    }

    fn size(&self) -> Size {
        self.0
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Whether anything is known of a list.
#[cfg(test)]
pub(super) fn is_known(list: StateId) -> bool {
    RECORDS.lock().iter().any(|record| record.list == list)
}
