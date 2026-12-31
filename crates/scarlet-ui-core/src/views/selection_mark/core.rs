//! The mark of the chosen one of several items: how it moves, how it is held,
//! and how it is drawn.
//!
//! This knows no views and no pointers. Whoever draws the items tells where they
//! are and which one was pressed.

use crate::color::Color;
use crate::environment::EnvironmentKey;
use crate::geometry::{Offset, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::system_preferences::ReduceMotion;
use crate::views::reaction::{self, Mark, Press, Slide, Span};
use alloc::vec::Vec;
use core::cell::Cell;
use core::time::Duration;

/// Where the items are, in the coordinates of whoever draws the mark.
pub(crate) trait Places {
    fn count(&self) -> usize;
    fn place(&self, index: usize) -> Rect;
    /// Whether the item can be chosen. The mark passes over the others.
    fn is_enabled(&self, _index: usize) -> bool {
        true
    }
}

impl Places for [Rect] {
    fn count(&self) -> usize {
        self.len()
    }

    fn place(&self, index: usize) -> Rect {
        self[index]
    }
}

/// Where one item is, and whether it can be chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub rect: Rect,
    pub enabled: bool,
}

impl Places for [Place] {
    fn count(&self) -> usize {
        self.len()
    }

    fn place(&self, index: usize) -> Rect {
        self[index].rect
    }

    fn is_enabled(&self, index: usize) -> bool {
        self[index].enabled
    }
}

/// Cells of the same size side by side.
pub(crate) struct Cells {
    pub first: Rect,
    pub count: usize,
}

impl Places for Cells {
    fn count(&self) -> usize {
        self.count
    }

    fn place(&self, index: usize) -> Rect {
        let Size { width, height } = self.first.size;
        let left = self.first.left() + index as f32 * width;
        Rect::from_xywh(left, self.first.top(), width, height)
    }
}

/// How a mark looks, apart from its motion.
pub(crate) struct Look {
    /// Its color at rest.
    pub fill: Color,
    /// What the drop that it becomes is colored with, and the light below it.
    pub gel: Color,
    /// Its corners at rest.
    pub radius: f32,
    /// How much smaller than its item it is at rest, on each side.
    pub inset: Size,
    /// How much larger than at rest it is while it is held, both sides together.
    pub growth: Size,
    /// How strong the glass and the shadow of the lens are.
    pub strength: f32,
}

/// The mark at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub rect: Rect,
    pub radius: f32,
    /// 0 at rest and 1 while it is held.
    pub lift: f32,
    tone: f32,
    /// How much of it there is. Less than 1 only where nothing is chosen.
    presence: f32,
}

/// Points that a mark goes beyond the line between two rows of items before it
/// changes to the other one.
const HYSTERESIS: f32 = 4.0;
/// What a wide item gives way across when the mark is stretched is that of
/// something this much wider than high. Otherwise its ends would fly about.
const WIDEST_SQUEEZE: f32 = 1.5;
/// The same for one that is drawn out along a row.
const WIDEST_STRETCH: f32 = 3.0;

/// Items that a mark can slide between.
struct Lane {
    /// Whether they are below each other.
    is_column: bool,
    /// In the order along the lane.
    items: Vec<usize>,
}

impl Lane {
    fn along(&self, rect: Rect) -> Span {
        if self.is_column {
            Span::along(rect)
        } else {
            Span::across(rect)
        }
    }

    /// The middle and the size in the other direction.
    fn across(&self, rect: Rect) -> Span {
        if self.is_column {
            Span::across(rect)
        } else {
            Span::along(rect)
        }
    }

    fn position(&self, at: Point) -> f32 {
        if self.is_column { at.y } else { at.x }
    }

    /// The item that a point along the lane belongs to. The space between two of
    /// them is divided in the middle.
    fn nearest(&self, places: &(impl Places + ?Sized), at: f32) -> usize {
        let span = |index: usize| self.along(places.place(index));
        let is_past = |pair: &&[usize]| {
            let (before, after) = (span(pair[0]), span(pair[1]));
            let end = before.center + before.length * 0.5;
            let start = after.center - after.length * 0.5;
            at >= (end + start) * 0.5
        };
        let passed = self.items.windows(2).take_while(is_past).count();
        self.items[passed]
    }

