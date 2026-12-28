//! Outlines of free paths: which side is inside, and the points of a soft
//! edge along them.
//!
//! A region is described by loops whose inside lies at `(-dy, dx)` of every
//! edge. Loops do not cross; they may touch.
use super::{FillEdge, Point2, edge_x_at};
use alloc::vec::Vec;

/// Positions along a soft edge are multiples of this, so that everything that
/// shares a point agrees on it to the last bit.
const GRID: f32 = 256.0;

fn snap(value: f32) -> f32 {
    libm::roundf(value * GRID) / GRID
}

fn add(point: Point2, vector: Point2, amount: f32) -> Point2 {
    Point2::new(point.x + vector.x * amount, point.y + vector.y * amount)
}

fn sub(a: Point2, b: Point2) -> Point2 {
    Point2::new(a.x - b.x, a.y - b.y)
}

fn dot(a: Point2, b: Point2) -> f32 {
    a.x * b.x + a.y * b.y
}

fn cross(a: Point2, b: Point2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// Direction and length. The direction of nothing is zero.
fn direction(from: Point2, to: Point2) -> (Point2, f32) {
    let v = sub(to, from);
    let length = libm::sqrtf(dot(v, v));
    if length > 0.0 {
        (Point2::new(v.x / length, v.y / length), length)
    } else {
        (Point2::new(0.0, 0.0), 0.0)
    }
}

/// To the inside of an edge with this direction.
fn normal(direction: Point2) -> Point2 {
    Point2::new(-direction.y, direction.x)
}

/// Where a corner moves when both of its edges move by one along their normals.
/// `None` for a corner so sharp that this is more than twice as far.
fn miter(n0: Point2, n1: Point2) -> Option<Point2> {
    let size = 1.0 + dot(n0, n1);
    // The square of the length is 2 / size.
    (size >= 0.5).then(|| Point2::new((n0.x + n1.x) / size, (n0.y + n1.y) / size))
}

/// The two miters of a sharp corner that is cut off halfway. `ahead` is the
/// side the cut faces: that of the edges' normals, or the other one.
fn cut_miters(d0: Point2, n0: Point2, n1: Point2, toward: f32) -> [Point2; 2] {
    let sum = Point2::new(n0.x + n1.x, n0.y + n1.y);
    let (mut middle, length) = direction(Point2::new(0.0, 0.0), sum);
    if length < 0.001 {
        middle = Point2::new(d0.x * toward, d0.y * toward);
    }
    [n0, n1].map(|n| miter(n, middle).unwrap_or(middle))
}

/// Finds pairs of edges that come close to each other, some more than once,
/// until `found` returns `false`.
fn close_pairs(
    edges: &[(Point2, Point2)],
    margin: f32,
    mut found: impl FnMut(usize, usize) -> bool,
) {
    let count = edges.len();
    let bounds = |&(a, b): &(Point2, Point2)| {
        [
            a.x.min(b.x) - margin,
            a.y.min(b.y) - margin,
            a.x.max(b.x) + margin,
            a.y.max(b.y) + margin,
        ]
    };
    let mut boxes = Vec::with_capacity(count);
    boxes.extend(edges.iter().map(bounds));
    let near = |i: usize, j: usize| {
        let (a, b): (&[f32; 4], &[f32; 4]) = (&boxes[i], &boxes[j]);
        a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
    };
    if count <= 24 {
        for i in 0..count {
            for j in i + 1..count {
                if near(i, j) && !found(i, j) {
                    return;
                }
            }
        }
        return;
    }
    let mut all = boxes[0];
    for b in &boxes[1..] {
        all = [
            all[0].min(b[0]),
            all[1].min(b[1]),
            all[2].max(b[2]),
            all[3].max(b[3]),
        ];
    }
    let (width, height) = (all[2] - all[0], all[3] - all[1]);
    // About two cells for each edge, and none narrower than an edge is wide.
    let size = libm::sqrtf(width * height / (2 * count) as f32)
        .max((width + height) / (4 * count) as f32)
        .max(4.0 * margin)
        .max(1e-3);
    let columns = (width / size) as usize + 1;
    let rows = (height / size) as usize + 1;
    let cells = |index: usize, visit: &mut dyn FnMut(usize)| {
        let (a, b) = edges[index];
        let area = &boxes[index];
        let first = ((area[1] - all[1]) / size) as usize;
        let last = (((area[3] - all[1]) / size) as usize).min(rows - 1);
        for row in first..=last {
            let (mut left, mut right) = (area[0], area[2]);
            if first != last && a.y != b.y {
                // The part of the edge at the height of this row.
                let top = all[1] + row as f32 * size - 2.0 * margin;
                let bottom = top + size + 4.0 * margin;
                let at = |y: f32| a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
                let (x0, x1) = (at(top), at(bottom));
                left = left.max(x0.min(x1) - 2.0 * margin);
                right = right.min(x0.max(x1) + 2.0 * margin);
            }
            let from = ((left - all[0]).max(0.0) / size) as usize;
            let to = (((right - all[0]).max(0.0) / size) as usize).min(columns - 1);
            for column in from..=to {
                visit(row * columns + column);
            }
        }
    };
    let mut starts: Vec<u32> = Vec::new();
    starts.resize(rows * columns + 1, 0);
    for index in 0..count {
        cells(index, &mut |cell| starts[cell + 1] += 1);
    }
    for cell in 0..rows * columns {
        starts[cell + 1] += starts[cell];
    }
    let mut items: Vec<u32> = Vec::new();
    items.resize(starts[rows * columns] as usize, 0);
    let mut next = starts.clone();
    for index in 0..count {
        cells(index, &mut |cell| {
            items[next[cell] as usize] = index as u32;
            next[cell] += 1;
        });
    }
    for cell in starts.windows(2) {
        let cell = &items[cell[0] as usize..cell[1] as usize];
        for (position, &i) in cell.iter().enumerate() {
            for &j in &cell[position + 1..] {
                let (i, j) = (i as usize, j as usize);
                if near(i, j) && !found(i, j) {
                    return;
                }
            }
        }
    }
}

/// Whether two edges cross, touch, or nearly do.
fn touch(a: (Point2, Point2), b: (Point2, Point2)) -> bool {
    const NEAR: f32 = 1.0 / 64.0;
    let apart = |line: (Point2, Point2), other: (Point2, Point2)| {
        let (d, length) = direction(line.0, line.1);
        if length == 0.0 {
            return false;
        }
        let (p, q) = (
            cross(d, sub(other.0, line.0)),
            cross(d, sub(other.1, line.0)),
        );
        p.min(q) > NEAR || p.max(q) < -NEAR
    };
    !apart(a, b) && !apart(b, a)
}

fn edges_of(loops: &[Vec<Point2>]) -> (Vec<(Point2, Point2)>, Vec<(usize, usize)>) {
    let count = loops.iter().map(Vec::len).sum();
    let mut edges = Vec::with_capacity(count);
    // The first edge of the loop, and how many it has.
    let mut owners = Vec::with_capacity(count);
    for points in loops {
        let first = edges.len();
        for index in 0..points.len() {
            edges.push((points[index], points[(index + 1) % points.len()]));
            owners.push((first, points.len()));
        }
    }
    (edges, owners)
}

fn adjacent(owners: &[(usize, usize)], i: usize, j: usize) -> bool {
    let (first, count) = owners[i];
    owners[j].0 == first && ((j - i) == 1 || (j - i) == count - 1)
}

/// Whether no edge crosses, touches or walks back along another.
pub(super) fn is_simple(loops: &[Vec<Point2>]) -> bool {
    let (edges, owners) = edges_of(loops);
    let mut simple = true;
    close_pairs(&edges, 1.0 / 64.0, |i, j| {
        if adjacent(&owners, i, j) {
            simple = !touch_back(edges[i], edges[j]);
        } else if touch(edges[i], edges[j]) {
            simple = false;
        }
        simple
    });
    simple
}

/// Whether two edges that meet run back along each other.
fn touch_back(a: (Point2, Point2), b: (Point2, Point2)) -> bool {
    let (a, _) = direction(a.0, a.1);
    let (b, _) = direction(b.0, b.1);
    dot(a, b) < 0.0 && cross(a, b).abs() < 0.001
}

/// Whether fewer edges lie next to each other from left to right than from top
/// to bottom.
pub(super) fn is_simpler_flipped(loops: &[Vec<Point2>]) -> bool {
    let [left, top, right, bottom] = super::polygon_bounds(loops.iter().flatten().copied());
    let (mut across, mut down) = (0.0, 0.0);
    for points in loops {
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            across += (a.x - b.x).abs();
            down += (a.y - b.y).abs();
        }
    }
    // Leave it when in doubt.
    across * (bottom - top) < 0.7 * down * (right - left)
}

