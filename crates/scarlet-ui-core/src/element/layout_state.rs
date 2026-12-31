//! What an element remembers about its last layout, so that later phases of a
//! frame and later layouts can pass over what did not change.

use super::{Element, LayoutConstraints, Offers};
use crate::geometry::{Point, Rect, Size};
use alloc::boxed::Box;
use core::cell::Cell;
use core::ops::Range;
use core::sync::atomic::{AtomicU32, Ordering};

static PASS: AtomicU32 = AtomicU32::new(1);

/// Begin a new pass. Every layout from now on reports at least this number.
pub(crate) fn begin_pass() -> u32 {
    // Zero stands for elements that have had no layout.
    PASS.fetch_add(1, Ordering::Relaxed).wrapping_add(1).max(1)
}

/// Whether a layout happened in or after a pass. Numbers wrap around.
fn since(layout: u32, pass: u32) -> bool {
    layout.wrapping_sub(pass) < u32::MAX / 2
}

/// Whether nothing at or below the element was laid out since a pass began.
/// Paint and scrolling are reported separately.
pub(crate) fn unchanged_since(element: &dyn Element, pass: u32) -> bool {
    element.layout_pass().is_some_and(|last| !since(last, pass))
}

/// Whether at and below the element only sizes and positions can be different
/// since a pass began.
pub(crate) fn same_structure_since(element: &dyn Element, pass: u32) -> bool {
    unchanged_since(element, pass)
        || (element.reported_pass()).is_some_and(|reported| !since(reported, pass))
}

/// Have the next layout reach everything at and below the element, which is then
/// also recorded again.
pub(crate) fn invalidate_subtree(element: &mut dyn Element) {
    element.invalidate_layout();
    for child in element.visit_children_mut() {
        invalidate_subtree(child.as_mut());
    }
}

pub(crate) struct LayoutState {
    pub constraints: Option<LayoutConstraints>,
    offers: Offers,
    /// The pass of the last layout.
    pass: u32,
    /// Whether nothing below was reported as changed since that layout.
    valid: bool,
    /// Whether all changes are reported, so that a valid layout can be kept.
    reports: bool,
    /// Whether the last layout changed nothing but sizes and positions.
    plain: bool,
    /// The pass of the last report.
    reported: u32,
    /// Changes with each report, and each layout that is not plain.
    serial: u32,
    /// The revision of an answer of [`Self::keeps_hits_inside`], and that answer.
    hits: Cell<(usize, bool)>,
    /// The revision of what is known of the places of the children, and that.
    order: Cell<(usize, Order)>,
}

/// Along which axis each child starts and ends no earlier than the one before.
#[derive(Clone, Copy)]
enum Order {
    None,
    Rows,
    Columns,
}

impl Order {
    fn of(children: &[Box<dyn Element>]) -> Self {
        let mut before: Option<Rect> = None;
        let (mut rows, mut columns) = (true, true);
        for child in children {
            let next = child.bounds();
            if let Some(before) = before {
                rows &= before.top() <= next.top() && before.bottom() <= next.bottom();
                columns &= before.left() <= next.left() && before.right() <= next.right();
                if !rows && !columns {
                    return Self::None;
                }
            }
            before = Some(next);
        }
        if rows { Self::Rows } else { Self::Columns }
    }
}

impl LayoutState {
    pub const fn new() -> Self {
        Self {
            constraints: None,
            offers: Offers::None,
            pass: 0,
            valid: false,
            reports: false,
            plain: false,
            reported: 0,
            serial: 0,
            hits: Cell::new((0, false)),
            order: Cell::new((0, Order::None)),
        }
    }

    /// The parent is about to lay this element out.
    pub fn begin(&mut self) {
        self.offers = Offers::None;
    }

    pub fn was_offered_repeatedly(&self) -> bool {
        self.offers == Offers::Several
    }

    pub fn invalidate(&mut self) {
        self.valid = false;
        self.reported = PASS.load(Ordering::Relaxed);
        self.serial = self.serial.wrapping_add(1);
    }

    pub fn set_reports_changes(&mut self, reports: bool) {
        self.reports = reports;
    }

    pub fn reports_changes(&self) -> bool {
        self.reports
    }

    /// The pass of the last layout while it is valid.
    pub fn valid_pass(&self) -> Option<u32> {
        self.valid.then_some(self.pass)
    }

    /// Stays the same as long as nothing below was reported, or laid out with
    /// other effects than sizes and positions. `None` if that is not certain.
    pub fn structure(&self) -> Option<u32> {
        (self.valid && self.reports).then_some(self.serial)
    }

    /// The constraints of the last layout, if it can be kept for them.
    pub fn reusable(&self) -> Option<LayoutConstraints> {
        self.constraints.filter(|_| self.valid && self.reports)
    }

    /// The last layout is also the one for these constraints.
    pub fn keep(&mut self, constraints: LayoutConstraints) {
        self.constraints = Some(constraints);
    }

    /// Note an offer, before it is answered.
    pub fn offer(&mut self, constraints: LayoutConstraints) {
        self.offers = self.offers.with(self.constraints, constraints);
    }

    /// A layout begins.
    pub fn start(&mut self, constraints: LayoutConstraints) {
        self.constraints = Some(constraints);
        self.pass = PASS.load(Ordering::Relaxed);
        self.valid = false;
        if !self.plain {
            self.serial = self.serial.wrapping_add(1);
        }
    }

    /// The layout is done, and asking again would give the same.
    pub fn finish(&mut self, plain: bool) {
        self.valid = true;
        if self.plain != plain {
            self.plain = plain;
            self.serial = self.serial.wrapping_add(1);
        }
    }

    pub fn is_plain(&self) -> bool {
        self.valid && self.plain
    }

    /// Whether only what is inside of the bounds of the element can be hit. The
    /// answer holds until the next layout of anything.
    pub fn keeps_hits_inside(&self, size: Size, children: &[Box<dyn Element>]) -> bool {
        // Plain layouts have no transforms, and what they consist of cannot be
        // hit outside of its own bounds.
        if !self.is_plain() {
            return false;
        }
        let revision = super::layout_revision();
        let (known, answer) = self.hits.get();
        if known == revision {
            return answer;
        }
        let bounds = Rect::new(Point::ZERO, size);
        let answer = (children.iter())
            .all(|child| bounds.encloses(&child.bounds()) && child.keeps_hits_inside());
        self.hits.set((revision, answer));
        answer
    }

    /// The range outside of which no child has bounds that touch `area`.
    pub fn children_near(&self, area: Rect, children: &[Box<dyn Element>]) -> Range<usize> {
        const FEW: usize = 16;
        if children.len() < FEW || !self.valid {
            return 0..children.len();
        }
        let revision = super::layout_revision();
        let (known, mut order) = self.order.get();
        if known != revision {
            order = Order::of(children);
            self.order.set((revision, order));
        }
        let (before, after): (fn(&Rect, &Rect) -> bool, fn(&Rect, &Rect) -> bool) = match order {
            Order::None => return 0..children.len(),
            Order::Rows => (
                |child, area| child.bottom() < area.top(),
                |child, area| child.top() <= area.bottom(),
            ),
            Order::Columns => (
                |child, area| child.right() < area.left(),
                |child, area| child.left() <= area.right(),
            ),
        };
        let start = children.partition_point(|child| before(&child.bounds(), &area));
        let end = children.partition_point(|child| after(&child.bounds(), &area));
        start..end.max(start)
    }

    /// The pass of the last report, while layouts are plain.
    pub fn reported_pass(&self) -> Option<u32> {
        self.is_plain().then_some(self.reported)
    }
}
