//! Merging of damaged regions, in physical pixels.
use crate::compositor::DamageRect;
use alloc::vec::Vec;

pub(super) const MAX_PRESENT_DAMAGE_RECTS: usize = 4;

/// Merge rectangles until none touch and only a few are left. Overlapping
/// output damage would composite alpha more than once.
///
/// Many independent animations damage hundreds of rectangles in every frame,
/// so each step only revisits the pairs that a merge changed.
pub(super) fn coalesce(rects: &mut Vec<DamageRect>) {
    rects.retain(|(_, _, width, height)| *width > 0 && *height > 0);
    // A merged rectangle takes the place of the earlier one, and leaves an
    // empty one in the other place.
    for index in 1..rects.len() {
        absorb(&mut rects[..=index], index);
    }
    rects.retain(|rect| area(*rect) > 0);
    if rects.len() <= MAX_PRESENT_DAMAGE_RECTS {
        return;
    }

    // For each rectangle, the later one that costs the least extra area.
    let mut nearest = (0..rects.len())
        .map(|index| nearest_after(rects, index))
        .collect::<Vec<_>>();
    let mut count = rects.len();
    while count > MAX_PRESENT_DAMAGE_RECTS {
        let Some((_, first, second)) = nearest
            .iter()
            .enumerate()
            .filter_map(|(index, nearest)| nearest.map(|(extra, other)| (extra, index, other)))
            .min()
        else {
            break;
        };
        rects[first] = union(rects[first], rects[second]);
        rects[second] = EMPTY;
        let merged = absorb(rects, first);
        count = rects.iter().filter(|rect| area(**rect) > 0).count();
        for index in 0..rects.len() {
            if area(rects[index]) == 0 {
                nearest[index] = None;
                continue;
            }
            let lost =
                nearest[index].is_some_and(|(_, other)| other == merged || area(rects[other]) == 0);
            if index == merged || lost {
                nearest[index] = nearest_after(rects, index);
            } else if index < merged {
                let candidate = Some((extra_area(rects[index], rects[merged]), merged));
                if nearest[index].is_none() || candidate < nearest[index] {
                    nearest[index] = candidate;
                }
            }
        }
    }
    rects.retain(|rect| area(*rect) > 0);
}

pub(super) fn total_area(rects: &[DamageRect]) -> u64 {
    rects
        .iter()
        .fold(0, |total: u64, rect| total.saturating_add(area(*rect)))
}

const EMPTY: DamageRect = (0, 0, 0, 0);

/// Merge the rectangle at `index` with all that it touches, also as it grows.
/// Returns its new place.
fn absorb(rects: &mut [DamageRect], mut index: usize) -> usize {
    while let Some(other) = (0..rects.len()).find(|&other| {
        other != index && area(rects[other]) > 0 && touch_or_overlap(rects[index], rects[other])
    }) {
        let merged = union(rects[index], rects[other]);
        rects[index] = EMPTY;
        rects[other] = EMPTY;
        index = index.min(other);
        rects[index] = merged;
    }
    index
}

fn nearest_after(rects: &[DamageRect], index: usize) -> Option<(u64, usize)> {
    (index + 1..rects.len())
        .filter(|&other| area(rects[other]) > 0)
        .map(|other| (extra_area(rects[index], rects[other]), other))
        .min()
}

fn extra_area(a: DamageRect, b: DamageRect) -> u64 {
    area(union(a, b))
        .saturating_sub(area(a))
        .saturating_sub(area(b))
}

fn area(rect: DamageRect) -> u64 {
    u64::from(rect.2).saturating_mul(u64::from(rect.3))
}

fn union(a: DamageRect, b: DamageRect) -> DamageRect {
    let left = a.0.min(b.0);
    let top = a.1.min(b.1);
    let right = a.0.saturating_add(a.2).max(b.0.saturating_add(b.2));
    let bottom = a.1.saturating_add(a.3).max(b.1.saturating_add(b.3));
    (
        left,
        top,
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    )
}

pub(super) fn touch_or_overlap(a: DamageRect, b: DamageRect) -> bool {
    let a_right = a.0.saturating_add(a.2);
    let a_bottom = a.1.saturating_add(a.3);
    let b_right = b.0.saturating_add(b.2);
    let b_bottom = b.1.saturating_add(b.3);
    a.0 <= b_right && a_right >= b.0 && a.1 <= b_bottom && a_bottom >= b.1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plain form of the same rules: always merge the first touching pair,
    /// or else the cheapest one.
    fn reference(rects: &mut Vec<DamageRect>) {
        loop {
            let pairs = (0..rects.len()).flat_map(|i| (i + 1..rects.len()).map(move |j| (i, j)));
            let touching = pairs
                .clone()
                .find(|&(i, j)| touch_or_overlap(rects[i], rects[j]));
            let pair = touching.or_else(|| {
                (rects.len() > MAX_PRESENT_DAMAGE_RECTS)
                    .then(|| pairs.min_by_key(|&(i, j)| (extra_area(rects[i], rects[j]), i, j)))
                    .flatten()
            });
            let Some((i, j)) = pair else { return };
            rects[i] = union(rects[i], rects[j]);
            rects.remove(j);
        }
    }

    #[test]
    fn merging_matches_the_plain_pairwise_rules() {
        let mut seed = 1u32;
        let mut random = |limit: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % limit
        };
        for round in 0..400 {
            let size = [5, 20, 60, 150][round % 4];
            let rects = (0..random(50))
                .map(|_| (random(1000), random(1000), random(size), random(size)))
                .collect::<Vec<_>>();
            let mut expected = rects.clone();
            expected.retain(|rect| area(*rect) > 0);
            reference(&mut expected);
            let mut merged = rects.clone();
            coalesce(&mut merged);
            assert_eq!(merged, expected, "{rects:?}");
        }
    }
}