/// Loops around everything that the contours enclose, by the even-odd or the
/// nonzero rule.
pub(super) fn loops_around(contours: &[Vec<Point2>], nonzero: bool) -> Vec<Vec<Point2>> {
    let mut snapped = Vec::with_capacity(contours.len());
    for contour in contours {
        let mut points: Vec<Point2> = Vec::with_capacity(contour.len());
        for point in contour {
            let point = Point2::new(snap(point.x), snap(point.y));
            if points.last() != Some(&point) {
                points.push(point);
            }
        }
        while points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        if points.len() > 2 {
            snapped.push(points);
        }
    }
    let (edges, owners) = edges_of(&snapped);
    if edges.is_empty() {
        return Vec::new();
    }
    // Crossings, by edge and height. Both edges get the same point there;
    // rounded each on its own, they would leave a gap or cross once more.
    let mut joints: Vec<(usize, f32, f32)> = Vec::new();
    let mut heights: Vec<f32> = edges.iter().map(|edge| edge.0.y).collect();
    close_pairs(&edges, 0.0, |i, j| {
        // Neighbors meet at a corner, which counts anyway.
        if adjacent(&owners, i, j) {
            return true;
        }
        let ((a, b), (c, d)) = (edges[i], edges[j]);
        let (u, v) = (sub(b, a), sub(d, c));
        let size = cross(u, v);
        if size != 0.0 {
            let along = cross(sub(c, a), v) / size;
            let other = cross(sub(c, a), u) / size;
            if (0.0..=1.0).contains(&along) && (0.0..=1.0).contains(&other) {
                let (x, y) = (snap(a.x + u.x * along), snap(a.y + u.y * along));
                heights.push(y);
                joints.push((i, y, x));
                joints.push((j, y, x));
            }
        }
        true
    });
    // Mostly in order along a line, which a stable sort makes use of.
    heights.sort_by(f32::total_cmp);
    heights.dedup();

    joints.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));

    let slanted: Vec<(FillEdge, i32)> = edges
        .iter()
        .map(|&(a, b)| (FillEdge::new(a, b), if a.y < b.y { 1 } else { -1 }))
        .collect();
    let at = |edge: usize, y: f32| {
        let line = slanted[edge].0;
        if y == line.start.y {
            return line.start.x;
        }
        if y == line.end.y {
            return line.end.x;
        }
        let place = joints.partition_point(|joint| (joint.0, joint.1) < (edge, y));
        match joints.get(place) {
            Some(&(owner, height, x)) if owner == edge && height == y => x,
            _ => snap(edge_x_at(line, y)),
        }
    };
    let mut order: Vec<usize> = (0..slanted.len())
        .filter(|&edge| slanted[edge].0.start.y != slanted[edge].0.end.y)
        .collect();
    order.sort_unstable_by(|&a, &b| {
        slanted[a]
            .0
            .minimum_y()
            .total_cmp(&slanted[b].0.minimum_y())
    });
    let mut next_edge = 0;
    let mut active: Vec<(f32, usize)> = Vec::new();
    // Pairs of edges with the inside between them, above and below a height.
    let mut above: Vec<(usize, usize)> = Vec::new();
    let mut below: Vec<(usize, usize)> = Vec::new();
    // Where an edge began to be the left or the right side of a pair, and the
    // last height at which it was one. Zero if it is not.
    let mut open: Vec<[(f32, usize); 2]> = Vec::new();
    open.resize(slanted.len(), [(0.0, 0); 2]);
    let mut pieces: Vec<(Point2, Point2)> = Vec::new();
    let mut steps: Vec<(f32, i32)> = Vec::new();
    for index in 0..heights.len() {
        let y = heights[index];
        below.clear();
        if let Some(&bottom) = heights.get(index + 1) {
            let middle = y + (bottom - y) * 0.5;
            active.retain(|&(_, edge)| slanted[edge].0.maximum_y() > middle);
            while next_edge < order.len() && slanted[order[next_edge]].0.minimum_y() < middle {
                active.push((0.0, order[next_edge]));
                next_edge += 1;
            }

            for (x, edge) in &mut active {
                *x = edge_x_at(slanted[*edge].0, middle);
            }
            active.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            let mut left = 0;
            for &(_, edge) in &active {
                let was = winding;
                winding = if nonzero {
                    winding + slanted[edge].1
                } else {
                    1 - winding
                };
                if was == 0 {
                    left = edge;
                } else if winding == 0 {
                    below.push((left, edge));
                }
            }
        }
        // Only what differs above and below makes an outline here.
        let same = above.iter().zip(&below).take_while(|(a, b)| a == b).count();
        let (ended, begun) = (&above[same..], &below[same..]);
        let same = ended
            .iter()
            .rev()
            .zip(begun.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let ended = &ended[..ended.len() - same];
        let begun = &begun[..begun.len() - same];
        if ended.is_empty() && begun.is_empty() {
            continue;
        }
        steps.clear();
        for &(left, right) in begun {
            steps.push((at(left, y), 1));
            steps.push((at(right, y), -1));
        }
        for &(left, right) in ended {
            steps.push((at(left, y), -1));
            steps.push((at(right, y), 1));
        }
        steps.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut depth = 0;
        for pair in steps.windows(2) {
            depth += pair[0].1;
            if pair[0].0 == pair[1].0 {
                continue;
            }
            let (a, b) = (Point2::new(pair[0].0, y), Point2::new(pair[1].0, y));
            for _ in 0..depth.max(0) {
                pieces.push((a, b));
            }
            for _ in 0..(-depth).max(0) {
                pieces.push((b, a));
            }
        }
        // A side that goes on past this height needs no point here.
        for &(left, right) in begun {
            for (side, edge) in [left, right].into_iter().enumerate() {
                let (start, seen) = &mut open[edge][side];
                if *seen == 0 {
                    *start = y;
                }
                *seen = index + 1;
            }
        }
        for &(left, right) in ended {
            for (side, edge) in [left, right].into_iter().enumerate() {
                let (start, seen) = &mut open[edge][side];
                if *seen == index + 1 {
                    continue;
                }
                *seen = 0;
                let a = Point2::new(at(edge, *start), *start);
                let b = Point2::new(at(edge, y), y);
                pieces.push(if side == 0 { (b, a) } else { (a, b) });
            }
        }
        core::mem::swap(&mut above, &mut below);
    }

    link(pieces)
}

