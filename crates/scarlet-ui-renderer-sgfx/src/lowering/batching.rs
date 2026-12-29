//! Coalesce compatible transient draws across disjoint paint, preserving every
//! overlap and destination-reading barrier. Geometry already includes clipping
//! and raster snapping; large retained GPU meshes keep their replay path.
use super::*;
use core::ops::Range;

const SEARCH_WINDOW: usize = 64;
/// More places than these are brought together to draw them at once.
const MAX_RUNS: usize = 4;

struct Batch {
    draw: Draw,
    ranges: Vec<Range<usize>>,
    bounds: Option<FloatRect>,
    range_bounds: Vec<FloatRect>,
    /// One of its draws is a shape that covers much of the window.
    has_large_shape: bool,
}

impl Batch {
    /// Where its vertices are, with those together that follow each other.
    fn runs(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.ranges
            .chunk_by(|a, b| a.end == b.start)
            .map(|run| run[0].start..run[run.len() - 1].end)
    }

    /// Whether drawing it where the vertices are takes few draws.
    fn stays(&self) -> bool {
        self.runs().take(MAX_RUNS + 1).count() <= MAX_RUNS
    }
}

/// How two draws can be made as one. The first texel of an atlas is white, so
/// shapes, which are without texture coordinates, look the same drawn as masks.
fn joint_source(a: DrawSource, b: DrawSource, shape_is_large: bool) -> Option<DrawSource> {
    match (a, b) {
        _ if a == b => Some(a),
        (DrawSource::Solid, mask @ DrawSource::Glyph(_))
        | (mask @ DrawSource::Glyph(_), DrawSource::Solid)
            if !shape_is_large =>
        {
            Some(mask)
        }
        _ => None,
    }
}