    /// Where the mark goes for a pointer at `at`: exactly there, but not beyond
    /// the first and the last middle.
    fn target(&self, places: &(impl Places + ?Sized), at: f32) -> Span {
        let center = |index: Option<&usize>| {
            index.map_or(at, |index| self.along(places.place(*index)).center)
        };
        let first = center(self.items.first());
        let last = center(self.items.last()).max(first);
        Span {
            center: at.clamp(first, last),
            length: self.along(places.place(self.nearest(places, at))).length,
        }
    }

    /// The middle and the size across for a mark with its middle at `center`,
    /// between those of the two items around it.
    fn across_at(&self, places: &(impl Places + ?Sized), center: f32) -> Span {
        let middle = |index: usize| self.along(places.place(index)).center;
        let next = (self.items.iter()).position(|index| middle(*index) >= center);
        let next = next.unwrap_or(self.items.len() - 1);
        let after = self.across(places.place(self.items[next]));
        let Some(before) = next.checked_sub(1).map(|index| self.items[index]) else {
            return after;
        };
        let (from, to) = (middle(before), middle(self.items[next]));
        let before = self.across(places.place(before));
        if center >= to || to <= from || before == after {
            return after;
        }
        let share = (center - from) / (to - from);
        let between = |a: f32, b: f32| a + (b - a) * share;
        Span {
            center: between(before.center, after.center),
            length: between(before.length, after.length),
        }
    }
}

fn is_laid_out(place: Rect) -> bool {
    place.size.width > 0.0 && place.size.height > 0.0
}

/// Items whose heights overlap by more than half of the lower one are in a row.
fn share_a_row(a: Rect, b: Rect) -> bool {
    let overlap = a.bottom().min(b.bottom()) - a.top().max(b.top());
    overlap > a.size.height.min(b.size.height) * 0.5
}

/// Put the items into rows, or into one column if no two of them share a row.
fn lanes(places: &(impl Places + ?Sized)) -> Vec<Lane> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for index in (0..places.count()).filter(|index| is_laid_out(places.place(*index))) {
        let place = places.place(index);
        let row = (rows.iter_mut()).find(|row| share_a_row(places.place(row[0]), place));
        match row {
            Some(row) => row.push(index),
            None => rows.push(alloc::vec![index]),
        }
    }
    let is_column = rows.len() > 1 && rows.iter().all(|row| row.len() == 1);
    let middle = |index: usize| places.place(index).center();
    rows.sort_by(|a, b| middle(a[0]).y.total_cmp(&middle(b[0]).y));
    if is_column {
        rows = alloc::vec![rows.concat()];
    }
    let rows = rows.into_iter().map(|mut items| {
        if !is_column {
            items.sort_by(|a, b| middle(*a).x.total_cmp(&middle(*b).x));
        }
        Lane { is_column, items }
    });
    rows.collect()
}

/// The lane of an item, if it is laid out.
fn lane_of(places: &(impl Places + ?Sized), item: usize) -> Option<Lane> {
    lanes(places)
        .into_iter()
        .find(|lane| lane.items.contains(&item))
}

/// For each lane whether it is a column.
pub(super) fn lane_directions(places: &(impl Places + ?Sized)) -> Vec<bool> {
    lanes(places).iter().map(|lane| lane.is_column).collect()
}

/// Whether the mark moves up and down at this item.
pub(super) fn is_in_column(places: &(impl Places + ?Sized), item: usize) -> bool {
    lane_of(places, item).is_some_and(|lane| lane.is_column)
}