/// Join directed pieces into loops. Where loops touch, they are kept apart.
fn link(mut pieces: Vec<(Point2, Point2)>) -> Vec<Vec<Point2>> {
    let order = |a: &Point2, b: &Point2| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x));
    pieces.sort_unstable_by(|a, b| order(&a.0, &b.0));
    let mut used: Vec<bool> = Vec::new();
    used.resize(pieces.len(), false);
    let mut loops = Vec::new();
    for first in 0..pieces.len() {
        if core::mem::replace(&mut used[first], true) {
            continue;
        }
        let mut points = alloc::vec![pieces[first].0];
        let mut current = first;
        loop {
            let (from, to) = pieces[current];
            let begin = pieces.partition_point(|piece| order(&piece.0, &to).is_lt());
            let mut best = None;
            for (index, piece) in pieces.iter().enumerate().skip(begin) {
                if piece.0 != to {
                    break;
                }
                if used[index] && index != first {
                    continue;
                }
                let (d, e) = (sub(to, from), sub(piece.1, to));
                let (size, along) = (cross(d, e), dot(d, e));
                let turn = if size == 0.0 && along < 0.0 {
                    -4.0
                } else {
                    libm::atan2f(size, along)
                };
                if best.is_none_or(|(most, _)| turn > most) {
                    best = Some((turn, index));
                }
            }
            match best {
                Some((_, next)) if next != first => {
                    used[next] = true;
                    points.push(to);
                    current = next;
                }
                closed => {
                    if closed.is_some() {
                        loops.push(points);
                    }
                    break;
                }
            }
        }
    }
    loops
}

