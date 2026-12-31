//! What a stack took from its children, so that one that changed can be laid
//! out again without the others.

use crate::element::{Element, LayoutConstraints};
use crate::geometry::Size;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq)]
struct Traits {
    flex: u32,
    fill_width: bool,
    fill_height: bool,
}

impl Traits {
    fn read(element: &dyn Element) -> Self {
        Self {
            flex: element.flex_factor(),
            fill_width: element.fill_width(),
            fill_height: element.fill_height(),
        }
    }
}

pub(super) struct Child {
    traits: Traits,
    /// The offers of the last layout with the sizes chosen, in order.
    offers: [Option<(LayoutConstraints, Size)>; 2],
    /// Whether there were more, or something else about the child mattered.
    opaque: bool,
}

impl Child {
    /// Lay out this child and remember the outcome.
    pub fn layout(&mut self, child: &mut dyn Element, constraints: LayoutConstraints) -> Size {
        let size = child.layout(constraints);
        match self.offers.iter_mut().find(|offer| offer.is_none()) {
            Some(offer) => *offer = Some((constraints, size)),
            None => self.opaque = true,
        }
        size
    }
}

/// The children of a stack as its last layout saw them.
#[derive(Default)]
pub(super) struct Measured(Vec<Child>);

impl Measured {
    pub fn begin(&mut self, children: &[alloc::boxed::Box<dyn Element>]) {
        self.0.clear();
        self.0.extend(children.iter().map(|child| Child {
            traits: Traits::read(child.as_ref()),
            offers: [None; 2],
            opaque: false,
        }));
    }

    /// Lay out a child and remember the outcome.
    pub fn layout(
        &mut self,
        index: usize,
        child: &mut dyn Element,
        constraints: LayoutConstraints,
    ) -> Size {
        self.0[index].layout(child, constraints)
    }

    /// What is remembered of each child, in order.
    pub fn records(&mut self) -> &mut [Child] {
        &mut self.0
    }

    /// The sizes do not tell all that this layout depended on.
    pub fn set_opaque(&mut self) {
        for child in &mut self.0 {
            child.opaque = true;
        }
    }

    /// Whether these are the children it knows. One of them can have been left
    /// out of the layout until now.
    pub fn knows(&self, count: usize) -> bool {
        self.0.len() == count
    }

    /// Lay out a changed child as before. Return whether its siblings and the
    /// stack stay as they are, or `None` if that cannot be told.
    pub fn relayout(&self, index: usize, child: &mut dyn Element) -> Option<bool> {
        let record = self.0.get(index)?;
        if record.opaque || record.offers[0].is_none() {
            return None;
        }
        if record.traits != Traits::read(child) {
            return Some(false);
        }
        Some(
            record
                .offers
                .iter()
                .flatten()
                .all(|(constraints, size)| child.layout(*constraints) == *size),
        )
    }

    /// Like `relayout`, for a stack of the given extent across its direction
    /// that gives no child a share of the remaining space. The child can also
    /// change its own extent across if another child is as large. Return its
    /// size, or `None` if something else has to move.
    pub fn relayout_across(
        &mut self,
        index: usize,
        child: &mut dyn Element,
        // Splits a size into the extents along and across the direction.
        axes: fn(Size) -> (f32, f32),
        extent: f32,
    ) -> Option<Size> {
        let record = self.0.get(index)?;
        if record.opaque || record.traits != Traits::read(child) {
            return None;
        }
        let offers = record.offers;
        let mut sizes = [None; 2];
        for (new, (constraints, old)) in sizes.iter_mut().zip(offers.iter().flatten()) {
            let size = child.layout(*constraints);
            if axes(size).0 != axes(*old).0 {
                return None;
            }
            *new = Some((*constraints, size));
        }
        let (first, old_first) = (sizes[0]?.1, offers[0]?.1);
        if first != old_first {
            // The first sizes decide on the extent of the stack, and on who is
            // asked again with it.
            let across = |size| axes(size).1;
            let largest = |changed: Size| {
                self.0
                    .iter()
                    .enumerate()
                    .map(|(other, child)| {
                        across(if other == index {
                            changed
                        } else {
                            child.offers[0].map_or(Size::ZERO, |offer| offer.1)
                        })
                    })
                    .fold(0.0, f32::max)
            };
            if largest(first) != largest(old_first)
                || (across(first) < extent) != (across(old_first) < extent)
            {
                return None;
            }
        }
        self.0[index].offers = sizes;
        sizes.iter().flatten().last().map(|(_, size)| *size)
    }
}