/// The lane for a mark that is held at `at` and is in the lane of `held` now.
/// Nothing can be chosen in the ones that are left out.
fn lane_at(places: &(impl Places + ?Sized), held: usize, at: Point) -> Option<Lane> {
    let mut all = lanes(places);
    all.retain(|lane| lane.items.iter().any(|index| places.is_enabled(*index)));
    if all.len() < 2 {
        return all.pop();
    }
    let middle = |lane: &Lane| {
        let edges = lane.items.iter().map(|index| places.place(*index));
        let (top, bottom) = edges.fold((f32::MAX, f32::MIN), |(top, bottom), place| {
            (top.min(place.top()), bottom.max(place.bottom()))
        });
        (top, bottom)
    };
    // The one that it is in counts as a little higher.
    let distance = |lane: &Lane| {
        let (top, bottom) = middle(lane);
        let slack = if lane.items.contains(&held) {
            2.0 * HYSTERESIS
        } else {
            0.0
        };
        (top - at.y).max(at.y - bottom) - slack
    };
    all.into_iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

/// The mark of the chosen item. While nothing moves it keeps nothing.
#[derive(Default)]
pub(crate) struct MarkCore {
    slide: Slide,
    /// The answer to a press where motion is reduced.
    lit: Press,
    /// The item that the mark is held over.
    held: Option<usize>,
    /// An item in the lane where the mark is while it moves.
    at: usize,
    /// Where the press began, until it has moved enough to be a drag.
    pressed_at: Option<Point>,
    /// What the last paint covered of a mark that was not at rest.
    painted: Cell<Option<Rect>>,
}

impl MarkCore {
    pub(crate) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Pick up the mark at the item that was pressed.
    pub(crate) fn press(
        &mut self,
        places: &(impl Places + ?Sized),
        selected: Option<usize>,
        item: usize,
        at: Point,
    ) {
        let Some(lane) = lane_of(places, item) else {
            return;
        };
        let span = |index: usize| lane.along(places.place(index));
        let home = selected.filter(|index| lane.items.contains(index));
        self.held = Some(item);
        self.at = item;
        self.pressed_at = Some(at);
        if ReduceMotion::current() {
            self.lit.set(true);
        }
        let home = span(home.unwrap_or(item));
        self.slide.press(home, span(item), lane.position(at));
    }

    /// Let the mark follow what holds it, beside the items as well. Return
    /// whether it is over another item.
    pub(crate) fn drag(&mut self, places: &(impl Places + ?Sized), at: Point) -> bool {
        const DISTANCE: f32 = 4.0;
        let Some(held) = self.held else {
            return false;
        };
        let Some(mut lane) = lane_at(places, held, at) else {
            return false;
        };
        let position = lane.position(at);
        let stays = lane.items.contains(&held);
        lane.items.retain(|index| places.is_enabled(*index));
        if stays {
            if let Some(start) = self.pressed_at
                && (position - lane.position(start)).abs() < DISTANCE
            {
                return false;
            }
        } else {
            let item = lane.nearest(places, position);
            self.slide.appear(lane.along(places.place(item)));
        }
        self.pressed_at = None;
        self.slide.drag(lane.target(places, position), position);
        let item = lane.nearest(places, position);
        self.at = item;
        self.held.replace(item) != Some(item)
    }

    /// Let go of the mark. Return the item to choose, if it was held.
    pub(crate) fn release(&mut self) -> Option<usize> {
        self.slide.release();
        self.lit.set(false);
        self.pressed_at = None;
        self.held.take()
    }

    /// Let go of the mark without a choice, because the press has become
    /// something else. It is not shown any longer than needed.
    pub(crate) fn drop_press(&mut self) {
        self.slide.drop_press();
        self.release();
    }

    /// Another item was chosen.
    pub(crate) fn selection_changed(
        &mut self,
        places: &(impl Places + ?Sized),
        from: Option<usize>,
        to: Option<usize>,
    ) {
        if self.held.is_some() {
            return;
        }
        let lane = to.and_then(|to| lane_of(places, to));
        let (Some(to), Some(lane)) = (to, lane) else {
            self.finish();
            return;
        };
        let span = |index: usize| lane.along(places.place(index));
        let from = if self.slide.is_moving() {
            // It goes on from where it is now.
            Some(self.at)
        } else {
            from
        };
        match from.filter(|from| lane.items.contains(from)) {
            Some(from) => self.slide.start(span(from), span(to)),
            None => self.slide.appear(span(to)),
        }
        self.at = to;
    }

    /// Follow items that have become others: `now` tells where an old one is.
    pub(crate) fn items_changed(
        &mut self,
        places: &(impl Places + ?Sized),
        now: impl Fn(usize) -> Option<usize>,
    ) {
        let last = places.count().checked_sub(1);
        let Some(last) = last else {
            self.release();
            self.finish();
            return;
        };
        let near = |index: usize| now(index).unwrap_or(index.min(last));
        if self.held.is_some_and(|held| now(held).is_none()) {
            // What is below the pointer is chosen, even if that does not move.
            self.pressed_at = None;
        }
        self.at = near(self.at);
        self.held = self.held.map(near);
    }

    /// Begin what was just caused, so that the frame that answers to it shows
    /// some of it.
    pub(crate) fn begin(&mut self, places: &(impl Places + ?Sized), selected: Option<usize>) {
        self.advance(Duration::from_millis(16), places, selected);
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.slide.is_moving() || self.lit.is_moving()
    }

    /// Return whether anything looks different.
    pub(crate) fn advance(
        &mut self,
        elapsed: Duration,
        places: &(impl Places + ?Sized),
        selected: Option<usize>,
    ) -> bool {
        let mut changed = self.lit.advance(elapsed);
        if !self.slide.is_moving() {
            return changed;
        }
        // Where nothing is chosen, it goes away where it is.
        let home = if self.held.is_some() {
            self.at
        } else {
            selected
                .filter(|index| *index < places.count())
                .unwrap_or(self.at)
        };
        let lane = (home < places.count()).then(|| lane_of(places, home));
        let Some(lane) = lane.flatten() else {
            return self.finish() || changed;
        };
        let span = lane.along(places.place(home));
        if self.held.is_none() {
            if !lane.items.contains(&self.at) {
                self.slide.appear(span);
            }
            self.at = home;
        }
        changed |= self.slide.advance(elapsed, span);
        changed
    }

    /// Go to where the motion leads at once.
    pub(crate) fn finish(&mut self) -> bool {
        let lit = self.lit.finish();
        self.slide.finish() || lit
    }

    /// Whether there is anything but the mark at rest.
    pub(crate) fn is_at_rest(&self) -> bool {
        self.slide.mark().is_none()
    }

    /// The size of the item that the mark is at, between those of two of them on
    /// the way from one to the other.
    pub(crate) fn size_of_item(
        &self,
        places: &(impl Places + ?Sized),
        selected: Option<usize>,
    ) -> Option<Size> {
        let is_there = |index: &usize| *index < places.count();
        let resting = || Some(places.place(selected.filter(is_there)?).size);
        let Some(mark) = self.slide.mark() else {
            return resting();
        };
        let lane = Some(self.at)
            .filter(is_there)
            .and_then(|at| lane_of(places, at));
        let Some(lane) = lane else {
            return resting();
        };
        let across = lane.across_at(places, mark.span.center).length;
        Some(if lane.is_column {
            Size::new(across, mark.span.length)
        } else {
            Size::new(mark.span.length, across)
        })
    }

    /// The mark now, if there is one.
    pub(crate) fn shape(
        &self,
        places: &(impl Places + ?Sized),
        selected: Option<usize>,
        look: &Look,
    ) -> Option<Shape> {
        let selected = selected.filter(|index| *index < places.count());
        let at_rest = |item: usize| {
            let place = places.place(item);
            is_laid_out(place).then(|| Shape {
                rect: inset(place, look.inset),
                radius: look.radius,
                lift: 0.0,
                tone: 0.0,
                presence: 1.0,
            })
        };
        let Some(mark) = self.slide.mark() else {
            return at_rest(selected?);
        };
        let lane = (self.at < places.count()).then(|| lane_of(places, self.at));
        let Some(lane) = lane.flatten() else {
            return at_rest(selected?);
        };
        let rect = moved(&lane, lane.across_at(places, mark.span.center), mark, look);
        let round = rect.size.width.min(rect.size.height) * 0.5;
        let lift = mark.lift.max(0.0);
        Some(Shape {
            rect,
            radius: (look.radius + (round - look.radius) * lift).clamp(0.0, round),
            lift: mark.lift,
            tone: mark.tone,
            presence: selected.map_or(mark.opacity(), |_| 1.0),
        })
    }

    /// What is below the labels: the shadow and the body of the mark. All places
    /// are as seen from `origin`.
    pub(crate) fn paint_below(
        &self,
        ctx: &mut PaintContext<'_>,
        origin: Point,
        places: &(impl Places + ?Sized),
        shape: Option<&Shape>,
        look: &Look,
    ) {
        self.painted.set(self.changing(places, shape, look));
        if let Some(shape) = shape {
            let faded = |color: Color| color.with_opacity(color.a * shape.presence);
            let body = (shifted(shape.rect, origin), shape.radius);
            let state = (shape.lift.clamp(0.0, 1.0), shape.tone, look.strength);
            let (fill, gel) = (faded(look.fill), faded(look.gel));
            reaction::paint_clear_lens_body(ctx, body, state, fill, gel);
        }
        if let Some(lit) = self.lit_place(places, look) {
            let light = look.gel.with_opacity(0.14 * self.lit.glow());
            ctx.fill_rounded_rect(shifted(lit, origin), look.radius, light);
        }
    }

    /// The item that is lit instead of a lens, where motion is reduced.
    fn lit_place(&self, places: &(impl Places + ?Sized), look: &Look) -> Option<Rect> {
        let is_lit = self.lit.glow() > 0.0 && self.at < places.count();
        is_lit.then(|| inset(places.place(self.at), look.inset))
    }

    /// What is drawn now and is not the mark at rest.
    fn changing(
        &self,
        places: &(impl Places + ?Sized),
        shape: Option<&Shape>,
        look: &Look,
    ) -> Option<Rect> {
        let moving = shape.filter(|_| !self.is_at_rest());
        either(
            moving.map(|shape| covered(shape, look)),
            self.lit_place(places, look),
        )
    }

    /// What is above the labels: the glass of the lens.
    pub(crate) fn paint_above(
        &self,
        ctx: &mut PaintContext<'_>,
        origin: Point,
        shape: Option<&Shape>,
        look: &Look,
    ) {
        if let Some(shape) = shape {
            let body = (shifted(shape.rect, origin), shape.radius);
            reaction::paint_lens(ctx, body, lens_opacity(shape.lift, look));
        }
    }

    /// Whether [`Self::paint_above`] draws the lens now.
    pub(crate) fn shows_lens(&self, look: &Look) -> bool {
        (self.slide.mark()).is_some_and(|mark| reaction::shows_lens(lens_opacity(mark.lift, look)))
    }

    /// All that the mark covers now, and what it covered in the last paint.
    /// Nothing while it is at rest.
    pub(crate) fn changed_bounds(
        &self,
        places: &(impl Places + ?Sized),
        shape: Option<&Shape>,
        look: &Look,
    ) -> Option<Rect> {
        either(self.changing(places, shape, look), self.painted.get())
    }
}

fn either(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(union(a, b)),
        (a, b) => a.or(b),
    }
}