/// Leave out points that lie within `tolerance` of the line through the rest.
/// Returns whether something is left to fill.
pub(super) fn simplify(points: &mut Vec<Point2>, tolerance: f32, closed: bool) -> bool {
    const WINDOW: usize = 12;
    let count = points.len();
    if count < 3 {
        return !closed;
    }
    let mut kept = 1;
    // The last point kept, as it was in the input.
    let mut anchor = 0;
    for index in 1..count {
        let last = index + 1 == count;
        let next = if last { points[0] } else { points[index + 1] };
        // Points before `index` are only overwritten up to `kept <= anchor + 1`.
        let from = points[kept - 1];
        let (d, length) = direction(from, next);
        let drop = (closed || !last)
            && index - anchor < WINDOW
            && (anchor + 1..=index).all(|skipped| {
                let v = sub(points[skipped], from);
                let along = dot(v, d);
                if length == 0.0 {
                    return dot(v, v) <= tolerance * tolerance;
                }
                cross(d, v).abs() <= tolerance && along >= 0.0 && along <= length
            });
        if !drop {
            points[kept] = points[index];
            kept += 1;
            anchor = index;
        }
    }
    points.truncate(kept);
    !closed || kept > 2
}

pub(super) fn signed_area(points: &[Point2]) -> f32 {
    let Some(&origin) = points.first() else {
        return 0.0;
    };
    points
        .windows(2)
        .map(|pair| cross(sub(pair[0], origin), sub(pair[1], origin)))
        .sum::<f32>()
        * 0.5
}

