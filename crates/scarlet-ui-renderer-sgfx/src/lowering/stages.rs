//! The order in which a frame with glass is drawn.
//!
//! Glass reads what has been drawn, so the pass that draws it has to end
//! first. A pass for each of them, and three more to blur, make a list of
//! controls slow. Most of them do not see each other, though. Here every draw
//! gets the earliest stage in which all that it depends on is finished. What
//! glass of one stage reads is copied and blurred at once, and the glass is
//! then drawn in the same pass as everything else of that stage.
use super::*;
use core::ops::Range;

/// Side of the squares of the target that are looked at as a whole.
const CELL: u32 = 8;

struct Grid {
    columns: usize,
    rows: usize,
    /// The last stage that draws in each cell, and the last that reads it.
    drawn: Vec<u32>,
    read: Vec<u32>,
}

impl Grid {
    fn new(width: u32, height: u32) -> Self {
        let columns = width.div_ceil(CELL) as usize;
        let rows = height.div_ceil(CELL) as usize;
        Self {
            columns,
            rows,
            drawn: alloc::vec![0; columns * rows],
            read: alloc::vec![0; columns * rows],
        }
    }

    /// The cells around an area, row by row.
    fn cells(&self, area: PixelBounds) -> impl Iterator<Item = Range<usize>> + use<> {
        let columns = self.columns;
        let left = ((area.x / CELL) as usize).min(columns);
        let right = (area.x.saturating_add(area.width).div_ceil(CELL) as usize).min(columns);
        let top = ((area.y / CELL) as usize).min(self.rows);
        let bottom = (area.y.saturating_add(area.height).div_ceil(CELL) as usize).min(self.rows);
        (top..bottom).map(move |row| row * columns + left..row * columns + right.max(left))
    }

    fn last(values: &[u32], cells: impl Iterator<Item = Range<usize>>) -> u32 {
        cells
            .flat_map(|cells| &values[cells])
            .copied()
            .max()
            .unwrap_or(0)
    }

    fn set(values: &mut [u32], cells: impl Iterator<Item = Range<usize>>, stage: u32) {
        for cells in cells {
            values[cells].fill(stage);
        }
    }
}

/// Give each draw its stage, and put the draws in the order of these. Draws
/// that touch each other keep theirs.
pub(super) fn arrange(encoder: &SgfxPaintEncoder, frame: &mut LoweredFrame<'_>) {
    if !frame
        .draws
        .iter()
        .any(|draw| matches!(draw.source, DrawSource::Backdrop(_)))
    {
        return;
    }
    let mut grid = Grid::new(encoder.width, encoder.height);
    // Everything comes after a filter that is not shared.
    let mut floor = 0;
    let mut last = 0;
    // Vertices to blur with, by stage.
    let mut work: Vec<u32> = Vec::new();
    let mut working: Vec<(usize, u32)> = Vec::new();
    for index in 0..frame.draws.len() {
        let draw = frame.draws[index];
        let bounds = draw_bounds(encoder, &draw, &frame.vertex_bytes);
        let mut stage = floor;
        if let Some(bounds) = bounds {
            stage = stage
                .max(Grid::last(&grid.drawn, grid.cells(bounds)))
                .max(Grid::last(&grid.read, grid.cells(bounds)));
        }
        if let DrawSource::Backdrop(filter) = draw.source {
            // Parts of the target that it is not in need not blur for it.
            if let Some(bounds) = bounds {
                frame.draws[index].geometry.scissor = bounds;
            }
            let area = filter.bounds();
            // The images to blur in have room for one filter at each place.
            stage = stage
                .max(Grid::last(&grid.drawn, grid.cells(area)) + 1)
                .max(Grid::last(&grid.read, grid.cells(area)) + 1);
            if let Some(image) = filter.working() {
                for (other, used) in &working {
                    if *other == image {
                        stage = stage.max(used + 1);
                    }
                }
            }
            if filter.is_analytic() {
                stage = last + 1;
                floor = stage + 1;
            }
            let vertices = encoder.backdrop_work_vertices(filter);
            loop {
                if work.len() <= stage as usize {
                    work.resize(stage as usize + 1, 0);
                }
                let used = &mut work[stage as usize];
                if *used == 0 || *used + vertices <= backdrop::WORK_CAPACITY {
                    *used += vertices;
                    break;
                }
                stage += 1;
            }
            if let Some(image) = filter.working() {
                working.push((image, stage));
            }
            let cells = grid.cells(area);
            Grid::set(&mut grid.read, cells, stage);
        }
        if let Some(bounds) = bounds {
            let cells = grid.cells(bounds);
            Grid::set(&mut grid.drawn, cells, stage);
        }
        last = last.max(stage);
        frame.draws[index].stage = stage;
    }
    frame.draws.sort_by_key(|draw| draw.stage);
}