fn lens_opacity(lift: f32, look: &Look) -> f32 {
    lift.clamp(0.0, 1.0) * look.strength
}

pub(crate) fn shifted(rect: Rect, by: Point) -> Rect {
    let origin = Point::new(rect.left() + by.x, rect.top() + by.y);
    Rect::new(origin, rect.size)
}

fn inset(rect: Rect, by: Size) -> Rect {
    Rect::from_xywh(
        rect.left() + by.width,
        rect.top() + by.height,
        (rect.size.width - 2.0 * by.width).max(0.0),
        (rect.size.height - 2.0 * by.height).max(0.0),
    )
}

pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
    let right = a.right().max(b.right());
    let bottom = a.bottom().max(b.bottom());
    Rect::from_xywh(left, top, right - left, bottom - top)
}

/// The rectangle of a mark on its way along a lane, `across` which it is at the
/// place and has the size of the items there.
fn moved(lane: &Lane, across: Span, mark: Mark, look: &Look) -> Rect {
    let (inset, growth) = (look.inset, look.growth);
    // Along the lane first.
    let turned = |size: Size| {
        if lane.is_column {
            (size.height, size.width)
        } else {
            (size.width, size.height)
        }
    };
    let ((inset_along, inset_across), (grown_along, grown_across)) =
        (turned(inset), turned(growth));
    let length = mark.span.length - 2.0 * inset_along + grown_along * mark.lift;
    let thickness = across.length - 2.0 * inset_across + grown_across * mark.lift;
    let squeezed = thickness.min(length * WIDEST_SQUEEZE);
    let drawn_out = length.min(thickness * WIDEST_STRETCH);
    let size = mark.stretched(drawn_out, squeezed);
    let length = (length + size.width - drawn_out).max(0.0);
    let thickness = (thickness + size.height - squeezed).max(0.0);
    let (center, size) = if lane.is_column {
        let center = Point::new(across.center, mark.span.center);
        (center, Size::new(thickness, length))
    } else {
        let center = Point::new(mark.span.center, across.center);
        (center, Size::new(length, thickness))
    };
    Rect::from_xywh(
        center.x - size.width * 0.5,
        center.y - size.height * 0.5,
        size.width,
        size.height,
    )
}

/// All that a mark and its shadow cover.
fn covered(shape: &Shape, look: &Look) -> Rect {
    let rect = shape.rect;
    // And a pixel for soft edges.
    let reach = if shape.lift > 0.0 { 15.0 } else { 1.0 };
    let down = Offset::new(0.0, 6.0 * shape.lift.clamp(0.0, 1.0) * look.strength);
    Rect::from_xywh(
        rect.left() - reach,
        rect.top() - reach,
        rect.size.width + 2.0 * reach,
        rect.size.height + 2.0 * reach + down.dy,
    )
}

#[cfg(test)]
#[path = "core_tests.rs"]
mod tests;