/// A place along a soft edge: nothing is covered at `outer`, and `alpha` of
/// the color at `inner`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Station {
    pub(super) outer: Point2,
    pub(super) inner: Point2,
    pub(super) alpha: f32,
}

/// Edges that fade over `fringe` to either side of the loops.
///
/// Where the region is thinner than that, the inner sides meet in the middle
/// and are lighter there, so that the parts of the result never overlap.
pub(super) fn soft_edges(loops: &[Vec<Point2>], fringe: f32) -> Vec<Vec<Station>> {
    let reach = 2.0 * fringe;
    let (edges, owners) = edges_of(loops);
    // Thin places: an edge, the one it faces, and points to add to the first.
    let mut facing: Vec<(usize, usize)> = Vec::new();
    let mut extra: Vec<(usize, f32)> = Vec::new();
    close_pairs(&edges, fringe, |i, j| {
        if adjacent(&owners, i, j) {
            return true;
        }
        for (edge, other) in [(i, j), (j, i)] {
            let (d, length) = direction(edges[edge].0, edges[edge].1);
            let (e, width) = direction(edges[other].0, edges[other].1);
            let n = normal(e);
            if dot(normal(d), n) > 0.5 {
                continue;
            }
            let v = sub(edges[edge].0, edges[other].0);
            // Distance from the other edge, and position along it, change
            // evenly along this one.
            let (mut from, mut to) = (0.0_f32, length);
            for (start, slope, low, high) in [
                (dot(v, n), dot(d, n), -0.01, reach),
                (dot(v, e), dot(d, e), -fringe, width + fringe),
            ] {
                if slope.abs() < 1e-6 {
                    if start < low || start > high {
                        to = -1.0;
                    }
                } else {
                    let (a, b) = ((low - start) / slope, (high - start) / slope);
                    from = from.max(a.min(b));
                    to = to.min(a.max(b));
                }
            }
            if from > to {
                continue;
            }
            facing.push((edge, other));
            for position in [from, to] {
                if position > 0.5 * fringe && position < length - 0.5 * fringe {
                    extra.push((edge, position));
                }
            }
        }
        true
    });
    facing.sort_unstable();
    facing.dedup();
    extra.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    extra.dedup_by(|b, a| a.0 == b.0 && b.1 - a.1 < 0.5 * fringe);

    let mut result = Vec::with_capacity(loops.len());
    let (mut extra, mut facing) = (extra.as_slice(), facing.as_slice());
    let mut first = 0;
    // For each point: position, and the edge it begins or lies on.
    let mut points: Vec<(Point2, usize)> = Vec::new();
    for corners in loops {
        points.clear();
        for (index, &corner) in corners.iter().enumerate() {
            let edge = first + index;
            points.push((corner, edge));
            let count = extra.iter().take_while(|e| e.0 == edge).count();
            let (d, _) = direction(edges[edge].0, edges[edge].1);
            points.extend(extra[..count].iter().map(|e| (add(corner, d, e.1), edge)));
            extra = &extra[count..];
        }
        let count = facing
            .iter()
            .take_while(|pair| pair.0 < first + corners.len())
            .count();
        let near = &facing[..count];
        facing = &facing[count..];

        let mut stations: Vec<Station> = Vec::with_capacity(points.len());
        let mut place = |point: Point2, edges_here: [usize; 2], out: Point2, inside: Point2| {
            // How deep the edge can go before it meets the one it faces.
            let mut depth = fringe;
            for (index, &edge) in edges_here.iter().enumerate() {
                if index == 1 && edges_here[0] == edge {
                    break;
                }
                let begin = near.partition_point(|pair| pair.0 < edge);
                for &(_, other) in near[begin..].iter().take_while(|pair| pair.0 == edge) {
                    let (e, width) = direction(edges[other].0, edges[other].1);
                    let v = sub(point, edges[other].0);
                    let (gap, along) = (dot(v, normal(e)), dot(v, e));
                    let speed = 1.0 - dot(inside, normal(e));
                    // Parts that touch at a corner have nothing between them.
                    let beside = along < 0.05 || along > width - 0.05;
                    if gap > if beside { 0.02 } else { -0.02 }
                        && gap < 2.0 * reach
                        && speed > 0.1
                        && along >= -fringe
                        && along <= width + fringe
                    {
                        depth = depth.min((gap / speed).max(0.0));
                    }
                }
            }
            stations.push(Station {
                outer: add(point, out, -fringe),
                inner: add(point, inside, depth),
                // As much color as the thin part has area.
                alpha: 2.0 * depth / (fringe + depth),
            });
        };
        for index in 0..points.len() {
            let (point, edge) = points[index];
            let before = points[(index + points.len() - 1) % points.len()].1;
            let (d1, _) = direction(edges[edge].0, edges[edge].1);
            let n1 = normal(d1);
            if before == edge {
                place(point, [edge; 2], n1, n1);
                continue;
            }
            let (d0, l0) = direction(edges[before].0, edges[before].1);
            let l1 = direction(edges[edge].0, edges[edge].1).1;
            let n0 = normal(d0);
            let both = [before, edge];
            if let Some(m) = miter(n0, n1) {
                place(point, both, m, m);
            } else if cross(d0, d1) >= 0.0 {
                // A sharp tip: cut off outside, and all the way in inside.
                let size = (1.0 + dot(n0, n1)).max(1e-4);
                let mut inside = Point2::new((n0.x + n1.x) / size, (n0.y + n1.y) / size);
                let length = libm::sqrtf(dot(inside, inside)) * fringe;
                let most = l0.min(l1);
                if length > most {
                    inside = Point2::new(inside.x * most / length, inside.y * most / length);
                }
                for out in cut_miters(d0, n0, n1, -1.0) {
                    place(point, both, out, inside);
                }
            } else {
                let sum = Point2::new(n0.x + n1.x, n0.y + n1.y);
                let (out, _) = direction(Point2::new(0.0, 0.0), sum);
                for inside in cut_miters(d0, n0, n1, 1.0) {
                    place(point, both, Point2::new(out.x * 2.0, out.y * 2.0), inside);
                }
            }
        }
        unfold(&mut stations);
        for station in &mut stations {
            let Point2 { x, y } = station.inner;
            station.inner = Point2::new(snap(x), snap(y));
        }
        result.push(stations);
        first += corners.len();
    }
    result
}

