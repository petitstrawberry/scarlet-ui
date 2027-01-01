//! Joined strokes of the CPU renderer.
use super::*;

/// Paint a line of more than two points so that no part of it, corners
/// included, is covered twice.
pub(super) fn stroke_polyline(
    buffer: &mut Buffer,
    path: &[Point],
    width: f32,
    color: Color,
    clip: Option<Rect>,
    corners: &mut Vec<Point>,
    coverage: &mut Vec<f32>,
) {
    if color.a <= 0.0
        || !width.is_finite()
        || width <= 0.0
        || path.iter().any(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return;
    }
    let count = open_line_points(path);
    let closed = count.is_none();
    let mut line: Vec<Point> = Vec::from(&path[..count.unwrap_or(path.len())]);
    line.dedup();
    while closed && line.len() > 1 && line.first() == line.last() {
        line.pop();
    }
    let half = width * 0.5;
    // The stroke is the union of these convex pieces, given by where the
    // corners of each end.
    corners.clear();
    let mut ends: Vec<usize> = Vec::new();
    let count = line.len();
    let step = |from: Point, to: Point| {
        let (x, y) = (to.x - from.x, to.y - from.y);
        let length = libm::sqrtf(x * x + y * y).max(f32::MIN_POSITIVE);
        (x / length * half, y / length * half)
    };
    for index in 0..count {
        let (from, to) = (line[index], line[(index + 1) % count]);
        let last = index + 1 == count;
        if last && !closed && count > 1 {
            break;
        }
        // A single point is a square.
        let (dx, dy) = if count == 1 {
            (half, 0.0)
        } else {
            step(from, to)
        };
        let head = !closed && index == 0;
        let tail = !closed && index + 2 >= count;
        let head = if head || count == 1 { 1.0 } else { 0.0 };
        let tail = if tail || count == 1 { 1.0 } else { 0.0 };
        let a = Point::new(from.x - dx * head, from.y - dy * head);
        let b = Point::new(to.x + dx * tail, to.y + dy * tail);
        corners.extend([
            Point::new(a.x - dy, a.y + dx),
            Point::new(b.x - dy, b.y + dx),
            Point::new(b.x + dy, b.y - dx),
            Point::new(a.x + dy, a.y - dx),
        ]);
        ends.push(corners.len());
        if count == 1 || (last || index + 2 == count) && !closed {
            break;
        }
        // The corner at the end of this part, on the outside of the turn.
        let (ex, ey) = step(to, line[(index + 2) % count]);
        let (turn, along) = (dx * ey - dy * ex, dx * ex + dy * ey);
        let side = if turn > 0.0 { -1.0 } else { 1.0 };
        let (n0, n1) = ((-dy * side, dx * side), (-ey * side, ex * side));
        corners.push(to);
        corners.push(Point::new(to.x + n0.0, to.y + n0.1));
        let size = 1.0 + along / (half * half);
        if size >= 0.5 {
            corners.push(Point::new(
                to.x + (n0.0 + n1.0) / size,
                to.y + (n0.1 + n1.1) / size,
            ));
        } else {
            let start = libm::atan2f(n0.1, n0.0);
            let angle = libm::atan2f(turn.abs(), along) * -side;
            let steps = (libm::ceilf(libm::sqrtf(half) * 2.0) as usize).clamp(4, 64) * 2;
            corners.extend((1..steps).map(|step| {
                let at = start + angle * step as f32 / steps as f32;
                Point::new(to.x + half * libm::cosf(at), to.y + half * libm::sinf(at))
            }));
        }
        corners.push(Point::new(to.x + n1.0, to.y + n1.1));
        ends.push(corners.len());
    }

    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut pieces: Vec<(f32, f32, usize, usize)> = Vec::with_capacity(ends.len());
    let mut first = 0;
    for &end in &ends {
        let (mut top, mut bottom) = (f32::MAX, f32::MIN);
        for p in &corners[first..end] {
            top = top.min(p.y);
            bottom = bottom.max(p.y);
            bounds[0] = bounds[0].min(p.x);
            bounds[2] = bounds[2].max(p.x);
        }
        bounds[1] = bounds[1].min(top);
        bounds[3] = bounds[3].max(bottom);
        pieces.push((top, bottom, first, end));
        first = end;
    }
    pieces.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let bounds = Rect::from_xywh(
        bounds[0],
        bounds[1],
        bounds[2] - bounds[0],
        bounds[3] - bounds[1],
    );
    let (left, top, right, bottom) = raster_bounds(buffer, bounds, clip);
    if right <= left || bottom <= top {
        return;
    }
    let clip = clip.map(|rect| ClipRegion {
        rect,
        corner_radius: 0.0,
    });
    coverage.resize((right - left) as usize + 1, 0.0);
    let mut next = 0;
    let mut active: Vec<(f32, f32, usize, usize)> = Vec::new();
    let mut spans: Vec<(f32, f32)> = Vec::new();
    for y in top..bottom {
        coverage.fill(0.0);
        while next < pieces.len() && pieces[next].0 < (y + 1) as f32 {
            active.push(pieces[next]);
            next += 1;
        }
        active.retain(|piece| piece.1 > y as f32);
        for sample in 0..COVERAGE_SAMPLES {
            let yc = y as f32 + (sample as f32 + 0.5) * COVERAGE_WEIGHT;
            let clip_span = match clip {
                Some(clip) => match clip_span_at(clip, yc) {
                    None => continue,
                    span => span,
                },
                None => None,
            };
            spans.clear();
            for &(_, _, first, end) in &active {
                let points = &corners[first..end];
                let (mut low, mut high) = (f32::MAX, f32::MIN);
                for (index, p0) in points.iter().enumerate() {
                    let p1 = points[(index + 1) % points.len()];
                    if (p0.y <= yc) != (p1.y <= yc) {
                        let x = p0.x + (yc - p0.y) / (p1.y - p0.y) * (p1.x - p0.x);
                        low = low.min(x);
                        high = high.max(x);
                    }
                }
                if high > low {
                    spans.push((low, high));
                }
            }
            spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let mut whole: Option<(f32, f32)> = None;
            for &(low, high) in &spans {
                match &mut whole {
                    Some(span) if low <= span.1 => span.1 = span.1.max(high),
                    _ => {
                        if let Some(span) = whole.replace((low, high)) {
                            add_clipped_span(coverage, left, span, clip_span);
                        }
                    }
                }
            }
            if let Some(span) = whole {
                add_clipped_span(coverage, left, span, clip_span);
            }
        }
        blend_coverage_row(buffer, y, left, coverage, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: f32 = 100.;

    fn drawn(paint: impl Fn(&mut PaintContext)) -> Vec<[f32; 4]> {
        let mut context = PaintContext::new();
        paint(&mut context);
        let mut renderer = CpuPaintRenderer::new(Size::new(SIDE, SIDE), 1000, Color::WHITE);
        renderer.execute(&context);
        let pixels = renderer.buffer().as_slice().iter();
        pixels
            .map(|pixel| pixel.to_le_bytes().map(|value| value as f32 / 255.))
            .collect()
    }

    fn at(pixels: &[[f32; 4]], x: usize, y: usize) -> f32 {
        pixels[y * SIDE as usize + x][0]
    }

    fn points(list: &[(f32, f32)]) -> Vec<Point> {
        list.iter().map(|&(x, y)| Point::new(x, y)).collect()
    }

    #[test]
    fn a_translucent_stroke_is_even_where_it_bends_and_crosses() {
        let line = points(&[(15., 15.), (80., 85.), (85., 20.), (20., 80.)]);
        for closed in [false, true] {
            let pixels = drawn(|paint| {
                let color = Color::BLACK.with_opacity(0.5);
                if closed {
                    paint.stroke_path(line.clone(), 8., color);
                } else {
                    paint.stroke_line(line.clone(), 8., color);
                }
            });
            let darkest = pixels.iter().map(|p| p[0]).fold(1., f32::min);
            assert!((darkest - 0.5).abs() < 0.01, "{darkest}");
            for (x, y) in [(80, 84), (84, 21), (53, 50)] {
                assert!((at(&pixels, x, y) - 0.5).abs() < 0.01, "{x}, {y}");
            }
            // From the last point back to the first one.
            assert_eq!(at(&pixels, 17, 50) < 0.6, closed);
        }
    }

    #[test]
    fn a_line_goes_back_over_its_points() {
        for count in 2..6 {
            let line: Vec<_> = (0..count).map(|i| Point::new(i as f32, 1.)).collect();
            let mut paint = PaintContext::new();
            paint.stroke_line(line.clone(), 2., Color::BLACK);
            let PaintCommand::StrokePath { path, .. } = &paint.commands()[0] else {
                panic!();
            };
            assert_eq!(path.len(), 2 * count - 2);
            assert_eq!(path[..count], line);
            if count > 2 {
                assert_eq!(open_line_points(path), Some(count));
            }
        }
        let square = points(&[(0., 0.), (1., 0.), (1., 1.), (0., 1.)]);
        assert_eq!(open_line_points(&square), None);
        for short in [points(&[]), points(&[(5., 5.)])] {
            drawn(|paint| paint.stroke_line(short.clone(), 2., Color::BLACK));
        }
    }

    #[test]
    fn arcs_cover_their_part_of_a_ring() {
        use core::f32::consts::{PI, TAU};
        for (start, sweep) in [
            (0., PI / 2.),
            (1., -2.),
            (2., 4.5),
            (0.3, TAU - 0.45),
            (0.3, TAU - 0.2),
            (0.3, 0.02 - TAU),
            (0., TAU),
            (0., -9.),
        ] {
            let pixels = drawn(|paint| {
                paint.stroke_arc(Point::new(50., 50.), 30., start, sweep, 12., Color::BLACK)
            });
            for y in 0..SIDE as usize {
                for x in 0..SIDE as usize {
                    let (dx, dy) = (x as f32 - 49.5, y as f32 - 49.5);
                    let around = (dy.atan2(dx) - start) * sweep.signum();
                    let on_arc = around.rem_euclid(TAU) <= sweep.abs();
                    // Distance to the middle of the line.
                    let end = |angle: f32| (dx - 30. * angle.cos()).hypot(dy - 30. * angle.sin());
                    let distance = if on_arc {
                        (dx.hypot(dy) - 30.).abs()
                    } else {
                        end(start).min(end(start + sweep))
                    };
                    let value = at(&pixels, x, y);
                    if distance < 5.2 {
                        assert!(value < 0.02, "{start} {sweep}: {value} at {x}, {y}");
                    } else if distance > 6.8 {
                        assert!(value > 0.98, "{start} {sweep}: {value} at {x}, {y}");
                    }
                }
            }
        }
    }
}