pub(super) fn batch_draws(encoder: &SgfxPaintEncoder, frame: &mut LoweredFrame<'_>) -> Result<()> {
    stages::arrange(encoder, frame);
    if frame.draws.len() < 32 {
        return Ok(());
    }
    let stride = PAINT_VERTEX_STRIDE as usize;
    for index in 0..frame.draws.len() {
        let mut draw = frame.draws[index];
        let Some(bytes) = encoder.batch_vertices(&draw) else {
            continue;
        };
        if frame.vertex_bytes.len().saturating_add(bytes.len()) > MAX_FRAME_VERTICES * stride {
            continue;
        }
        append_translated_vertices(frame, &mut draw, bytes)?;
        frame.draws[index] = draw;
    }
    let mut batches: Vec<Batch> = Vec::with_capacity(frame.draws.len());
    let mut merged = false;
    let mut clear_scissors = Vec::new();
    // Reading a texture for a background of the window is not worth it.
    let large = encoder.width() as f32 * encoder.height() as f32 / 4.;
    for original in &frame.draws {
        let mut draw = *original;
        let range = if draw.vertex_buffer.is_none() {
            let start = (draw.geometry.first_vertex as usize)
                .checked_mul(stride)
                .ok_or(Error::InvalidFrame)?;
            let end = (draw.geometry.vertex_count as usize)
                .checked_mul(stride)
                .and_then(|n| start.checked_add(n))
                .ok_or(Error::InvalidFrame)?;
            if end > frame.vertex_bytes.len() {
                return Err(Error::InvalidFrame);
            }
            Some(start..end)
        } else {
            None
        };
        // Each fallback recording carries a clear-only sentinel. One per
        // scissor is sufficient for empty damage passes; duplicates consume
        // batch search slots and allocations without drawing any pixels.
        if matches!(draw.source, DrawSource::ClearOnly)
            && draw.vertex_buffer.is_none()
            && draw.offset == [0., 0.]
            && draw.map.is_none()
        {
            if clear_scissors.contains(&draw.geometry.scissor) {
                merged = true;
                continue;
            }
            clear_scissors.push(draw.geometry.scissor);
        }
        let bounds = range.as_ref().and_then(|range| {
            if draw.offset != [0., 0.]
                || draw.map.is_some()
                || matches!(draw.source, DrawSource::ClearOnly)
            {
                return None;
            }
            let b = super::retained::vertex_bounds(&frame.vertex_bytes[range.clone()]);
            let clip = draw.geometry.scissor;
            let is_backdrop = matches!(draw.source, DrawSource::Backdrop(_));
            if !is_backdrop
                && b.x >= clip.x as f32
                && b.y >= clip.y as f32
                && b.right() <= clip.x.saturating_add(clip.width) as f32
                && b.bottom() <= clip.y.saturating_add(clip.height) as f32
            {
                // Geometry already clipped by the tessellator needs no extra
                // per-item scissor. Keeping it would prevent otherwise identical
                // glyph/shape draws from sharing a batch.
                draw.geometry.scissor = PixelBounds {
                    x: 0,
                    y: 0,
                    width: encoder.width(),
                    height: encoder.height(),
                };
            }
            // Include raster edge rounding. A conservative box can only prevent
            // batching; it can never permit an overlapping draw to move.
            [b.x, b.y, b.width, b.height, b.right(), b.bottom()]
                .iter()
                .all(|v| v.is_finite())
                .then(|| FloatRect::new(b.x - 1., b.y - 1., b.width + 2., b.height + 2.))
        });
        let is_large = draw.source == DrawSource::Solid
            && bounds.is_none_or(|bounds| bounds.width * bounds.height > large);
        let mut target = None;
        // Glass is drawn on its own, but others can pass it where it is not.
        let is_backdrop = matches!(draw.source, DrawSource::Backdrop(_));
        if let Some(bounds) = bounds.filter(|_| !is_backdrop) {
            for index in (batches.len().saturating_sub(SEARCH_WINDOW)..batches.len()).rev() {
                let previous = &batches[index];
                // ClearOnly is a degenerate geometry sentinel. Keep it in the
                // stream, but it has no pixels that can overlap another draw.
                if previous.draw.stage != draw.stage {
                    break;
                }
                if matches!(previous.draw.source, DrawSource::ClearOnly) {
                    continue;
                }
                let Some(previous_bounds) = previous.bounds else {
                    break;
                };
                if previous.draw.geometry.scissor == draw.geometry.scissor
                    && let Some(source) = joint_source(
                        previous.draw.source,
                        draw.source,
                        is_large || previous.has_large_shape,
                    )
                {
                    target = Some((index, source));
                    break;
                }
                if previous_bounds.intersect(bounds).is_some()
                    && ranges_overlap(
                        previous,
                        range.as_ref().unwrap(),
                        bounds,
                        &frame.vertex_bytes,
                    )
                {
                    break;
                }
            }
        }
        if let Some((index, source)) = target {
            let batch = &mut batches[index];
            batch.draw.source = source;
            batch.has_large_shape |= is_large;
            let a = batch.bounds.unwrap();
            let b = bounds.unwrap();
            let x = a.x.min(b.x);
            let y = a.y.min(b.y);
            batch.bounds = Some(FloatRect::new(
                x,
                y,
                a.right().max(b.right()) - x,
                a.bottom().max(b.bottom()) - y,
            ));
            batch.ranges.push(range.unwrap());
            batch.range_bounds.push(bounds.unwrap());
            batch.draw.geometry.vertex_count = batch
                .draw
                .geometry
                .vertex_count
                .checked_add(draw.geometry.vertex_count)
                .ok_or(Error::FrameTooComplex)?;
            merged = true;
        } else {
            batches.push(Batch {
                draw,
                ranges: range.into_iter().collect(),
                range_bounds: bounds.into_iter().collect(),
                bounds,
                has_large_shape: is_large,
            });
        }
    }
    if !merged {
        return Ok(());
    }
    // Moving the vertices of a whole window costs more than a few draws.
    let scattered: usize = batches
        .iter()
        .filter(|batch| !batch.stays())
        .flat_map(|batch| &batch.ranges)
        .map(Range::len)
        .sum();
    let total = frame.vertex_bytes.len();
    let in_place = scattered <= total / 4 && total + scattered <= MAX_FRAME_VERTICES * stride;
    let mut bytes = if in_place {
        core::mem::take(&mut frame.vertex_bytes)
    } else {
        Vec::with_capacity(total)
    };
    let mut draws = Vec::with_capacity(batches.len());
    let place = |bytes: Range<usize>| -> Result<(u32, u32)> {
        let number = |bytes: usize| u32::try_from(bytes / stride);
        let (first, count) = (number(bytes.start), number(bytes.len()));
        Ok((
            first.map_err(|_| Error::FrameTooComplex)?,
            count.map_err(|_| Error::FrameTooComplex)?,
        ))
    };
    for batch in batches {
        let mut draw = batch.draw;
        if draw.vertex_buffer.is_some() {
            draws.push(draw);
            continue;
        }
        if in_place && batch.stays() {
            for run in batch.runs() {
                (draw.geometry.first_vertex, draw.geometry.vertex_count) = place(run)?;
                draws.push(draw);
            }
            continue;
        }
        let first = bytes.len();
        for range in batch.ranges {
            if bytes.len().saturating_add(range.len()) > MAX_FRAME_VERTICES * stride {
                return Err(Error::FrameTooComplex);
            }
            if in_place {
                bytes.extend_from_within(range);
            } else {
                bytes.extend_from_slice(&frame.vertex_bytes[range]);
            }
        }
        (draw.geometry.first_vertex, draw.geometry.vertex_count) = place(first..bytes.len())?;
        draws.push(draw);
    }
    frame.vertex_bytes = bytes;
    frame.draws = draws;
    Ok(())
}