/// Edges shorter than the fringe can turn around on the way in. Bring the
/// inner points of such a run together.
fn unfold(stations: &mut [Station]) {
    let count = stations.len();
    let turned = |stations: &[Station], index: usize| {
        let (a, b) = (&stations[index], &stations[(index + 1) % count]);
        let outside = sub(b.outer, a.outer);
        dot(outside, sub(b.inner, a.inner)) < 0.0
    };
    for _ in 0..3 {
        let mut index = 0;
        let mut changed = false;
        while index < count {
            if !turned(stations, index) {
                index += 1;
                continue;
            }
            let mut end = index + 1;
            while end < count && turned(stations, end) {
                end += 1;
            }
            let run = end - index + 1;
            let mut middle = Point2::new(0.0, 0.0);
            for offset in 0..run {
                middle = add(
                    middle,
                    stations[(index + offset) % count].inner,
                    1.0 / run as f32,
                );
            }
            for offset in 0..run {
                stations[(index + offset) % count].inner = middle;
            }
            changed = true;
            index = end + 1;
        }
        if !changed {
            break;
        }
    }
}

/// The two sides of a line at `distance` from it, one pair of points for each
/// point of the line. `None` if a turn is too sharp or too close to the next
/// one for that.
pub(super) fn rails(line: &[Point2], closed: bool, distance: f32) -> Option<Vec<Point2>> {
    let count = line.len();
    let mut miters = Vec::with_capacity(count);
    let ahead = |index: usize| direction(line[index % count], line[(index + 1) % count]);
    for index in 0..count {
        let before = (closed || index > 0).then(|| normal(ahead(index + count - 1).0));
        let after = (closed || index + 1 < count).then(|| normal(ahead(index).0));
        miters.push(match (before, after) {
            (Some(a), Some(b)) => miter(a, b)?,
            (a, b) => a.or(b)?,
        });
    }
    for index in 0..if closed { count } else { count - 1 } {
        let (d, length) = ahead(index);
        let change = dot(d, sub(miters[(index + 1) % count], miters[index]));
        if length - distance * change.abs() < 0.01 {
            return None;
        }
    }
    Some(miters)
}