/// Leave the draws in their order, with a stage for each filter.
#[cfg(test)]
pub(super) fn keep_order(frame: &mut LoweredFrame<'_>) {
    let mut stage = 0;
    for draw in &mut frame.draws {
        stage += u32::from(matches!(draw.source, DrawSource::Backdrop(_)));
        draw.stage = stage;
    }
}

/// The pixels a draw can touch, or `None` if there are none.
fn draw_bounds(encoder: &SgfxPaintEncoder, draw: &Draw, bytes: &[u8]) -> Option<PixelBounds> {
    let scissor = draw.geometry.scissor;
    if matches!(draw.source, DrawSource::ClearOnly) {
        return None;
    }
    let range = || {
        let stride = PAINT_VERTEX_STRIDE as usize;
        let start = (draw.geometry.first_vertex as usize).checked_mul(stride)?;
        let end = start.checked_add((draw.geometry.vertex_count as usize).checked_mul(stride)?)?;
        bytes.get(start..end)
    };
    let bounds = if draw.map.is_some() {
        None
    } else if draw.vertex_buffer.is_none() {
        range().map(retained::vertex_bounds)
    } else {
        encoder.buffer_bounds(draw)
    };
    let Some(bounds) = bounds else {
        return Some(scissor);
    };
    let (x, y) = (bounds.x + draw.offset[0], bounds.y + draw.offset[1]);
    let (right, bottom) = (x + bounds.width, y + bounds.height);
    if ![x, y, right, bottom].iter().all(|value| value.is_finite()) {
        return Some(scissor);
    }
    // With room for soft edges and for rounding.
    let left = libm::floorf(x - 1.).max(0.) as u32;
    let top = libm::floorf(y - 1.).max(0.) as u32;
    intersect_bounds(
        PixelBounds {
            x: left,
            y: top,
            width: (libm::ceilf(right + 1.).max(0.) as u32).saturating_sub(left),
            height: (libm::ceilf(bottom + 1.).max(0.) as u32).saturating_sub(top),
        },
        scissor,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lowering::tests::RecordingExecutor;
    use scarlet_ui_core::geometry::Rect;

    const FULL: PixelBounds = PixelBounds {
        x: 0,
        y: 0,
        width: 400,
        height: 400,
    };

    fn glass(paint: &mut PaintContext<'_>, x: f32, y: f32) {
        paint.fill_rect(Rect::from_xywh(x + 4., y + 4., 12., 8.), UiColor::BLUE);
        paint.refractive_glass_rounded_rect(
            Rect::from_xywh(x, y, 40., 20.),
            8.,
            6.,
            UiColor::WHITE.with_opacity(0.4),
            1.,
        );
    }

    fn passes(paint: &PaintContext<'_>) -> usize {
        let mut renderer = SgfxPaintEncoder::new(400, 400, false).unwrap();
        let mut executor = RecordingExecutor::default();
        renderer
            .encode_frame(
                &mut executor,
                0,
                None,
                paint,
                UiColor::WHITE,
                1000,
                &[(0, 0, 400, 400)],
            )
            .unwrap();
        let kinds = executor.command_kinds.iter().flatten();
        kinds.filter(|kind| **kind == "begin-pass").count()
    }

    #[test]
    fn glass_apart_from_each_other_shares_its_passes() {
        for count in [1, 4, 12] {
            let mut paint = PaintContext::new();
            for index in 0..count {
                glass(
                    &mut paint,
                    10. + 100. * (index % 3) as f32,
                    10. + 60. * (index / 3) as f32,
                );
            }
            // What is below, two to blur, and the glass with what is above.
            assert_eq!(passes(&paint), 4, "{count}");
        }
    }

    #[test]
    fn glass_on_glass_waits_for_it() {
        let mut paint = PaintContext::new();
        for _ in 0..3 {
            glass(&mut paint, 50., 50.);
        }
        assert_eq!(passes(&paint), 1 + 3 * 3);
    }

    #[test]
    fn draws_that_touch_keep_their_order() {
        let mut renderer = SgfxPaintEncoder::new(400, 400, false).unwrap();
        let mut paint = PaintContext::new();
        // Pairs of a place and what is drawn there, in turn.
        for x in [0., 130., 260.] {
            glass(&mut paint, x, 50.);
            glass(&mut paint, x + 20., 60.);
            paint.fill_rect(Rect::from_xywh(x, 40., 90., 60.), UiColor::RED);
        }
        let mut frame = renderer.lower(&paint, 1000, FULL).unwrap();
        let before = frame.draws.clone();
        arrange(&renderer, &mut frame);
        let place = |draw: &Draw| {
            let same = |other: &Draw| {
                other.geometry.first_vertex == draw.geometry.first_vertex
                    && other.vertex_buffer == draw.vertex_buffer
                    && other.offset == draw.offset
            };
            before.iter().position(same).unwrap()
        };
        let bounds: Vec<_> = frame
            .draws
            .iter()
            .map(|draw| {
                let own = draw_bounds(&renderer, draw, &frame.vertex_bytes);
                match draw.source {
                    DrawSource::Backdrop(filter) => Some(filter.bounds()),
                    _ => own,
                }
            })
            .collect();
        for (at, draw) in frame.draws.iter().enumerate() {
            for (other_at, other) in frame.draws.iter().enumerate().skip(at + 1) {
                let touch = bounds[at]
                    .zip(bounds[other_at])
                    .is_some_and(|(a, b)| intersect_bounds(a, b).is_some());
                assert!(!touch || place(draw) < place(other));
                if touch && matches!(other.source, DrawSource::Backdrop(_)) {
                    assert!(draw.stage < other.stage, "glass reads finished passes");
                }
            }
        }
        let stages = frame.draws.last().unwrap().stage;
        assert_eq!(stages, 2, "and each place does not wait for the others");
    }

    #[test]
    fn a_part_without_any_draw_is_still_cleared() {
        let mut paint = PaintContext::new();
        glass(&mut paint, 10., 10.);
        let mut renderer = SgfxPaintEncoder::new(400, 400, false).unwrap();
        let mut frame = renderer.lower(&paint, 1000, FULL).unwrap();
        arrange(&renderer, &mut frame);
        frame
            .draws
            .retain(|draw| matches!(draw.source, DrawSource::Backdrop(_)));
        let target = renderer.target_texture(0).unwrap();
        let mut executor = RecordingExecutor::default();
        let area = PixelBounds {
            x: 200,
            y: 200,
            width: 50,
            height: 50,
        };
        renderer
            .submit(&mut executor, target, UiColor::WHITE, &[area], &frame)
            .unwrap();
        let kinds: Vec<_> = executor.command_kinds.iter().flatten().collect();
        assert_eq!(kinds.iter().filter(|k| ***k == "begin-pass").count(), 1);
        assert_eq!(kinds.iter().filter(|k| ***k == "draw").count(), 1);
    }
}