pub(super) fn append_translated_vertices(
    frame: &mut LoweredFrame<'_>,
    draw: &mut Draw,
    bytes: &[u8],
) -> Result<()> {
    let stride = PAINT_VERTEX_STRIDE as usize;
    if frame.vertex_bytes.len().saturating_add(bytes.len()) > MAX_FRAME_VERTICES * stride {
        return Err(Error::FrameTooComplex);
    }
    let start = frame.vertex_bytes.len();
    frame.vertex_bytes.extend_from_slice(bytes);
    // Replay offsets already include per-source raster snapping.
    for vertex in frame.vertex_bytes[start..].chunks_exact_mut(stride) {
        for (axis, offset) in draw.offset.iter().enumerate() {
            let at = axis * 4;
            let value = f32::from_le_bytes(vertex[at..at + 4].try_into().unwrap()) + offset;
            vertex[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    draw.geometry.first_vertex = (start / stride) as u32;
    draw.vertex_buffer = None;
    draw.offset = [0., 0.];
    Ok(())
}

// A hollow border's bounding box overlaps its label even though its triangles
// do not. Refine only ambiguous boxes, and stop conservatively at a fixed work
// budget so an adversarial mesh cannot make batching quadratic in vertex count.
fn ranges_overlap(
    previous: &Batch,
    current: &Range<usize>,
    bounds: FloatRect,
    bytes: &[u8],
) -> bool {
    let triangle_bytes = PAINT_VERTEX_STRIDE as usize * 3;
    let mut budget = 16384usize;
    for (range, prior_bounds) in previous.ranges.iter().zip(&previous.range_bounds) {
        if prior_bounds.intersect(bounds).is_none() {
            continue;
        }
        for a in bytes[range.clone()].chunks_exact(triangle_bytes) {
            let a = triangle_bounds(a);
            if a.intersect(bounds).is_none() {
                continue;
            }
            for b in bytes[current.clone()].chunks_exact(triangle_bytes) {
                if budget == 0 {
                    return true;
                }
                budget -= 1;
                if a.intersect(triangle_bounds(b)).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

fn triangle_bounds(bytes: &[u8]) -> FloatRect {
    let b = super::retained::vertex_bounds(bytes);
    FloatRect::new(b.x - 1., b.y - 1., b.width + 2., b.height + 2.)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use scarlet_ui_core::geometry::{Point, Rect};

    #[test]
    fn batched_retained_draws_match_ordered_gpu_pixels_at_fractional_scales() {
        super::super::ensure_test_font();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let Some(adapter) = pollster::block_on(instance.request_adapter(&Default::default()))
        else {
            assert!(
                std::env::var_os("SCARLET_REQUIRE_GPU_TESTS").is_none(),
                "GPU required"
            );
            return;
        };
        eprintln!("batch pixel-test adapter: {:?}", adapter.get_info());
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
        let context = sgfx_backend_wgpu::Device::new(device, queue).create_context();
        let queue = context.create_queue();
        for scale in [1000, 1250, 2000] {
            for (phase, cached) in [
                (0., true),
                (0.25, true),
                (-0.75, true),
                (0., false),
                (0.25, false),
                (-0.75, false),
            ] {
                let (width, height) = (240 * scale / 1000, 120 * scale / 1000);
                let mut encoder = SgfxPaintEncoder::new(width, height, false).unwrap();
                let mut resources = context.create_resources(encoder.resource_table());
                let targets = [
                    encoder.target_texture(0).unwrap(),
                    encoder.target_texture(1).unwrap(),
                ];
                for target in targets {
                    resources
                        .map_image(
                            target,
                            context
                                .create_image(width, height, TextureFormat::Bgra8Unorm)
                                .unwrap(),
                        )
                        .unwrap();
                }
                let mut paint = PaintContext::new();
                // Inherited opacity forces the flat fallback, including its
                // per-recording clear-only sentinels, instead of cached meshes.
                if !cached {
                    paint.set_opacity(0.75);
                }
                paint.push_rounded_clip(Rect::from_xywh(3., 2., 232., 110.), 5.);
                if cached && phase != 0. {
                    // Fill the GPU slot budget in the same frame so the labels
                    // below exercise CPU-record replay at fractional origins.
                    for _ in 0..super::super::retained::MAX_RETAINED_MESHES {
                        let mut tiny = PaintContext::new();
                        tiny.fill_rect(
                            Rect::from_xywh(5., 5., 1., 1.),
                            UiColor::rgba(20, 30, 40, 30),
                        );
                        paint.draw_display_list(Point::ZERO, tiny.into_display_list());
                    }
                }
                for i in 0..40 {
                    let mut local = PaintContext::new();
                    // Some neighboring cells overlap; alpha and text make any
                    // illegal painter-order change observable in the readback.
                    local.fill_rounded_rect(
                        Rect::from_xywh(0., 0., if i % 3 == 0 { 32. } else { 24. }, 18.),
                        0.,
                        UiColor::rgba(40 + i * 3, 100, 170, 128),
                    );
                    local.draw_text(
                        Point::new(1.25, 2.5),
                        "ab",
                        UiColor::rgba(230, 240, 250, 200),
                        10.,
                    );
                    local.stroke_rounded_rect(
                        Rect::from_xywh(0., 0., if i % 3 == 0 { 32. } else { 24. }, 18.),
                        0.,
                        1.,
                        UiColor::rgba(240, 70, 90, 180),
                    );
                    paint.draw_display_list(
                        Point::new((i % 8) as f32 * 28. + phase, (i / 8) as f32 * 20. + phase),
                        local.into_display_list(),
                    );
                    if i == 19 {
                        let mut filter = PaintContext::new();
                        filter.backdrop_filter_rounded_rect(
                            Rect::from_xywh(12., 14., 110., 42.),
                            3.,
                            3.,
                            UiColor::rgba(0, 0, 0, 0),
                        );
                        paint.draw_display_list(Point::ZERO, filter.into_display_list());
                    }
                }
                paint.pop_clip();
                let full = PixelBounds {
                    x: 0,
                    y: 0,
                    width,
                    height,
                };
                // Warm admission before comparing both retained replay paths.
                encoder.advance_frame_serial();
                encoder
                    .lower_retained(&mut queue.executor(&mut resources), &paint, scale, full)
                    .unwrap();
                let mut counts = [0; 2];
                for slot in 0..2 {
                    encoder.advance_frame_serial();
                    encoder.backdrop_pixels = 0;
                    encoder.backdrop_filters = 0;
                    encoder.optical_vertices = 0;
                    encoder.backdrop_fallbacks = 0;
                    let mut frame = encoder
                        .lower_retained(&mut queue.executor(&mut resources), &paint, scale, full)
                        .unwrap();
                    if cached && phase != 0. {
                        assert!(encoder.has_cpu_meshes());
                    }
                    if slot == 1 {
                        batch_draws(&encoder, &mut frame).unwrap();
                    } else {
                        stages::keep_order(&mut frame);
                    }
                    counts[slot] = frame
                        .draws
                        .iter()
                        .filter(|d| !matches!(d.source, DrawSource::ClearOnly))
                        .count();
                    encoder
                        .submit(
                            &mut queue.executor(&mut resources),
                            targets[slot],
                            UiColor::rgb(10, 20, 30),
                            &[full],
                            &frame,
                        )
                        .unwrap();
                }
                let before = resources.read_texture(targets[0]).unwrap();
                let after = resources.read_texture(targets[1]).unwrap();
                let max = before
                    .iter()
                    .zip(&after)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(
                    max <= 1,
                    "scale={scale}, phase={phase}, max pixel difference={max}"
                );
                assert!(
                    counts[1] < counts[0],
                    "expected draw coalescing: {counts:?}"
                );
            }
        }
    }
}