/// The outline of a line with everything that it covers on the inside, by the
/// nonzero rule. Ends are square, corners pointed, and sharp ones round.
pub(super) fn stroke_outline(line: &[Point2], closed: bool, half: f32) -> Vec<Vec<Point2>> {
    let count = line.len();
    let ahead = |index: usize| direction(line[index % count], line[(index + 1) % count]).0;
    let mut sides = [Vec::new(), Vec::new()];
    for (side, sign) in sides.iter_mut().zip([-1.0_f32, 1.0]) {
        for index in 0..count {
            let point = line[index];
            if !closed && (index == 0 || index + 1 == count) {
                let (d, cap) = if index == 0 {
                    (ahead(0), -half)
                } else {
                    (ahead(index - 1), half)
                };
                side.push(add(add(point, d, cap), normal(d), sign * half));
                continue;
            }
            let (d0, d1) = (ahead(index + count - 1), ahead(index));
            let (n0, n1) = (normal(d0), normal(d1));
            let turn = cross(d0, d1);
            let start = add(point, n0, sign * half);
            let end = add(point, n1, sign * half);
            if turn * sign > 0.0 {
                // The inside of the turn. Where the sides of the two parts do
                // not meet, through the point itself.
                let length = |a: Point2, b: Point2| direction(a, b).1;
                let shorter = length(line[(index + count - 1) % count], point)
                    .min(length(point, line[(index + 1) % count]));
                match miter(n0, n1) {
                    Some(m) if half * dot(m, d1).abs() < 0.5 * shorter => {
                        side.push(add(point, m, sign * half));
                    }
                    _ => side.extend([start, point, end]),
                }
            } else if let Some(m) = miter(n0, n1) {
                side.push(add(point, m, sign * half));
            } else {
                let from = libm::atan2f(sign * n0.y, sign * n0.x);
                let angle = libm::atan2f(turn, dot(d0, d1));
                let angle = if turn == 0.0 {
                    -sign * core::f32::consts::PI
                } else {
                    angle
                };
                let steps = libm::ceilf(
                    super::curve_segments(half) as f32 * angle.abs() / core::f32::consts::FRAC_PI_2,
                );
                side.push(start);
                for step in 1..steps as usize {
                    let at = from + angle * step as f32 / steps;
                    let out = Point2::new(libm::cosf(at), libm::sinf(at));
                    side.push(add(point, out, half));
                }
                side.push(end);
            }
        }
    }
    let [mut outer, mut inner] = sides;
    inner.reverse();
    if closed {
        alloc::vec![outer, inner]
    } else {
        outer.append(&mut inner);
        alloc::vec![outer]
    }
}
