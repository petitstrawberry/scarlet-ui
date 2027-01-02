//! Full-resolution retained scroll layers. Cold/changed/exposed exact-phase
//! tiles are drawn on the GPU; warm interiors only composite their textures.
//! Viewport-boundary dependencies replay in paint order. No CPU raster upload.
use scarlet_ui_core::backend::RecordedPaint;
use super::*;
use crate::geometry::{ceil_pixel, floor_pixel};
use scarlet_ui_core::{
    geometry::{Point, Rect},
    graphics::{on_pixel, pixel_grid_origin},
    backend::DisplayList,
};
use sgfx_core::ir::{BlendComponent, BlendFactor, BlendOp};

const SIDE: u32 = 512;
/// The slots of a tile that is as wide as what it shows. Everything beside each
/// other is then drawn at once instead of tile by tile.
pub(super) const MAX_COLUMNS: u32 = 4;
// In units of `SIDE` by `SIDE` pixels.
const BASE_TILES: usize = 64;
// Full-resolution exact-phase variants need a larger visible working set on
// Retina displays. Allocate lazily from 64..128 MiB; reuse immutable resource
// slots instead of cycling through whole phases on each subpixel scroll.
const MAX_TILES: usize = 128;
const MAX_TILE_DEPTH: usize = 8;
/// Changed regions of a tile that are drawn on their own.
const MAX_TILE_PASSES: usize = 4;

// Failed cold tiles must not be retried at the same density every frame.
// Plans hold weak recordings; immutable revisions and DPI changes get a new plan.
// Texture slots remain bounded independently of the number of page controls.
pub(super) struct LayerPlan {
    source: Weak<DisplayList>,
    scale: u32,
    extent: u32,
    /// The most columns that its tiles may have.
    columns: u32,
}

pub(super) struct Tile {
    list: u64,
    cache_identity: u64,
    // Snapshot of exactly the pixels in this tile; no chain to older revisions.
    // Released with this bounded LRU slot, even if its element was removed.
    recording: Option<Arc<DisplayList>>,
    scale: u32,
    padding: u32,
    extent: u32,
    /// How many extents it is wide.
    columns: u32,
    phase: [u32; 2],
    x: i32,
    y: i32,
    /// The part of the texture that has been drawn so far.
    filled: PixelBounds,
    texture: TextureId,
    /// How many sides the texture is wide.
    room: u32,
    used: u64,
}

/// A tile that comes into view gets as much as is visible of it, and the rest
/// when that is. Drawing all of it at once makes that one frame a heavy one.
const FILL_STEP: u32 = 256;
const UNFILLED: PixelBounds = PixelBounds {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};

/// What to fill a tile up to, given the part from `left` and `top` to `right`
/// and `bottom` that is visible now.
fn filled_with(filled: PixelBounds, visible: [f32; 4], size: [u32; 2]) -> PixelBounds {
    let [left, top] = [visible[0], visible[1]].map(|v| v.max(0.) as u32 / FILL_STEP * FILL_STEP);
    let end = |v: f32, size| {
        (libm::ceilf(v.max(0.)) as u32)
            .next_multiple_of(FILL_STEP)
            .min(size)
    };
    let [right, bottom] = [end(visible[2], size[0]), end(visible[3], size[1])];
    let needed = PixelBounds {
        x: left.min(right),
        y: top.min(bottom),
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    };
    match filled {
        UNFILLED => needed,
        _ => super::bounding_area(&[filled, needed]).unwrap_or(needed),
    }
}

/// How much of a layer has to be drawn again from frame to frame.
///
/// Tiles pay off when most of them stay as they are. While everything changes,
/// they only add a detour on the way to the screen.
pub(super) struct Activity {
    recording: Arc<DisplayList>,
    scale: u32,
    phase: [u32; 2],
    /// The visible part of the layer, in physical pixels from its origin.
    shown: FloatRect,
    /// A moving average of how much tiles would draw, compared to the visible
    /// part. The latest frame counts for a quarter of it.
    work: f32,
    direct: bool,
    /// The frames since the last look at what tiles would draw.
    unchecked: u8,
    used: u64,
}
/// How often a layer without tiles is looked at whether tiles would pay off.
const DIRECT_FRAMES_PER_CHECK: u8 = 4;
const MAX_ACTIVITIES: usize = 16;
/// What it costs to draw anything into a tile, in parts of the visible layer.
const TILE_COST: f32 = 0.06;

/// Where a layer with tiles that are always whole was in the frame before.
pub(super) struct Motion {
    cache_identity: u64,
    scale: u32,
    phase: [u32; 2],
    offset: [f32; 2],
    used: u64,
}
/// Tiles that were not visible for as many frames may go for the next row.
const FRAMES_TO_KEEP: u64 = 8;

/// The tiles that a layer consists of.
#[derive(Clone, Copy)]
struct Grid {
    /// Width and height of a tile without its padding.
    side: [u32; 2],
    padding: u32,
    /// The first and the one after the last tile that are visible.
    x: [i32; 2],
    y: [i32; 2],
}

impl Grid {
    /// The part of the layer that the tiles cover, with some room.
    fn covered(&self, factor: f32, phase: [f32; 2]) -> Rect {
        let start = |tile: i32, side: u32, phase| {
            (tile as f32 * side as f32 - self.padding as f32) / factor - phase - 1.
        };
        let length = |[first, end]: [i32; 2], side: u32| {
            ((end - first) as f32 * side as f32 + 2. * self.padding as f32) / factor + 2.
        };
        Rect::from_xywh(
            start(self.x[0], self.side[0], phase[0]),
            start(self.y[0], self.side[1], phase[1]),
            length(self.x, self.side[0]),
            length(self.y, self.side[1]),
        )
    }

    fn places(self) -> impl Iterator<Item = (i32, i32)> {
        let [x0, x1] = self.x;
        (self.y[0]..self.y[1]).flat_map(move |y| (x0..x1).map(move |x| (x, y)))
    }

    /// The row or column that is visible next when a layer goes on moving, and
    /// how many of its tiles to draw in a frame to have them in time.
    fn next(
        self,
        moved: [f32; 2],
        bounds: FloatRect,
        visible: FloatRect,
        offset: [f32; 2],
    ) -> (Self, u32) {
        let none = (
            Self {
                x: [self.x[0]; 2],
                ..self
            },
            0,
        );
        let vertical = moved[1].abs() >= moved[0].abs();
        let axis = usize::from(vertical);
        let (moved, side) = (moved[axis], self.side[axis] as f32);
        let ([start, end], across) = if vertical {
            (self.y, self.x)
        } else {
            (self.x, self.y)
        };
        let count = (across[1] - across[0]).max(0) as f32;
        // A jump of a row and more has nothing to draw ahead for.
        if moved == 0. || moved.abs() >= side || count == 0. || start == end {
            return none;
        }
        let range = |rect: FloatRect| match vertical {
            true => (rect.y, rect.bottom()),
            false => (rect.x, rect.right()),
        };
        let ((from, to), (shown_from, shown_to)) = (range(bounds), range(visible));
        // What is above or on the left becomes visible when the layer moves on.
        let next = if moved > 0. { start - 1 } else { end };
        let edge = offset[axis] + next as f32 * side;
        if edge + side <= from || edge >= to {
            return none;
        }
        // Not before it is time, as it may never become visible.
        let distance = (edge - shown_to).max(shown_from - edge - side);
        if distance > moved.abs() * (count + 1.) * 2. {
            return none;
        }
        let each = libm::ceilf(count * moved.abs() / side).clamp(1., count);
        let next = [next, next + 1];
        let grid = if vertical {
            Self { y: next, ..self }
        } else {
            Self { x: next, ..self }
        };
        (grid, each as u32)
    }

    fn count(&self) -> i64 {
        i64::from(self.x[1] - self.x[0]) * i64::from(self.y[1] - self.y[0])
    }

    /// The pixels that all visible tiles need to draw to follow `changes`, and
    /// to show what was not `before`, if that has been drawn at all.
    fn work(&self, changes: &[FloatRect], before: Option<FloatRect>, shown: FloatRect) -> f32 {
        let [wide, high] = self.side.map(|side| side as f32);
        let mut work = 0.;
        for y in self.y[0]..self.y[1] {
            for x in self.x[0]..self.x[1] {
                let tile = FloatRect::new(x as f32 * wide, y as f32 * high, wide, high);
                // Only what is visible gets drawn, in steps.
                let part = |shown: FloatRect| {
                    let shown = shown.intersect(tile)?;
                    let step = FILL_STEP as f32;
                    let left = tile.x + libm::floorf((shown.x - tile.x) / step) * step;
                    let top = tile.y + libm::floorf((shown.y - tile.y) / step) * step;
                    let right = tile.x + libm::ceilf((shown.right() - tile.x) / step) * step;
                    let bottom = tile.y + libm::ceilf((shown.bottom() - tile.y) / step) * step;
                    FloatRect::new(left, top, right - left, bottom - top).intersect(tile)
                };
                let Some(needed) = part(shown) else {
                    continue;
                };
                work += needed.width * needed.height;
                let Some(kept) = before.and_then(part).and_then(|b| b.intersect(needed)) else {
                    continue;
                };
                work -= kept.width * kept.height;
                let (mut count, mut area) = (0, 0.);
                let mut bounds: Option<[f32; 4]> = None;
                for change in changes.iter().filter_map(|change| change.intersect(kept)) {
                    let [left, top, right, bottom] =
                        [change.x, change.y, change.right(), change.bottom()];
                    count += 1;
                    area += change.width * change.height;
                    bounds = Some(bounds.map_or([left, top, right, bottom], |b| {
                        [
                            b[0].min(left),
                            b[1].min(top),
                            b[2].max(right),
                            b[3].max(bottom),
                        ]
                    }));
                }
                if count > 0 {
                    work += TILE_COST * shown.width * shown.height;
                }
                // Many regions are drawn as one.
                work += match bounds {
                    Some([left, top, right, bottom]) if count > MAX_TILE_PASSES => {
                        (right - left) * (bottom - top)
                    }
                    _ => area,
                };
            }
        }
        work
    }
}

impl Tile {
    pub fn invalidate(&mut self) {
        self.list = 0;
    }
}

pub(super) fn pipeline(table: &ResourceTable) -> Result<RenderPipelineId> {
    let stage = |_| Error::sgfx(Stage::DefineResources);
    let layout = VertexBufferLayout::new(
        PAINT_VERTEX_STRIDE,
        alloc::vec![
            VertexAttribute::new(0, VertexFormat::Float32x4, 0),
            VertexAttribute::new(1, VertexFormat::Float32x4, 16),
            VertexAttribute::new(2, VertexFormat::Float32x2, 32),
        ],
    )
    .map_err(stage)?;
    let over = BlendComponent::new(
        BlendFactor::One,
        BlendFactor::OneMinusSourceAlpha,
        BlendOp::Add,
    );
    Ok(table
        .define_render_pipeline(
            RenderPipelineDesc::new(
                TextureFormat::Bgra8Unorm,
                PrimitiveTopology::TriangleList,
                layout,
                FragmentProgram::TextureVertexColor(TextureSampleMode::Rgba),
                BlendState::new(over, over),
                RasterState::new(sgfx_core::ir::CullMode::None, FrontFace::CounterClockwise),
            )
            .map_err(stage)?,
        )
        .map_err(stage)?
        .id())
}

// Opacity state already makes a recording non-self-contained. Every remaining
// command except an opaque extension has a known, replayable footprint.
/// Whether a layer inside of another one gets tiles of its own.
fn deserves_tiles(list: &DisplayList, bounds: Rect, scale: u32) -> bool {
    list.reads_backdrop() || bounds.size.height * scale as f32 / 1000. > SIDE as f32 / 2.
}

/// Whether there can be such a layer at any depth.
fn holds_own_tiles(list: &DisplayList, scale: u32) -> bool {
    let commands = list.context().commands();
    // Looking at each of very many rows in every frame takes too long.
    commands.len() > 1024
        || commands.iter().any(|command| match command {
            PaintCommand::DrawDisplayList { list, .. } => {
                (list.raster_cache_bounds())
                    .is_some_and(|bounds| deserves_tiles(list, bounds, scale))
                    || list.has_cached_descendants() && holds_own_tiles(list, scale)
            }
            _ => false,
        })
}

fn eligible(list: &DisplayList) -> bool {
    list.is_self_contained() && !list.has_extensions()
}

// Widest physical footprint any filter in this picture samples around itself.
// Descend only into recordings that do sample; a long list has none.
fn sampling_halo(list: &DisplayList, factor: f32) -> f32 {
    if !list.reads_backdrop() {
        return 0.;
    }
    list.context()
        .commands()
        .iter()
        .map(|command| match command {
            PaintCommand::DrawDisplayList { list, .. } => sampling_halo(list, factor),
            PaintCommand::BackdropFilterRoundedRect {
                rect,
                blur_radius,
                refraction,
                ..
            } => {
                let blur = (blur_radius.max(0.) * factor).min(64.);
                blur + (blur / 4.).max(1.)
                    + 2.
                    + if *refraction > 1. {
                        0.5 * rect.size.width.min(rect.size.height) * factor
                    } else if *refraction > 0. {
                        12. * 1.4 * factor
                    } else {
                        0.
                    }
            }
            _ => 0.,
        })
        .fold(0., f32::max)
}

fn contains_rect(outer: PixelBounds, inner: FloatRect) -> bool {
    outer.x as f32 <= inner.x
        && outer.y as f32 <= inner.y
        && (outer.x + outer.width) as f32 >= inner.right()
        && (outer.y + outer.height) as f32 >= inner.bottom()
}

// Expand to a dependency closure, not a fixed-width edge strip: another glass
// intersecting this region may sample across its edge too. A rectangle
// per connected component avoids joining unrelated top/bottom boundaries.
// The bounded recording makes this traversal finite.
fn live_boundary(
    list: &DisplayList,
    origin: Point,
    factor: f32,
    visible: FloatRect,
    clips: &[(Rect, f32)],
    full: PixelBounds,
) -> Vec<PixelBounds> {
    let selection = list.context_for_region(
        Rect::from_xywh(
            visible.x / factor - origin.x - 2. / factor,
            visible.y / factor - origin.y - 2. / factor,
            (visible.width + 4.) / factor,
            (visible.height + 4.) / factor,
        ),
        (factor * 1000.) as u32,
    );
    let filters = selection
        .commands()
        .iter()
        .filter_map(|command| {
            let PaintCommand::BackdropFilterRoundedRect {
                rect, blur_radius, ..
            } = command
            else {
                return None;
            };
            let glass = FloatRect::new(
                (rect.left() + origin.x) * factor,
                (rect.top() + origin.y) * factor,
                rect.size.width * factor,
                rect.size.height * factor,
            );
            let r = (blur_radius.max(0.) * factor).min(64.);
            // Refraction bends inward into the material; only the blur
            // footprint reaches outside it. Match backdrop::source_bounds.
            let h = libm::ceilf(r + (r / 4.).max(1.)) + 1.;
            let x = libm::floorf(glass.x - h);
            let y = libm::floorf(glass.y - h);
            Some((
                // Include the optical geometry's half-pixel coverage fringe.
                FloatRect::new(
                    glass.x - 1.,
                    glass.y - 1.,
                    glass.width + 2.,
                    glass.height + 2.,
                ),
                FloatRect::new(
                    x,
                    y,
                    libm::ceilf(glass.right() + h) - x,
                    libm::ceilf(glass.bottom() + h) - y,
                ),
            ))
        })
        .collect::<Vec<_>>();
    let full = FloatRect::new(
        full.x as f32,
        full.y as f32,
        full.width as f32,
        full.height as f32,
    );
    let mut regions: Vec<FloatRect> = Vec::new();
    let union = |a: FloatRect, b: FloatRect| {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        FloatRect::new(
            x,
            y,
            a.right().max(b.right()) - x,
            a.bottom().max(b.bottom()) - y,
        )
    };
    for (glass, capture) in &filters {
        if glass.intersect(visible).is_some()
            && (capture.x < visible.x
                || capture.y < visible.y
                || capture.right() > visible.right()
                || capture.bottom() > visible.bottom()
                || clips.iter().any(|(clip, radius)| {
                    if *radius <= 0. {
                        return false;
                    }
                    let clip = FloatRect::from_logical(*clip, factor);
                    let r = (*radius * factor)
                        .min(clip.width * 0.5)
                        .min(clip.height * 0.5);
                    let inside = capture.x >= clip.x
                        && capture.y >= clip.y
                        && capture.right() <= clip.right()
                        && capture.bottom() <= clip.bottom();
                    let band = (capture.x >= clip.x + r && capture.right() <= clip.right() - r)
                        || (capture.y >= clip.y + r && capture.bottom() <= clip.bottom() - r);
                    !(inside && band)
                }))
        {
            if let Some(capture) = capture.intersect(full) {
                regions.push(capture);
            }
        }
    }
    loop {
        let old = regions.clone();
        for live in &mut regions {
            for (glass, capture) in &filters {
                if glass.intersect(*live).is_some() && glass.intersect(visible).is_some() {
                    if let Some(capture) = capture.intersect(full) {
                        *live = union(*live, capture);
                    }
                }
            }
        }
        let mut i = 0;
        while i < regions.len() {
            let mut j = i + 1;
            while j < regions.len() {
                if regions[i].intersect(regions[j]).is_some() {
                    let other = regions.remove(j);
                    regions[i] = union(regions[i], other);
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
        if old == regions {
            break;
        }
    }
    regions
        .into_iter()
        .map(|live| {
            let x = libm::floorf(live.x) as u32;
            let y = libm::floorf(live.y) as u32;
            PixelBounds {
                x,
                y,
                width: libm::ceilf(live.right()) as u32 - x,
                height: libm::ceilf(live.bottom()) as u32 - y,
            }
        })
        .collect()
}

fn subtract_region(scissor: PixelBounds, live: PixelBounds) -> Vec<PixelBounds> {
    let Some(live) = intersect_bounds(scissor, live) else {
        return alloc::vec![scissor];
    };
    let right = scissor.x + scissor.width;
    let bottom = scissor.y + scissor.height;
    [
        PixelBounds {
            x: scissor.x,
            y: scissor.y,
            width: scissor.width,
            height: live.y - scissor.y,
        },
        PixelBounds {
            x: scissor.x,
            y: live.y + live.height,
            width: scissor.width,
            height: bottom - live.y - live.height,
        },
        PixelBounds {
            x: scissor.x,
            y: live.y,
            width: live.x - scissor.x,
            height: live.height,
        },
        PixelBounds {
            x: live.x + live.width,
            y: live.y,
            width: right - live.x - live.width,
            height: live.height,
        },
    ]
    .into_iter()
    .filter(|area| area.width > 0 && area.height > 0)
    .collect()
}

fn subtract_regions(scissor: PixelBounds, regions: &[PixelBounds]) -> Vec<PixelBounds> {
    let mut remaining = alloc::vec![scissor];
    for region in regions {
        remaining = remaining
            .into_iter()
            .flat_map(|area| subtract_region(area, *region))
            .collect();
    }
    remaining
}

impl SgfxPaintEncoder {
    /// Whether to draw a layer without tiles in this frame. `revisions` gets the
    /// changes that had to be found out for this.
    #[allow(clippy::too_many_arguments)]
    fn draws_directly(
        &mut self,
        list: &Arc<DisplayList>,
        scale: u32,
        phase: [u32; 2],
        shown: FloatRect,
        grid: Grid,
        covered: Rect,
        revisions: &mut Vec<(u64, Option<Vec<Rect>>)>,
    ) -> bool {
        let previous = (self.raster_activities.iter()).position(|activity| {
            activity.recording.cache_identity() == list.cache_identity() && activity.scale == scale
        });
        let Some(index) = previous else {
            if self.raster_activities.len() == MAX_ACTIVITIES
                && let Some(oldest) =
                    (0..MAX_ACTIVITIES).min_by_key(|index| self.raster_activities[*index].used)
            {
                self.raster_activities.swap_remove(oldest);
            }
            self.raster_activities.push(Activity {
                recording: Arc::clone(list),
                scale,
                phase,
                shown,
                work: 0.,
                direct: false,
                unchecked: 0,
                used: self.frame_serial,
            });
            return false;
        };
        let activity = &self.raster_activities[index];
        let factor = scale as f32 / 1000.;
        let has_phase = activity.phase == phase
            || (self.raster_tiles.iter()).any(|tile| {
                tile.list != 0
                    && tile.cache_identity == list.cache_identity()
                    && tile.phase == phase
            });
        let old = &activity.recording;
        // To compare the recordings takes a part of what drawing directly saves.
        let unchecked = activity.unchecked + 1;
        if activity.direct
            && has_phase
            && old.identity() != list.identity()
            && unchecked < DIRECT_FRAMES_PER_CHECK
        {
            let activity = &mut self.raster_activities[index];
            activity.recording = Arc::clone(list);
            activity.phase = phase;
            activity.shown = shown;
            activity.unchecked = unchecked;
            activity.used = self.frame_serial;
            return true;
        }
        let changes = if !has_phase {
            None
        } else if old.identity() == list.identity() {
            Some(Vec::new())
        } else {
            let changes = list.damage_since_within(old, scale, covered);
            revisions.push((old.identity(), changes.clone()));
            changes.map(|changes| {
                (changes.into_iter())
                    .map(|rect| FloatRect::from_logical(rect, factor))
                    .collect()
            })
        };
        let work = match changes {
            Some(changes) => grid.work(&changes, Some(activity.shown), shown),
            None => grid.work(&[], None, shown),
        };
        let ratio = (work / (shown.width * shown.height).max(1.)).min(1.);
        let activity = &mut self.raster_activities[index];
        activity.work += (ratio - activity.work) / 4.;
        activity.direct = activity.work > if activity.direct { 0.15 } else { 0.3 };
        activity.recording = Arc::clone(list);
        activity.phase = phase;
        activity.shown = shown;
        activity.unchecked = 0;
        activity.used = self.frame_serial;
        activity.direct
    }

    /// How far a layer moved since the frame before, in pixels of the output.
    fn moved(
        &mut self,
        list: &DisplayList,
        scale: u32,
        phase: [u32; 2],
        offset: [f32; 2],
    ) -> [f32; 2] {
        let now = Motion {
            cache_identity: list.cache_identity(),
            scale,
            phase,
            offset,
            used: self.frame_serial,
        };
        let motions = &mut self.raster_motions;
        if let Some(before) =
            (motions.iter_mut()).find(|motion| motion.cache_identity == now.cache_identity)
        {
            let same = before.scale == scale && before.phase == phase;
            let moved = [0, 1].map(|axis| match same {
                true => offset[axis] - before.offset[axis],
                false => 0.,
            });
            *before = now;
            return moved;
        }
        if motions.len() == MAX_ACTIVITIES {
            let oldest = (0..MAX_ACTIVITIES).min_by_key(|index| motions[*index].used);
            motions.swap_remove(oldest.unwrap_or(0));
        }
        motions.push(now);
        [0.; 2]
    }

    /// The plan for a layer. Look it up each time, as rendering layers inside of
    /// it can insert and retire plans.
    fn layer_plan(&mut self, list: &Arc<DisplayList>, scale: u32) -> &mut LayerPlan {
        let plans = &mut self.raster_layer_plans;
        let source = Arc::downgrade(list);
        let found =
            (plans.iter()).position(|plan| plan.scale == scale && plan.source.ptr_eq(&source));
        let index = found.unwrap_or_else(|| {
            plans.retain(|plan| plan.source.strong_count() != 0);
            if plans.len() == MAX_TILES {
                plans.remove(0);
            }
            plans.push(LayerPlan {
                source,
                scale,
                extent: SIDE,
                columns: MAX_COLUMNS,
            });
            plans.len() - 1
        });
        &mut plans[index]
    }

    pub(super) fn lower_cached_layer<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        list: &Arc<DisplayList>,
        origin: Point,
        scale: u32,
        clips: &[(Rect, f32)],
        full: PixelBounds,
    ) -> core::result::Result<Option<LoweredFrame<'static>>, FrameError<E::Error>> {
        let Some(bounds) = list.raster_cache_bounds() else {
            return Ok(None);
        };
        // Virtual rows already live inside their scroll layer's tiles. Giving
        // every short row another row of 512px textures wastes most of each
        // texture and can evict the enclosing viewport's working set on Retina
        // displays. Replay simple rows into that layer; retain independent
        // pictures for tall subviews and expensive backdrop materials.
        if self.tile_depth > 0 && !deserves_tiles(list, bounds, scale) {
            return Ok(None);
        }
        // Bake fractional offset phases into separate tiles and composite on
        // the physical grid, preserving window-space physical text snapping.
        if self.tile_depth >= MAX_TILE_DEPTH
            || scale == 0
            || scale > 8000
            || !origin.x.is_finite()
            || !origin.y.is_finite()
            || (!self
                .raster_tiles
                .iter()
                .any(|tile| tile.list == list.identity())
                && !eligible(list))
        {
            return Ok(None);
        }
        let plan = self.layer_plan(list, scale);
        let (extent, most_columns) = (plan.extent, plan.columns);
        if extent == 0 {
            return Ok(None);
        }
        let factor = scale as f32 / 1000.;
        let scene_origin = Point::new(
            origin.x - self.tile_translation.x,
            origin.y - self.tile_translation.y,
        );
        // On the grid of the output, so that all places on whole pixels share the
        // same tiles.
        let (base, phase) = pixel_grid_origin(origin, scale);
        let phase_values = [phase.x, phase.y];
        // Bucket the phase to the nearest 1/128 of a pixel, the same slack
        // that pixel snapping already allows. An origin summed through
        // parents at a fractional scale lands a few ulps either side of the
        // place it moves to by whole pixels; exact bits would treat each as
        // a new phase and draw a fresh set of tiles for it. Bucket edges
        // fall halfway between the places where text and images change
        // pixel, so a place on a whole number of logical pixels at a common
        // scale sits in the middle of its bucket and stays there.
        let phase = phase_values.map(|phase| {
            let bucket = libm::floorf(phase * factor * 128.0 + 0.5) as i64;
            bucket.rem_euclid(128) as u32
        });
        // A tile covers whole logical pixels, if the scale has whole pixels for one.
        let unit = if scale % 1000 == 0 { scale / 1000 } else { 1 };
        let padding = if let Some(tile) = self
            .raster_tiles
            .iter()
            .find(|tile| tile.list == list.identity() && tile.scale == scale)
        {
            tile.padding
        } else {
            let halo = sampling_halo(list, factor);
            (libm::ceilf(halo / unit as f32) as u32) * unit
        };
        if padding * 2 >= extent {
            return Ok(None);
        }
        let side = (extent - 2 * padding) / unit * unit;
        if side == 0 {
            return Ok(None);
        }
        let offset = [base.x, base.y].map(|base| libm::roundf(base * factor));
        let bounds = FloatRect::new(
            (bounds.left() + origin.x) * factor,
            (bounds.top() + origin.y) * factor,
            bounds.size.width * factor,
            bounds.size.height * factor,
        );
        let mut visible = bounds.intersect(FloatRect::new(
            0.,
            0.,
            self.width as f32,
            self.height as f32,
        ));
        for (clip, _) in clips {
            visible = visible.and_then(|v| v.intersect(FloatRect::from_logical(*clip, factor)));
        }
        let Some(visible) = visible else {
            return Ok(Some(LoweredFrame {
                vertex_bytes: Vec::new(),
                draws: Vec::new(),
                uploads: Vec::new(),
                transformed_meshes: Vec::new(),
            }));
        };
        // A rounding error must not make another tile visible.
        let [left, top, right, bottom] = [visible.x, visible.y, visible.right(), visible.bottom()]
            .map(|edge| on_pixel(edge).unwrap_or(edge));
        let visible = FloatRect::new(left, top, right - left, bottom - top);
        let mut live = if list.reads_backdrop() {
            live_boundary(list, origin, factor, visible, clips, full)
        } else {
            Vec::new()
        };
        if live.iter().any(|area| contains_rect(*area, visible)) {
            return Ok(None);
        }
        // Those with padding overlap, and dense ones have to be small.
        let columns = if padding == 0 && extent == SIDE && !list.reads_backdrop() {
            let width = bounds.width.min(self.width as f32);
            (libm::ceilf(width / SIDE as f32) as u32).clamp(1, most_columns)
        } else {
            1
        };
        let size = [extent * columns, extent];
        let side = [side * columns, side];
        let tile = |position: f32, side: u32| libm::floorf(position / side as f32) as i32;
        let end = |position: f32, side: u32| libm::ceilf(position / side as f32) as i32;
        let mut grid = Grid {
            side,
            padding,
            x: [
                tile(visible.x - offset[0], side[0]),
                end(visible.right() - offset[0], side[0]),
            ],
            y: [
                tile(visible.y - offset[1], side[1]),
                end(visible.bottom() - offset[1], side[1]),
            ],
        };
        let visible_tiles = grid.count() * i64::from(columns);
        if visible_tiles > BASE_TILES as i64 {
            // A large window. Another row has to fit in as well, or the tiles that
            // scroll out of view would be all there is for the ones that come.
            let row = i64::from(grid.x[1] - grid.x[0]) * i64::from(columns);
            let others = (self.raster_tiles.iter())
                .filter(|tile| {
                    tile.cache_identity != list.cache_identity()
                        && tile.used + 1 >= self.frame_serial
                })
                .map(|tile| i64::from(tile.room));
            if visible_tiles + row + others.sum::<i64>() > MAX_TILES as i64 {
                return Ok(None);
            }
        }
        // As much of the layer as the visible tiles cover.
        let covered = grid.covered(factor, phase_values);
        let mut revisions: Vec<(u64, Option<Vec<Rect>>)> = Vec::new();
        // What moves inside of the layer may have tiles that stay as they are.
        let own_tiles = list.has_cached_descendants() && holds_own_tiles(list, scale);
        if self.tile_depth == 0 && !list.reads_backdrop() && !own_tiles {
            let shown = FloatRect::new(
                visible.x - offset[0],
                visible.y - offset[1],
                visible.width,
                visible.height,
            );
            if self.draws_directly(list, scale, phase, shown, grid, covered, &mut revisions) {
                let (x, y) = (libm::floorf(visible.x), libm::floorf(visible.y));
                live.push(PixelBounds {
                    x: x as u32,
                    y: y as u32,
                    width: (libm::ceilf(visible.right()) - x) as u32,
                    height: (libm::ceilf(visible.bottom()) - y) as u32,
                });
                grid.x[1] = grid.x[0];
            }
        }
        let ([x0, x1], [y0, y1]) = (grid.x, grid.y);
        let pool_limit = (visible_tiles as usize * 4).clamp(BASE_TILES, MAX_TILES);
        // Reserve visible warm tiles before allocating cold exposed tiles.
        for tile in &mut self.raster_tiles {
            if tile.cache_identity == list.cache_identity()
                && tile.list != 0
                && tile.scale == scale
                && tile.padding == padding
                && tile.extent == extent
                && tile.columns == columns
                && tile.phase == phase
                && tile.x >= x0
                && tile.x < x1
                && tile.y >= y0
                && tile.y < y1
            {
                tile.used = self.frame_serial;
            }
        }
        let mut tessellator = Tessellator::new(
            scale,
            self.width,
            self.height,
            FloatRect::new(
                full.x as f32,
                full.y as f32,
                full.width as f32,
                full.height as f32,
            ),
        )?;
        for (clip, radius) in clips {
            tessellator.push_clip(*clip, *radius)?;
        }
        // One rectangle for each tile, if they are placed side by side.
        let placed = ((x1 - x0).max(0) as usize).saturating_mul((y1 - y0).max(0) as usize);
        tessellator.use_storage(core::mem::take(&mut self.tile_vertices));
        tessellator.reserve(placed.min(1024) * 6);
        let mut draws = Vec::with_capacity(4);
        let separate = list.reads_backdrop();
        // Filters reach into what is around, so their tiles are whole.
        let gradual = !separate && !own_tiles && padding == 0;
        // Drawing a row of whole tiles at once makes that one frame a heavy one.
        // The next row is drawn a few tiles at a time before it is visible.
        let (next, mut ahead) = if gradual || self.tile_depth > 0 {
            (Grid { x: [x0; 2], ..grid }, 0)
        } else {
            let moved = self.moved(list, scale, phase, offset);
            grid.next(moved, bounds, visible, offset)
        };
        let mut drew_visible = false;
        for (grid, is_ahead) in [(grid, false), (next, true)] {
            for (x, y) in grid.places() {
                if is_ahead && (ahead == 0 || drew_visible) {
                    break;
                }
                let tile_rect = FloatRect::new(
                    offset[0] + x as f32 * side[0] as f32,
                    offset[1] + y as f32 * side[1] as f32,
                    side[0] as f32,
                    side[1] as f32,
                );
                if live.iter().any(|area| {
                    tile_rect
                        .intersect(visible)
                        .is_some_and(|rect| contains_rect(*area, rect))
                }) {
                    continue;
                }

                let shown = tile_rect.intersect(visible).unwrap_or(tile_rect);
                let shown = [
                    shown.x - tile_rect.x,
                    shown.y - tile_rect.y,
                    shown.right() - tile_rect.x,
                    shown.bottom() - tile_rect.y,
                ];
                let whole = PixelBounds {
                    x: 0,
                    y: 0,
                    width: size[0],
                    height: size[1],
                };
                let existing = self.raster_tiles.iter().position(|tile| {
                    tile.cache_identity == list.cache_identity()
                        && tile.list != 0
                        && tile.scale == scale
                        && tile.padding == padding
                        && tile.extent == extent
                        && tile.columns == columns
                        && tile.phase == phase
                        && tile.x == x
                        && tile.y == y
                });
                if is_ahead && existing.is_some() {
                    continue;
                }
                let slot = if let Some(slot) = existing.filter(|slot| {
                    let tile = &self.raster_tiles[*slot];
                    tile.list == list.identity()
                        && (tile.filled == whole
                            || filled_with(tile.filled, shown, size) == tile.filled)
                }) {
                    slot
                } else {
                    let candidate = self
                        .raster_tiles
                        .iter()
                        .enumerate()
                        .filter(|(_, tile)| tile.used != self.frame_serial && tile.room >= columns)
                        .filter(|(_, tile)| {
                            !is_ahead || tile.used + FRAMES_TO_KEEP <= self.frame_serial
                        })
                        .min_by_key(|(_, tile)| tile.used)
                        .map(|(slot, _)| slot);
                    // Another width can have taken all the room.
                    let limit = if candidate.is_some() || columns == 1 || is_ahead {
                        pool_limit
                    } else {
                        MAX_TILES
                    };
                    let room = (self.raster_tiles.iter()).map(|tile| tile.room as usize);
                    let slot = if let Some(slot) = existing {
                        slot
                    } else if room.sum::<usize>() + columns as usize <= limit {
                        let stage = |_| Error::sgfx(Stage::DefineResources);
                        let texture = self
                            .table
                            .define_texture(
                                TextureDesc::new(
                                    TextureFormat::Bgra8Unorm,
                                    Extent2D::new(SIDE * columns, SIDE).map_err(stage)?,
                                    TextureUsage::SAMPLED
                                        | TextureUsage::RENDER_ATTACHMENT
                                        | TextureUsage::COPY_SRC,
                                )
                                .map_err(stage)?,
                            )
                            .map_err(stage)?
                            .id();
                        self.raster_tiles.push(Tile {
                            list: 0,
                            cache_identity: list.cache_identity(),
                            recording: None,
                            scale,
                            padding,
                            extent,
                            columns,
                            phase,
                            x,
                            y,
                            filled: UNFILLED,
                            texture,
                            room: columns,
                            used: 0,
                        });
                        self.raster_tiles.len() - 1
                    } else if let Some(slot) = candidate {
                        slot
                    } else if is_ahead {
                        break;
                    } else if columns > 1 {
                        self.layer_plan(list, scale).columns = 1;
                        return self.lower_cached_layer(executor, list, origin, scale, clips, full);
                    } else {
                        return Ok(None);
                    };
                    let changes = if let Some(previous) = self.raster_tiles[slot]
                        .recording
                        .as_ref()
                        .filter(|_| existing.is_some())
                    {
                        if previous.identity() == list.identity() {
                            Some(Vec::new())
                        } else if let Some((_, changes)) =
                            revisions.iter().find(|(id, _)| *id == previous.identity())
                        {
                            changes.clone()
                        } else {
                            let changes = list.damage_since_within(previous, scale, covered);
                            revisions.push((previous.identity(), changes.clone()));
                            changes
                        }
                    } else {
                        None
                    };
                    if is_ahead {
                        ahead -= 1;
                    } else {
                        drew_visible = true;
                    }
                    // Commit identity only after successful rendering. Rejected
                    // submissions must never turn a partially drawn tile into a hit.
                    self.raster_tiles[slot].list = 0;
                    // A recursive child render cannot recycle its parent's target.
                    self.raster_tiles[slot].used = self.frame_serial;
                    let texture = self.raster_tiles[slot].texture;
                    let room = self.raster_tiles[slot].room;
                    let tile_offset = Point::new(
                        (padding as f32 - x as f32 * side[0] as f32) / factor,
                        (padding as f32 - y as f32 * side[1] as f32) / factor,
                    );
                    let [tile_width, tile_height] = size.map(|size| size as f32 / factor);
                    let tile_bounds = Rect::from_xywh(0., 0., tile_width, tile_height);
                    let mut damage = changes.map(|changes| {
                        let (x, y) = (
                            tile_offset.x + phase_values[0],
                            tile_offset.y + phase_values[1],
                        );
                        (changes.iter())
                            .map(|r| Rect::new(Point::new(r.left() + x, r.top() + y), r.size))
                            .collect::<Vec<_>>()
                    });
                    let areas_of = |regions: Vec<Rect>| {
                        let mut areas: Vec<_> = regions
                            .iter()
                            .filter_map(|region| {
                                let left = floor_pixel(region.left() * factor) as u32;
                                let top = floor_pixel(region.top() * factor) as u32;
                                let right =
                                    (ceil_pixel(region.right() * factor) as u32).min(size[0]);
                                let bottom =
                                    (ceil_pixel(region.bottom() * factor) as u32).min(size[1]);
                                (right > left && bottom > top).then(|| PixelBounds {
                                    x: left,
                                    y: top,
                                    width: right - left,
                                    height: bottom - top,
                                })
                            })
                            .collect();
                        // Filters must not sample foreground left between the
                        // regions, so those are reconstructed one by one. Other
                        // regions share one lowering, and many of them one pass:
                        // drawing at most a tile again costs less than a pass each.
                        if !separate && areas.len() > MAX_TILE_PASSES {
                            areas = super::bounding_area(&areas).into_iter().collect();
                        }
                        areas
                    };
                    let tile = &mut self.raster_tiles[slot];
                    let in_parts = !separate && !own_tiles;
                    // Otherwise the tile ends up whole, but only what changed is
                    // drawn. That is not enough if a part was never filled.
                    if !in_parts && tile.filled != whole {
                        damage = None;
                    }
                    if damage.is_none() {
                        tile.filled = UNFILLED;
                    }
                    let mut filled = if gradual && in_parts {
                        filled_with(tile.filled, shown, size)
                    } else {
                        whole
                    };
                    let partial = in_parts.then(|| {
                        // Without anything that reads other pixels, nothing
                        // but the changes themselves has to be drawn.
                        let paint = PaintContext::new();
                        let changed = damage.as_deref().unwrap_or_default();
                        let changed = paint.reconstruction_regions(changed, tile_bounds, scale);
                        let mut areas = areas_of(changed);
                        // Forget what changed out of sight.
                        let visible = filled_with(UNFILLED, shown, size);
                        let is_visible = |area: &PixelBounds| {
                            intersect_bounds(*area, tile.filled)
                                .is_none_or(|area| intersect_bounds(area, visible) == Some(area))
                        };
                        if gradual && !areas.iter().all(is_visible) {
                            tile.filled =
                                intersect_bounds(tile.filled, visible).unwrap_or(UNFILLED);
                            filled = visible;
                        }
                        areas.retain_mut(|area| {
                            let within = intersect_bounds(*area, tile.filled);
                            *area = within.unwrap_or(UNFILLED);
                            within.is_some()
                        });
                        areas.extend(subtract_region(filled, tile.filled));
                        if areas.len() > MAX_TILE_PASSES {
                            areas = super::bounding_area(&areas).into_iter().collect();
                        }
                        areas
                    });
                    let drawn = match partial.as_deref() {
                        None => Some(tile_bounds),
                        Some(areas) => super::bounding_area(areas).map(|area| {
                            Rect::from_xywh(
                                area.x as f32 / factor,
                                area.y as f32 / factor,
                                area.width as f32 / factor,
                                area.height as f32 / factor,
                            )
                        }),
                    };
                    let selected = drawn.map_or_else(PaintContext::new, |drawn| {
                        list.context_for_region(
                            Rect::new(
                                Point::new(
                                    drawn.left() - tile_offset.x - phase_values[0],
                                    drawn.top() - tile_offset.y - phase_values[1],
                                ),
                                drawn.size,
                            ),
                            scale,
                        )
                    });
                    let source = if own_tiles { list.context() } else { &selected };
                    let flat =
                        source.raster_tile_composite_context(scene_origin, tile_offset, scale);
                    let nested = flat
                        .commands()
                        .iter()
                        .any(|c| matches!(c, PaintCommand::DrawDisplayList { .. }));
                    let areas = partial.unwrap_or_else(|| {
                        areas_of(match damage {
                            None => alloc::vec![tile_bounds],
                            Some(damage) => {
                                flat.reconstruction_regions(&damage, tile_bounds, scale)
                            }
                        })
                    });
                    let dimensions = (self.width, self.height);
                    // Slots stay 512px high. Only the active subregion shrinks; keep
                    // the transform/viewport tied to the physical texture size.
                    self.width = SIDE * room;
                    self.height = SIDE;
                    let depth = self.tile_depth;
                    if self.tile_backdrops.len() == depth {
                        self.tile_backdrops.push(Default::default());
                    }
                    // What glass copies is as large as the texture.
                    let width = room as usize - 1;
                    core::mem::swap(&mut self.backdrop, &mut self.tile_backdrops[depth][width]);
                    let old_translation = self.tile_translation;
                    let (scene_base, _) = pixel_grid_origin(scene_origin, scale);
                    self.tile_translation =
                        Point::new(tile_offset.x - scene_base.x, tile_offset.y - scene_base.y);
                    self.tile_depth += 1;
                    let budget = (
                        self.backdrop_pixels,
                        self.backdrop_filters,
                        self.backdrop_fallbacks,
                        self.optical_vertices,
                    );
                    self.backdrop_pixels = 0;
                    self.backdrop_filters = 0;
                    self.optical_vertices = 0;
                    self.backdrop_fallbacks = 0;
                    let rendered = (|| {
                        let batches = areas.chunks(if separate { 1 } else { MAX_TILE_PASSES });
                        for areas in batches {
                            let Some(area) = super::bounding_area(areas) else {
                                continue;
                            };
                            let mut frame = if nested {
                                // Keep the reconstruction scissor around child composites too.
                                let mut clipped = PaintContext::new();
                                clipped.push_clip(Rect::from_xywh(
                                    area.x as f32 / factor,
                                    area.y as f32 / factor,
                                    area.width as f32 / factor,
                                    area.height as f32 / factor,
                                ));
                                clipped.append_retained_at(&flat, Point::ZERO);
                                clipped.pop_clip();
                                super::retained::owned_frame(
                                    self.lower_retained(executor, &clipped, scale, area)?,
                                )
                            } else {
                                super::retained::owned_frame(self.lower_once(&flat, scale, area)?)
                            };
                            stages::arrange(self, &mut frame);
                            self.submit(executor, texture, UiColor::TRANSPARENT, areas, &frame)?;
                        }
                        Ok::<_, FrameError<E::Error>>(())
                    })();
                    let degraded = self.backdrop_fallbacks != 0;
                    (
                        self.backdrop_pixels,
                        self.backdrop_filters,
                        self.backdrop_fallbacks,
                        self.optical_vertices,
                    ) = budget;
                    self.tile_depth = depth;
                    self.tile_translation = old_translation;
                    core::mem::swap(&mut self.backdrop, &mut self.tile_backdrops[depth][width]);
                    (self.width, self.height) = dimensions;
                    rendered?;
                    if degraded {
                        // Keep the material intact. A dense 512px tile can exceed
                        // the per-pass filter budget even though its pixels are
                        // static. Split its grid, retry once at each smaller size,
                        // and retain that plan for subsequent scroll frames.
                        let smaller = extent / 2;
                        let extent = if smaller > padding * 2 && smaller >= 64 {
                            smaller
                        } else {
                            0
                        };
                        self.layer_plan(list, scale).extent = extent;
                        return self.lower_cached_layer(executor, list, origin, scale, clips, full);
                    }
                    self.raster_tiles[slot] = Tile {
                        list: list.identity(),
                        cache_identity: list.cache_identity(),
                        recording: Some(Arc::clone(list)),
                        scale,
                        padding,
                        extent,
                        columns,
                        phase,
                        x,
                        y,
                        filled,
                        texture,
                        room,
                        used: self.frame_serial,
                    };
                    slot
                };
                if is_ahead {
                    continue;
                }
                let tile = &mut self.raster_tiles[slot];
                tile.used = self.frame_serial;
                // The rest of the texture can hold what it was used for before. A
                // layer that is shorter than its tile leaves it like that.
                let inner = PixelBounds {
                    x: padding,
                    y: padding,
                    width: side[0],
                    height: side[1],
                };
                let Some(part) = intersect_bounds(tile.filled, inner) else {
                    continue;
                };
                let rect = FloatRect::new(
                    offset[0] + x as f32 * side[0] as f32 + (part.x - padding) as f32,
                    offset[1] + y as f32 * side[1] as f32 + (part.y - padding) as f32,
                    part.width as f32,
                    part.height as f32,
                );
                let coords = |x: u32, y: u32| {
                    let (width, height) = ((SIDE * tile.room) as f32, SIDE as f32);
                    [x as f32 / width, y as f32 / height]
                };
                let (right, bottom) = (part.x + part.width, part.y + part.height);
                let coords = [
                    coords(part.x, part.y),
                    coords(right, part.y),
                    coords(right, bottom),
                    coords(part.x, bottom),
                ];
                if let Some(geometry) = tessellator.textured_rect(rect, coords)? {
                    tessellator.premultiply_geometry(geometry)?;
                    for scissor in subtract_regions(geometry.scissor, &live) {
                        push_draw(
                            &mut draws,
                            &mut tessellator,
                            GeometryRange {
                                scissor,
                                ..geometry
                            },
                            [1.; 4],
                            DrawSource::PremultipliedTexture(tile.texture),
                        )?;
                    }
                }
            }
        }
        let mut frame = LoweredFrame {
            vertex_bytes: encode_paint_vertices(tessellator.vertices())?,
            draws,
            uploads: Vec::new(),
            transformed_meshes: Vec::new(),
        };
        self.tile_vertices = tessellator.into_storage();
        for area in live {
            // Cached output is absent throughout the dependency closure. Replay
            // the original order there, with the original viewport clips, so a
            // filter never samples cached pixels from later foreground paint.
            let mut context = PaintContext::new();
            for (clip, radius) in clips {
                context.push_rounded_clip(*clip, *radius);
            }
            context.push_clip(Rect::from_xywh(
                area.x as f32 / factor,
                area.y as f32 / factor,
                area.width as f32 / factor,
                area.height as f32 / factor,
            ));
            let region = Rect::from_xywh(
                area.x as f32 / factor,
                area.y as f32 / factor,
                area.width as f32 / factor,
                area.height as f32 / factor,
            );
            let selected;
            let local;
            if self.tile_depth > 0 {
                selected = list.context_for_region(
                    Rect::new(
                        Point::new(region.left() - origin.x, region.top() - origin.y),
                        region.size,
                    ),
                    scale,
                );
                local = selected.raster_tile_context(scene_origin, base, scale);
                context.append_at(&local, Point::ZERO);
            } else {
                list.append_region_at(&mut context, origin, region, scale);
            }
            context.pop_clip();
            for _ in clips {
                context.pop_clip();
            }
            let live_frame = self.lower_once(&context, scale, full)?;
            retained::append_frame(self, &mut frame, live_frame)?;
        }
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sgfx_core::ir::{Command, CommandBuffer};
    #[derive(Default)]
    struct Trace {
        targets: Vec<TextureId>,
        areas: Vec<PixelRect>,
        sampled: Vec<TextureId>,
        fail: bool,
        allow_glyph_uploads: bool,
    }
    impl CommandExecutor for Trace {
        type Error = ();
        fn execute<'r, 'data>(
            &mut self,
            commands: &CommandBuffer<'r, 'data>,
        ) -> core::result::Result<(), ()> {
            if core::mem::take(&mut self.fail) {
                return Err(());
            }
            for command in commands.commands() {
                if let Command::BeginRenderPass(pass) = command {
                    self.targets.push(pass.target().id());
                    self.areas.push(pass.area());
                }
                if let Command::SetTexture(texture) = command {
                    self.sampled.push(texture.id());
                }
                assert!(
                    !matches!(command, Command::WriteTexture { .. }) || self.allow_glyph_uploads,
                    "layers are GPU rendered"
                );
            }
            Ok(())
        }
    }
    fn layer(color: UiColor) -> Arc<DisplayList> {
        let mut paint = PaintContext::new();
        for i in 0..100 {
            paint.fill_rounded_rect(Rect::from_xywh(0., i as f32 * 20., 180., 12.), 3., color);
        }
        paint.into_cached_layer(Rect::from_xywh(0., 0., 180., 2000.))
    }
    fn frame(
        renderer: &mut SgfxPaintEncoder,
        trace: &mut Trace,
        list: &Arc<DisplayList>,
        y: f32,
    ) -> core::result::Result<(), FrameError<()>> {
        let mut paint = PaintContext::new();
        paint.push_rounded_clip(Rect::from_xywh(0., 0., 200., 120.), 0.);
        paint.draw_display_list(Point::new(0., y), list.clone());
        paint.pop_clip();
        renderer.encode_frame(
            trace,
            0,
            None,
            &paint,
            UiColor::WHITE,
            1000,
            &[(0, 0, 200, 120)],
        )
    }
    #[test]
    fn short_virtual_rows_share_parent_tiles_on_retina() {
        let mut renderer = SgfxPaintEncoder::new(1600, 1200, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let mut content = PaintContext::new();
        for row in 0..40 {
            let mut paint = PaintContext::new();
            paint.fill_rounded_rect(Rect::from_xywh(0., 0., 800., 40.), 0., UiColor::WHITE);
            paint.fill_rounded_rect(Rect::from_xywh(12., 8., 250., 24.), 3., UiColor::RED);
            let row_list = paint.into_cached_layer(Rect::from_xywh(0., 0., 800., 40.));
            content.draw_display_list(Point::new(0., row as f32 * 40.), row_list);
        }
        let list = content.into_cached_layer(Rect::from_xywh(0., 0., 800., 1600.));
        let mut trace = Trace::default();
        for offset in [0., -10., -20.] {
            trace.targets.clear();
            let mut paint = PaintContext::new();
            paint.draw_display_list(Point::new(0., offset), list.clone());
            renderer
                .encode_frame(
                    &mut trace,
                    0,
                    None,
                    &paint,
                    UiColor::WHITE,
                    2000,
                    &[(0, 0, 1600, 1200)],
                )
                .unwrap();
            assert!(
                renderer
                    .raster_tiles
                    .iter()
                    .all(|tile| tile.cache_identity == list.cache_identity()),
                "short rows must not allocate independent textures inside the parent layer"
            );
            if offset == 0. {
                // As wide as the window, and 512 pixels high each.
                assert_eq!(trace.targets.iter().filter(|id| **id != target).count(), 3);
            } else {
                assert_eq!(
                    trace.targets,
                    [target],
                    "warm scrolling should only composite the parent tiles"
                );
            }
        }
    }

    #[test]
    fn dense_glass_splits_once_and_reuses_the_smaller_tiles() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        renderer.set_analytic_glass(true);
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(-100., -100., 700., 1400.), UiColor::WHITE);
        for row in 0..30 {
            for col in 0..12 {
                paint.refractive_glass_rounded_rect(
                    Rect::from_xywh(10. + col as f32 * 36., row as f32 * 40. + 8., 28., 20.),
                    5.,
                    2.52,
                    UiColor::WHITE.with_opacity(0.35),
                    1.,
                );
            }
        }
        let list = paint.into_cached_layer(Rect::from_xywh(-100., -100., 700., 1400.));
        let mut trace = Trace::default();
        frame(&mut renderer, &mut trace, &list, -40.).unwrap();
        assert!(
            renderer
                .raster_layer_plans
                .iter()
                .any(|plan| plan.extent > 0 && plan.extent < SIDE)
        );
        let textures: Vec<_> = renderer
            .raster_tiles
            .iter()
            .filter(|tile| tile.list == list.identity())
            .map(|tile| tile.texture)
            .collect();
        assert!(
            !textures.is_empty(),
            "dense pages must produce reusable pixels"
        );
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -41.).unwrap();
        assert!(
            !trace.targets.iter().any(|target| textures.contains(target)),
            "scrolling must not repeat the failed full-size tile render"
        );
        assert_eq!(renderer.backdrop_fallback_count(), 0);
    }

    #[test]
    fn warm_scroll_only_composites_tiles_and_exposure_draws_only_new_tiles() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let mut trace = Trace::default();
        let list = layer(UiColor::RED);
        frame(&mut renderer, &mut trace, &list, 0.).unwrap();
        assert_eq!(trace.targets.iter().filter(|id| **id != target).count(), 1);
        for offset in [-1., -30., -100.] {
            trace.targets.clear();
            frame(&mut renderer, &mut trace, &list, offset).unwrap();
            assert_eq!(
                trace.targets,
                [target],
                "unchanged content must not be rasterized again"
            );
        }
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -450.).unwrap();
        assert_eq!(
            trace.targets.iter().filter(|id| **id != target).count(),
            2,
            "only what came into view of these two tiles is new"
        );
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -30.).unwrap();
        assert_eq!(trace.targets, [target], "scrolling back reuses live tiles");
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &layer(UiColor::BLUE), -30.).unwrap();
        assert_eq!(
            trace.targets.iter().filter(|id| **id != target).count(),
            1,
            "changed content is repainted"
        );
    }
    #[test]
    fn repeated_fractional_scroll_phase_reuses_tiles_without_resampling() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let list = layer(UiColor::RED);
        let mut trace = Trace::default();
        frame(&mut renderer, &mut trace, &list, -0.5).unwrap();
        assert!(
            !renderer.raster_tiles.is_empty(),
            "a fractional offset must not bypass the layer cache"
        );
        let target = renderer.target_texture(0).unwrap();
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -1.5).unwrap();
        assert_eq!(
            trace.targets,
            [target],
            "a repeated exact fractional phase reuses existing GPU pixels"
        );
    }

    #[test]
    fn text_tiles_stay_warm_when_crossing_the_window_origin() {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .unwrap();
        for vertical in [false, true] {
            for long_line in [false, true] {
                let (width, height) = if vertical { (200, 800) } else { (800, 200) };
                let bounds = if vertical {
                    Rect::from_xywh(0., 0., 200., 2000.)
                } else {
                    Rect::from_xywh(0., 0., 2000., 200.)
                };
                let mut renderer = SgfxPaintEncoder::new(width, height, false).unwrap();
                let target = renderer.target_texture(0).unwrap();
                let mut paint = PaintContext::new();
                paint.fill_rect(bounds, UiColor::WHITE);
                let text = if long_line {
                    if vertical {
                        "Ink\n".repeat(70)
                    } else {
                        "Ink ".repeat(70)
                    }
                } else {
                    "Short label".into()
                };
                paint.draw_text(Point::new(8.5, 8.5), &text, UiColor::BLACK, 12.);
                let list = paint.into_cached_layer(bounds);
                let mut trace = Trace {
                    allow_glyph_uploads: true,
                    ..Trace::default()
                };
                let render = |renderer: &mut SgfxPaintEncoder, trace: &mut Trace, y| {
                    let mut frame = PaintContext::new();
                    frame.draw_display_list(
                        if vertical {
                            Point::new(0., y)
                        } else {
                            Point::new(y, 0.)
                        },
                        list.clone(),
                    );
                    renderer
                        .encode_frame(
                            trace,
                            0,
                            None,
                            &frame,
                            UiColor::WHITE,
                            1000,
                            &[(0, 0, width, height)],
                        )
                        .unwrap();
                };
                render(&mut renderer, &mut trace, -0.25);
                let interior = renderer
                    .raster_tiles
                    .iter()
                    // One tile is as wide as the window.
                    .find(|t| if vertical { t.y == 1 } else { t.x == 0 })
                    .unwrap()
                    .texture;
                trace.targets.clear();
                trace.sampled.clear();
                render(&mut renderer, &mut trace, -20.25);
                assert_eq!(
                    trace.sampled.contains(&interior),
                    true,
                    "text snapping is translation invariant across the window origin"
                );
                assert_eq!(trace.targets.iter().filter(|id| **id != target).count(), 0);
                trace.targets.clear();
                render(&mut renderer, &mut trace, -21.25);
                assert_eq!(trace.targets, [target], "unchanged snap phase stays warm");
            }
        }
    }

    #[test]
    fn explicit_blank_glyphs_do_not_invalidate_warm_tiles_when_scrolling() {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .unwrap();
        let font = scarlet_ui_core::graphics::FontStack::new(include_bytes!(
            "../../../scarlet-ui-core/src/testing/fonts/metrics-blank.ttf"
        ))
        .unwrap();
        let mut renderer = SgfxPaintEncoder::new(800, 200, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let bounds = Rect::from_xywh(0., 0., 2000., 200.);
        let mut paint = PaintContext::new();
        paint.fill_rect(bounds, UiColor::WHITE);
        paint.draw_text_with_font_stack(
            Point::new(8.5, 8.5),
            "A ".repeat(100),
            UiColor::BLACK,
            12.,
            Arc::new(font),
        );
        let list = paint.into_cached_layer(bounds);
        let mut trace = Trace {
            allow_glyph_uploads: true,
            ..Trace::default()
        };
        for (step, x) in [-0.25, -20.25, -21.25].into_iter().enumerate() {
            let mut frame = PaintContext::new();
            frame.draw_display_list(Point::new(x, 0.), list.clone());
            trace.targets.clear();
            renderer
                .encode_frame(
                    &mut trace,
                    0,
                    None,
                    &frame,
                    UiColor::WHITE,
                    1000,
                    &[(0, 0, 800, 200)],
                )
                .unwrap();
            if step > 0 {
                assert_eq!(
                    trace.targets,
                    [target],
                    "only actual font ink constrains raster snapping"
                );
            }
        }
    }

    #[test]
    fn a_tile_with_many_images_is_drawn_as_far_as_it_is_visible() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let image = Arc::new(Buffer::from_logical_dimensions_with_scale(4, 4, 1000));
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(0., 0., 200., 1000.), UiColor::WHITE);
        for index in 0..300 {
            let (column, row) = (index % 20, index / 20);
            paint.draw_buffer_rect_shared(
                Rect::from_xywh(column as f32 * 10., row as f32 * 10., 4., 4.),
                Rect::from_xywh(0., 0., 4., 4.),
                image.clone(),
                1.,
            );
        }
        let list = paint.into_cached_layer(Rect::from_xywh(0., 0., 200., 1000.));
        let mut trace = Trace {
            allow_glyph_uploads: true,
            ..Default::default()
        };
        frame(&mut renderer, &mut trace, &list, 0.).unwrap();
        let tile = &renderer.raster_tiles[0];
        assert_eq!(tile.filled.height, FILL_STEP);
        let texture = tile.texture;
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -200.).unwrap();
        assert!(trace.targets.contains(&texture), "the rest is never drawn");
        assert_eq!(renderer.raster_tiles[0].filled.height, SIDE);
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -201.).unwrap();
        assert!(!trace.targets.contains(&texture), "then it is complete");
    }

    #[test]
    fn a_layer_that_gets_a_layer_inside_completes_its_tiles() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut trace = Trace::default();
        let bounds = Rect::from_xywh(0., 0., 180., 2000.);
        let list = layer(UiColor::RED);
        frame(&mut renderer, &mut trace, &list, 0.).unwrap();
        let tile = &renderer.raster_tiles[0];
        assert_eq!(tile.filled.height, FILL_STEP);
        let texture = tile.texture;
        let mut inner = PaintContext::new();
        inner.fill_rect(Rect::from_xywh(0., 0., 100., 300.), UiColor::BLUE);
        let inner = inner.into_cached_layer(Rect::from_xywh(0., 0., 100., 300.));
        let mut outer = PaintContext::new();
        outer.append_at(list.context(), Point::ZERO);
        outer.draw_display_list(Point::ZERO, inner);
        let list = outer.into_cached_layer_revision(bounds, &list);
        (trace.targets.clear(), trace.areas.clear());
        frame(&mut renderer, &mut trace, &list, 0.).unwrap();
        let drawn = (trace.targets.iter().zip(&trace.areas))
            .filter(|(target, _)| **target == texture)
            .map(|(_, area)| area.y() + area.height())
            .max();
        assert_eq!(renderer.raster_tiles[0].filled.height, SIDE);
        assert_eq!(drawn, Some(SIDE), "the rest is never drawn");
    }

    #[test]
    fn a_layer_finds_its_plan_after_layers_inside_of_it_moved_it() {
        let mut renderer = SgfxPaintEncoder::new(1600, 1000, false).unwrap();
        let color = UiColor::RED;
        // As many plans as there can be with the one of the layer itself, so
        // that a layer inside replaces the first of them.
        let others: Vec<_> = (1..MAX_TILES).map(|_| layer(color)).collect();
        for list in &others {
            renderer.raster_layer_plans.push(LayerPlan {
                source: Arc::downgrade(list),
                scale: 1000,
                extent: SIDE,
                columns: MAX_COLUMNS,
            });
        }
        // Room for the first row of wide tiles, but not for the second one.
        for _ in 0..MAX_TILES - MAX_COLUMNS as usize - 1 {
            let usage = TextureUsage::SAMPLED | TextureUsage::RENDER_ATTACHMENT;
            let texture = super::super::backdrop::texture(&renderer.table, SIDE, SIDE, usage);
            let texture = texture.unwrap();
            renderer.raster_tiles.push(Tile {
                list: 0,
                cache_identity: 0,
                recording: None,
                scale: 1000,
                padding: 0,
                extent: SIDE,
                columns: 1,
                phase: [0; 2],
                x: 0,
                y: 0,
                filled: UNFILLED,
                texture,
                room: 1,
                used: 0,
            });
        }
        let inner = layer(color);
        let bounds = Rect::from_xywh(0., 0., 1600., 1000.);
        let mut paint = PaintContext::new();
        paint.fill_rect(bounds, UiColor::WHITE);
        paint.push_clip(Rect::from_xywh(0., 10., 180., 400.));
        paint.draw_display_list(Point::new(0., 10.), inner.clone());
        paint.pop_clip();
        let list = paint.into_cached_layer(bounds);
        let mut paint = PaintContext::new();
        paint.draw_display_list(Point::ZERO, list.clone());
        renderer
            .encode_frame(
                &mut Trace::default(),
                0,
                None,
                &paint,
                UiColor::WHITE,
                1000,
                &[(0, 0, 1600, 1000)],
            )
            .unwrap();
        let columns = |list: &Arc<DisplayList>| {
            let plans = &mut renderer.raster_layer_plans.iter();
            plans
                .find(|plan| plan.source.ptr_eq(&Arc::downgrade(list)))
                .map(|plan| plan.columns)
        };
        assert_eq!(columns(&list), Some(1), "the wide tiles had no room");
        assert_eq!(columns(&inner), Some(MAX_COLUMNS));
    }

    #[test]
    fn many_changed_records_share_one_pass_over_their_tile() {
        let mut renderer = SgfxPaintEncoder::new(400, 400, false).unwrap();
        let mut trace = Trace::default();
        let mut list: Option<Arc<DisplayList>> = None;
        for color in [UiColor::RED, UiColor::BLUE] {
            let mut paint = PaintContext::new();
            for row in 0..40 {
                let mut record = PaintContext::new();
                record.fill_rect(Rect::from_xywh(10., row as f32 * 10., 80., 5.), color);
                paint.draw_display_list(Point::ZERO, record.into_display_list());
            }
            let bounds = Rect::from_xywh(0., 0., 400., 400.);
            let layer = match &list {
                Some(old) => paint.into_cached_layer_revision(bounds, old),
                None => paint.into_cached_layer(bounds),
            };
            let mut scene = PaintContext::new();
            scene.draw_display_list(Point::ZERO, layer.clone());
            list = Some(layer);
            trace.targets.clear();
            let area = [(0, 0, 400, 400)];
            renderer
                .encode_frame(&mut trace, 0, None, &scene, UiColor::WHITE, 1000, &area)
                .unwrap();
        }
        let tile = renderer.raster_tiles[0].texture;
        let window = renderer.target_texture(0).unwrap();
        assert_eq!(trace.targets, [tile, window]);
    }

    #[test]
    fn changing_one_record_updates_its_tile_without_rerasterizing_static_neighbors() {
        let mut renderer = SgfxPaintEncoder::new(200, 800, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let mut background = PaintContext::new();
        background.fill_rect(Rect::from_xywh(0., 0., 200., 1600.), UiColor::WHITE);
        let background = background.into_display_list();
        let mut static_paint = PaintContext::new();
        static_paint.refractive_glass_rounded_rect(
            Rect::from_xywh(30., 600., 140., 60.),
            12.,
            2.52,
            UiColor::WHITE.with_opacity(0.3),
            1.,
        );
        let static_paint = static_paint.into_display_list();
        let make = |color, old: Option<&DisplayList>| {
            let mut changed = PaintContext::new();
            changed.fill_rect(Rect::from_xywh(30., 40., 80., 20.), color);
            let mut paint = PaintContext::new();
            paint.draw_display_list(Point::ZERO, background.clone());
            paint.draw_display_list(Point::ZERO, changed.into_display_list());
            paint.draw_display_list(Point::ZERO, static_paint.clone());
            let bounds = Rect::from_xywh(0., 0., 200., 1600.);
            if let Some(old) = old {
                paint.into_cached_layer_revision(bounds, old)
            } else {
                paint.into_cached_layer(bounds)
            }
        };
        let mut list = make(UiColor::RED, None);
        let mut trace = Trace::default();
        let render =
            |renderer: &mut SgfxPaintEncoder, trace: &mut Trace, list: Arc<DisplayList>| {
                let mut ctx = PaintContext::new();
                ctx.draw_display_list(Point::ZERO, list);
                renderer
                    .encode_frame(
                        trace,
                        0,
                        None,
                        &ctx,
                        UiColor::WHITE,
                        1000,
                        &[(0, 0, 200, 800)],
                    )
                    .unwrap();
            };
        render(&mut renderer, &mut trace, list.clone());
        let static_tiles = renderer
            .raster_tiles
            .iter()
            .filter(|t| t.y > 0)
            .map(|t| t.texture)
            .collect::<Vec<_>>();
        assert!(!static_tiles.is_empty());
        for color in [UiColor::BLUE, UiColor::BLACK, UiColor::RED] {
            trace.targets.clear();
            trace.sampled.clear();
            list = make(color, Some(&list));
            render(&mut renderer, &mut trace, list.clone());
            assert!(
                static_tiles.iter().all(|id| !trace.targets.contains(id)),
                "unrelated static tiles must never be re-rendered"
            );
            assert!(
                static_tiles.iter().all(|id| trace.sampled.contains(id)),
                "unchanged pixels are still composited"
            );
            assert_eq!(
                trace.targets.iter().filter(|id| **id != target).count(),
                1,
                "only the changed tile needs a render pass; distant glass stays cached"
            );
        }
    }

    #[test]
    fn nested_scroll_reuses_child_pixels_and_stopped_parent_pixels() {
        let mut renderer = SgfxPaintEncoder::new(200, 220, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let mut inner = PaintContext::new();
        inner.fill_rect(Rect::from_xywh(0., 0., 180., 700.), UiColor::WHITE);
        for row in 0..60 {
            inner.fill_rect(
                Rect::from_xywh(10., row as f32 * 10., 80., 3.),
                UiColor::RED,
            );
        }
        let inner = inner.into_cached_layer(Rect::from_xywh(0., 0., 180., 700.));
        let make = |offset: f32, previous: Option<&DisplayList>| {
            let mut outer = PaintContext::new();
            outer.fill_rect(Rect::from_xywh(0., 0., 200., 800.), UiColor::WHITE);
            outer.push_clip(Rect::from_xywh(10., 20., 160., 140.));
            outer.draw_display_list(Point::new(10., 20. - offset), inner.clone());
            outer.pop_clip();
            outer.fill_rect(Rect::from_xywh(10., 180., 140., 10.), UiColor::BLUE);
            if let Some(old) = previous {
                outer.into_cached_layer_revision(Rect::from_xywh(0., 0., 200., 800.), old)
            } else {
                outer.into_cached_layer(Rect::from_xywh(0., 0., 200., 800.))
            }
        };
        let mut outer = make(0., None);
        let mut trace = Trace::default();
        frame(&mut renderer, &mut trace, &outer, 0.).unwrap();
        let child_tiles = renderer
            .raster_tiles
            .iter()
            .filter(|t| t.list == inner.identity())
            .map(|t| t.texture)
            .collect::<Vec<_>>();
        assert!(
            !child_tiles.is_empty(),
            "child picture must actually have independent raster tiles"
        );
        for offset in [4., 12., 4., 0.] {
            outer = make(offset, Some(&outer));
            trace.targets.clear();
            trace.sampled.clear();
            frame(&mut renderer, &mut trace, &outer, 0.).unwrap();
            assert!(
                child_tiles.iter().all(|t| !trace.targets.contains(t)),
                "inner motion must composite cached pixels"
            );
            assert!(child_tiles.iter().any(|t| trace.sampled.contains(t)));
        }
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &outer, -4.).unwrap();
        assert_eq!(
            trace.targets,
            [target],
            "moving the outer viewport must reuse its complete static picture"
        );
        assert_eq!(renderer.tile_depth, 0);
        assert_eq!(renderer.tile_translation, Point::ZERO);
    }

    /// A page with glass on it, whose tiles are always whole.
    fn glass_page(width: f32, height: f32) -> Arc<DisplayList> {
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(0., 0., width, height), UiColor::WHITE);
        for row in 0..(height / 50.) as usize {
            let top = row as f32 * 50.;
            paint.fill_rounded_rect(Rect::from_xywh(0., top, width, 30.), 3., UiColor::RED);
        }
        let glass = Rect::from_xywh(20., height - 90., 40., 40.);
        paint.backdrop_filter_rounded_rect(glass, 8., 4., UiColor::WHITE);
        paint.into_cached_layer(Rect::from_xywh(0., 0., width, height))
    }

    #[test]
    fn a_page_on_whole_pixels_has_one_set_of_tiles() {
        for scale in [1000, 1250, 1500, 1750, 2000, 3000] {
            let mut renderer = SgfxPaintEncoder::new(300, 300, false).unwrap();
            let target = renderer.target_texture(0).unwrap();
            let factor = scale as f32 / 1000.;
            let size = 300. / factor;
            let list = glass_page(size, 3000.);
            let mut trace = Trace::default();
            // Within one row of tiles, a pixel of the output at a time.
            for pixel in [80, 81, 82, 83, 84, 91] {
                let mut paint = PaintContext::new();
                paint.push_rounded_clip(Rect::from_xywh(0., 0., size, size), 0.);
                paint.draw_display_list(Point::new(0., -(pixel as f32) / factor), list.clone());
                paint.pop_clip();
                renderer
                    .encode_frame(
                        &mut trace,
                        0,
                        None,
                        &paint,
                        UiColor::WHITE,
                        scale,
                        &[(0, 0, 300, 300)],
                    )
                    .unwrap();
                let tiles = trace.targets.iter().filter(|drawn| **drawn != target);
                assert_eq!(tiles.count() == 0, pixel != 80, "{pixel} at {scale}");
                trace.targets.clear();
            }
        }
    }

    #[test]
    fn icons_that_leave_the_window_keep_their_tiles() {
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(0., 0., 480., 2000.), UiColor::WHITE);
        for row in 0..40 {
            // At most scales it is not on a whole pixel.
            let rect = Rect::from_xywh(5., row as f32 * 44. + 10.3, 24., 24.);
            let icon = scarlet_ui_core::icon::ALL_ICONS[20];
            paint.draw_icon(rect, icon, Default::default(), UiColor::RED);
        }
        let list = paint.into_cached_layer(Rect::from_xywh(0., 0., 480., 2000.));
        for scale in [1000, 1250, 1500, 1750, 2000] {
            let mut renderer = SgfxPaintEncoder::new(480, 300, false).unwrap();
            let target = renderer.target_texture(0).unwrap();
            let mut drawn = 0;
            for pixels in 0..200 {
                let mut trace = Trace {
                    allow_glyph_uploads: true,
                    ..Default::default()
                };
                let mut paint = PaintContext::new();
                let y = -(pixels as f32) * 1000. / scale as f32;
                paint.draw_display_list(Point::new(0., y), list.clone());
                let (background, damage) = (UiColor::WHITE, [(0, 0, 480, 300)]);
                renderer
                    .encode_frame(&mut trace, 0, None, &paint, background, scale, &damage)
                    .unwrap();
                drawn += trace.targets.iter().filter(|t| **t != target).count();
            }
            assert_eq!(drawn, 1, "the only tile that is visible, at {scale}");
        }
    }

    #[test]
    fn a_page_with_text_hairlines_images_and_clips_keeps_its_tiles_at_each_scale() {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .unwrap();
        let image = Arc::new(Buffer::from_logical_dimensions_with_scale(4, 4, 1000));
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(0., 0., 480., 2000.), UiColor::WHITE);
        for row in 0..40 {
            let y = row as f32 * 44.;
            paint.fill_rounded_rect(Rect::from_xywh(4., y + 1., 472., 40.), 6., UiColor::RED);
            paint.push_clip(Rect::from_xywh(8., y + 4., 300., 24.));
            paint.draw_text(
                Point::new(12.5, y + 9.5),
                "Row text 42",
                UiColor::BLACK,
                13.,
            );
            paint.pop_clip();
            paint.stroke_rect(Rect::from_xywh(0., y + 43.3, 480., 1.), 1., UiColor::BLACK);
            paint.draw_buffer_rect_shared(
                Rect::from_xywh(430.5, y + 10.3, 24., 24.),
                Rect::from_xywh(0., 0., 4., 4.),
                image.clone(),
                1.,
            );
            paint.draw_icon(
                Rect::from_xywh(400.5, y + 10.3, 24., 24.),
                scarlet_ui_core::icon::ALL_ICONS[20],
                Default::default(),
                UiColor::BLUE,
            );
        }
        let list = paint.into_cached_layer(Rect::from_xywh(0., 0., 480., 2000.));
        for scale in [1000, 1250, 1500, 1750, 2000] {
            let mut renderer = SgfxPaintEncoder::new(480, 300, false).unwrap();
            let target = renderer.target_texture(0).unwrap();
            let mut drawn = 0;
            for pixels in 0..200 {
                let mut trace = Trace {
                    allow_glyph_uploads: true,
                    ..Default::default()
                };
                let mut paint = PaintContext::new();
                let y = -(pixels as f32) * 1000. / scale as f32;
                paint.draw_display_list(Point::new(0., y), list.clone());
                let (background, damage) = (UiColor::WHITE, [(0, 0, 480, 300)]);
                renderer
                    .encode_frame(&mut trace, 0, None, &paint, background, scale, &damage)
                    .unwrap();
                drawn += trace.targets.iter().filter(|t| **t != target).count();
            }
            assert_eq!(drawn, 1, "the only tile that is visible, at {scale}");
        }
    }

    #[test]
    fn nested_scroll_reuses_child_tiles_at_fractional_scales() {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .unwrap();
        for scale in [1250, 1500, 1750] {
            let factor = scale as f32 / 1000.;
            let mut renderer =
                SgfxPaintEncoder::new((200. * factor) as u32, (220. * factor) as u32, false)
                    .unwrap();
            let target = renderer.target_texture(0).unwrap();
            let mut inner = PaintContext::new();
            inner.fill_rect(Rect::from_xywh(0., 0., 180., 700.), UiColor::WHITE);
            for row in 0..60 {
                let y = row as f32 * 10.;
                inner.fill_rounded_rect(Rect::from_xywh(10., y + 1., 80., 3.), 1., UiColor::RED);
                inner.draw_text(Point::new(100.5, y + 1.5), "in", UiColor::BLACK, 10.);
                inner.stroke_rect(Rect::from_xywh(10., y + 8.3, 80., 1.), 1., UiColor::BLACK);
            }
            let inner = inner.into_cached_layer(Rect::from_xywh(0., 0., 180., 700.));
            let make = |pixels: f32, previous: Option<&DisplayList>| {
                let mut outer = PaintContext::new();
                outer.fill_rect(Rect::from_xywh(0., 0., 200., 800.), UiColor::WHITE);
                outer.push_clip(Rect::from_xywh(10.5, 20.25, 160., 120.));
                outer.draw_display_list(Point::new(10.5, 20.25 - pixels / factor), inner.clone());
                outer.pop_clip();
                outer.fill_rect(Rect::from_xywh(10., 180., 140., 10.), UiColor::BLUE);
                if let Some(old) = previous {
                    outer.into_cached_layer_revision(Rect::from_xywh(0., 0., 200., 800.), old)
                } else {
                    outer.into_cached_layer(Rect::from_xywh(0., 0., 200., 800.))
                }
            };
            let mut outer = make(0., None);
            let mut trace = Trace {
                allow_glyph_uploads: true,
                ..Default::default()
            };
            let mut scene = PaintContext::new();
            scene.draw_display_list(Point::ZERO, outer.clone());
            renderer
                .encode_frame(
                    &mut trace,
                    0,
                    None,
                    &scene,
                    UiColor::WHITE,
                    scale,
                    &[(0, 0, (200. * factor) as u32, (220. * factor) as u32)],
                )
                .unwrap();
            let child_tiles = renderer
                .raster_tiles
                .iter()
                .filter(|t| t.list == inner.identity())
                .map(|t| t.texture)
                .collect::<Vec<_>>();
            assert!(
                !child_tiles.is_empty(),
                "child picture must have tiles at {scale}"
            );
            for pixels in [4., 12., 4., 0.] {
                outer = make(pixels, Some(&outer));
                trace.targets.clear();
                trace.sampled.clear();
                let mut scene = PaintContext::new();
                scene.draw_display_list(Point::ZERO, outer.clone());
                renderer
                    .encode_frame(
                        &mut trace,
                        0,
                        None,
                        &scene,
                        UiColor::WHITE,
                        scale,
                        &[(0, 0, (200. * factor) as u32, (220. * factor) as u32)],
                    )
                    .unwrap();
                assert!(
                    child_tiles.iter().all(|t| !trace.targets.contains(t)),
                    "inner motion must composite cached pixels at {scale}"
                );
                assert!(child_tiles.iter().any(|t| trace.sampled.contains(t)));
            }
            trace.targets.clear();
            let mut scene = PaintContext::new();
            scene.draw_display_list(Point::new(0., -4. / factor), outer.clone());
            renderer
                .encode_frame(
                    &mut trace,
                    0,
                    None,
                    &scene,
                    UiColor::WHITE,
                    scale,
                    &[(0, 0, (200. * factor) as u32, (220. * factor) as u32)],
                )
                .unwrap();
            assert_eq!(
                trace.targets,
                [target],
                "moving the outer viewport must reuse its picture at {scale}"
            );
        }
    }

    /// Draw a page and get how many times something was drawn into a tile.
    fn scrolled_tiles(
        renderer: &mut SgfxPaintEncoder,
        layers: &[(Point, &Arc<DisplayList>)],
        size: (u32, u32),
        scale: u32,
    ) -> usize {
        let target = renderer.target_texture(0).unwrap();
        let mut trace = Trace::default();
        let mut paint = PaintContext::new();
        for (origin, list) in layers {
            paint.draw_display_list(*origin, Arc::clone(list));
        }
        let damage = [(0, 0, size.0, size.1)];
        renderer
            .encode_frame(&mut trace, 0, None, &paint, UiColor::WHITE, scale, &damage)
            .unwrap();
        (trace.targets.iter())
            .filter(|drawn| **drawn != target)
            .count()
    }

    #[test]
    fn a_page_in_a_large_window_has_tiles() {
        let size = (5120, 2600);
        let mut renderer = SgfxPaintEncoder::new(size.0, size.1, false).unwrap();
        let list = glass_page(2560., 6000.);
        let mut draw =
            |y: f32| scrolled_tiles(&mut renderer, &[(Point::new(0., y), &list)], size, 2000);
        assert!(draw(-20.) > BASE_TILES);
        for step in 1..10 {
            assert_eq!(draw(-20. - step as f32), 0, "nothing new is visible");
        }
        // Up and down again, which has to be there still.
        draw(-320.);
        draw(-20.);
        assert_eq!(draw(-320.), 0);
        assert!(renderer.raster_tiles.len() <= MAX_TILES);

        // Two pages that do not fit in together do not take tiles from each other.
        let mut renderer = SgfxPaintEncoder::new(size.0, size.1, false).unwrap();
        let other = glass_page(2560., 6000.);
        let mut drawn = Vec::new();
        for step in 0..10 {
            let origin = Point::new(0., -20. - step as f32);
            let layers = [(origin, &list), (origin, &other)];
            drawn.push(scrolled_tiles(&mut renderer, &layers, size, 2000));
        }
        assert_eq!(drawn[2..], [0; 8]);
    }

    #[test]
    fn the_next_row_of_glass_tiles_is_not_drawn_at_once() {
        let size = (2560, 1800);
        let list = glass_page(1280., 6000.);
        for direction in [-1., 1.] {
            let mut renderer = SgfxPaintEncoder::new(size.0, size.1, false).unwrap();
            let start = if direction < 0. { 0. } else { -5000. };
            let mut draw = |distance: f32| {
                let origin = Point::new(0., start + direction * distance);
                scrolled_tiles(&mut renderer, &[(origin, &list)], size, 2000)
            };
            let first = draw(0.);
            let row = 2560_usize.div_ceil(SIDE as usize);
            assert!(first >= row * 4);
            // Nothing more while nothing moves.
            assert_eq!(draw(0.), 0);
            // The first row can come before there was time for it.
            let drawn: Vec<_> = (1..90).map(|step| draw(step as f32 * 40.)).collect();
            let late = drawn.iter().skip(12).max().unwrap();
            assert!(*late <= 2, "{direction} {drawn:?}");
            // As many as before in all, but for one row that is ahead.
            let rows = (89 * 80_usize).div_ceil(SIDE as usize - 64) + 2;
            assert!(drawn.iter().sum::<usize>() <= rows * (row + 1), "{drawn:?}");
            assert_eq!(draw(89. * 40.), 0, "nothing ahead when it stopped");
        }
    }

    #[test]
    fn long_scroll_recycles_a_bounded_tile_pool() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(Rect::from_xywh(0., 0., 200., 100000.), 0., UiColor::WHITE);
        let list = paint.into_cached_layer(Rect::from_xywh(0., 0., 200., 100000.));
        let mut trace = Trace::default();
        for row in 0..BASE_TILES + 16 {
            // Resting in between, as tiles are not worth it for a list that is
            // elsewhere in every frame.
            for _ in 0..8 {
                let offset = -(row as f32 * SIDE as f32);
                frame(&mut renderer, &mut trace, &list, offset).unwrap();
            }
            assert!(renderer.raster_tiles.len() <= BASE_TILES);
        }
        assert_eq!(renderer.raster_tiles.len(), BASE_TILES);
    }

    #[test]
    fn boundary_closure_includes_rounded_capture_pixels_and_neighbor_coverage() {
        let mut paint = PaintContext::new();
        for rect in [
            Rect::from_xywh(0.25, 20.25, 20., 20.),
            Rect::from_xywh(20., 46.5, 30., 20.),
        ] {
            paint.refractive_glass_rounded_rect(rect, 4., 2.52, UiColor::WHITE, 1.);
        }
        let list = paint.into_display_list();
        let area = live_boundary(
            &list,
            Point::ZERO,
            1.,
            FloatRect::new(0., 0., 200., 200.),
            &[],
            PixelBounds {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            },
        )[0];
        assert!(
            area.y + area.height >= 72,
            "an adjacent lens's half-pixel coverage enters the rounded live region, so its complete source footprint must be replayed too"
        );
    }

    #[test]
    fn distant_top_and_bottom_lenses_leave_the_static_middle_cached() {
        let mut paint = PaintContext::new();
        for y in [-2., 190.] {
            paint.refractive_glass_rounded_rect(
                Rect::from_xywh(20., y, 160., 16.),
                8.,
                2.52,
                UiColor::WHITE,
                1.,
            );
        }
        let list = paint.into_display_list();
        let full = PixelBounds {
            x: 0,
            y: 0,
            width: 200,
            height: 200,
        };
        let regions = live_boundary(
            &list,
            Point::ZERO,
            1.,
            FloatRect::new(0., 0., 200., 200.),
            &[],
            full,
        );
        assert_eq!(
            regions.len(),
            2,
            "independent edge dependencies must not become a full-viewport replay"
        );
        assert!(
            subtract_regions(full, &regions)
                .iter()
                .any(|area| area.y <= 80 && area.y + area.height >= 120),
            "the unchanged middle remains a cached composite"
        );
    }

    #[test]
    fn rounded_window_does_not_make_interior_glass_live() {
        let mut paint = PaintContext::new();
        paint.refractive_glass_rounded_rect(
            Rect::from_xywh(20., 30., 160., 50.),
            12.,
            2.52,
            UiColor::WHITE,
            1.,
        );
        let list = paint.into_display_list();
        let bounds = Rect::from_xywh(0., 0., 200., 200.);
        let regions = live_boundary(
            &list,
            Point::ZERO,
            1.,
            FloatRect::from_logical(bounds, 1.),
            &[(bounds, 20.)],
            PixelBounds {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            },
        );
        assert!(
            regions.is_empty(),
            "a rounded Window must not disable caching for lenses well inside its straight core"
        );
    }

    #[test]
    fn local_glass_and_backing_are_cached_but_viewport_crossing_is_live() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        renderer.set_analytic_glass(true);
        let target = renderer.target_texture(0).unwrap();
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(0., -100., 200., 1200.), UiColor::WHITE);
        paint.fill_rect(Rect::from_xywh(20., 40., 100., 10.), UiColor::RED);
        paint.refractive_glass_rounded_rect(
            Rect::from_xywh(20., 30., 160., 50.),
            12.,
            2.52,
            UiColor::WHITE.with_opacity(0.3),
            1.,
        );
        let list = paint.into_cached_layer(Rect::from_xywh(0., -100., 200., 1200.));
        assert!(list.raster_cache_bounds().is_some());
        let mut trace = Trace::default();
        frame(&mut renderer, &mut trace, &list, 0.).unwrap();
        assert!(trace.targets.iter().any(|id| *id != target));
        trace.targets.clear();
        frame(&mut renderer, &mut trace, &list, -1.).unwrap();
        assert_eq!(
            trace.targets,
            [target],
            "unchanged local refraction is not recomputed"
        );
        let cached_texture = renderer
            .raster_tiles
            .iter()
            .find(|tile| tile.cache_identity == list.cache_identity() && tile.list != 0)
            .unwrap()
            .texture;
        trace.targets.clear();
        trace.sampled.clear();
        frame(&mut renderer, &mut trace, &list, -30.).unwrap();
        assert!(
            trace.targets.len() > 1,
            "outside backdrop dependency is live at the scrollport edge"
        );
        assert!(
            trace.sampled.contains(&cached_texture),
            "the unaffected interior still composites its cached texture"
        );
        assert!(
            !trace.targets.contains(&cached_texture),
            "a boundary dependency must not rerasterize the static interior"
        );
    }

    #[derive(Default)]
    struct FailingTileTrace {
        trace: Trace,
        snapshots: Vec<(TextureId, TextureId)>,
        fail_target: Option<TextureId>,
        accepted_before_failure: usize,
        rejected: Option<TextureId>,
    }

    impl CommandExecutor for FailingTileTrace {
        type Error = ();

        fn execute<'r, 'data>(
            &mut self,
            commands: &CommandBuffer<'r, 'data>,
        ) -> core::result::Result<(), ()> {
            if let Some(target) = self.fail_target {
                if commands.commands().iter().any(|command| {
                    matches!(command, Command::BeginRenderPass(pass) if pass.target().id() == target)
                }) {
                    if self.accepted_before_failure == 0 {
                        self.fail_target = None;
                        self.rejected = Some(target);
                        return Err(());
                    }
                    self.accepted_before_failure -= 1;
                }
            }
            self.trace.execute(commands)?;
            for command in commands.commands() {
                if let Command::CopyTextureToTexture {
                    source,
                    destination,
                    ..
                } = command
                {
                    self.snapshots.push((source.id(), destination.id()));
                }
            }
            Ok(())
        }
    }

    impl FailingTileTrace {
        fn snapshot_for(&self, target: TextureId) -> TextureId {
            let snapshots = self
                .snapshots
                .iter()
                .filter_map(|(source, snapshot)| (*source == target).then_some(*snapshot))
                .collect::<Vec<_>>();
            assert!(
                !snapshots.is_empty(),
                "the fixture must exercise backdrop scratch"
            );
            assert!(snapshots.iter().all(|snapshot| *snapshot == snapshots[0]));
            snapshots[0]
        }
    }

    fn check_nested_tile_failure(fail_child: bool) {
        let mut renderer = SgfxPaintEncoder::new(320, 300, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let make = |color: UiColor, previous: Option<&(Arc<DisplayList>, Arc<DisplayList>)>| {
            let child_bounds = Rect::from_xywh(0., 0., 160., 200.);
            let mut child = PaintContext::new();
            child.fill_rect(child_bounds, UiColor::WHITE);
            // Two disjoint repairs let one submission modify the old tile before
            // the second submission fails, rather than failing a pristine tile.
            for y in [44., 124.] {
                child.fill_rect(Rect::from_xywh(32., y + 8., 64., 6.), color);
                child.refractive_glass_rounded_rect(
                    Rect::from_xywh(24., y, 88., 26.),
                    8.,
                    2.,
                    UiColor::WHITE.with_opacity(0.3),
                    1.,
                );
            }
            let child = match previous {
                Some((previous_child, _)) => {
                    child.into_cached_layer_revision(child_bounds, previous_child)
                }
                None => child.into_cached_layer(child_bounds),
            };
            let parent_bounds = Rect::from_xywh(0., 0., 240., 400.);
            let mut parent = PaintContext::new();
            parent.fill_rect(parent_bounds, UiColor::WHITE);
            parent.draw_display_list(Point::new(24., 28.), child.clone());
            parent.fill_rect(Rect::from_xywh(40., 264., 144., 6.), color);
            parent.refractive_glass_rounded_rect(
                Rect::from_xywh(40., 256., 144., 26.),
                8.,
                2.,
                UiColor::WHITE.with_opacity(0.3),
                1.,
            );
            let parent = match previous {
                Some((_, previous_parent)) => {
                    parent.into_cached_layer_revision(parent_bounds, previous_parent)
                }
                None => parent.into_cached_layer(parent_bounds),
            };
            (child, parent)
        };
        let tint = core::cell::Cell::new(0.3);
        let render = |renderer: &mut SgfxPaintEncoder,
                      trace: &mut FailingTileTrace,
                      parent: &Arc<DisplayList>| {
            let mut paint = PaintContext::new();
            // Allocate distinct main-frame scratch before entering either tile.
            // Another tint each time, or the finished pixels would be kept.
            tint.set(tint.get() + 0.05);
            paint.refractive_glass_rounded_rect(
                Rect::from_xywh(256., 32., 40., 40.),
                8.,
                2.,
                UiColor::WHITE.with_opacity(tint.get()),
                1.,
            );
            paint.draw_display_list(Point::new(7.25, -3.5), parent.clone());
            renderer.encode_frame(
                trace,
                0,
                None,
                &paint,
                UiColor::WHITE,
                1000,
                &[(0, 0, 320, 300)],
            )
        };
        let tile_for = |renderer: &SgfxPaintEncoder, list: &DisplayList| {
            let tiles = renderer
                .raster_tiles
                .iter()
                .filter(|tile| tile.list == list.identity())
                .map(|tile| tile.texture)
                .collect::<Vec<_>>();
            assert_eq!(
                tiles.len(),
                1,
                "each fixture layer occupies exactly one tile"
            );
            tiles[0]
        };
        let original = make(UiColor::RED, None);
        let mut trace = FailingTileTrace::default();
        render(&mut renderer, &mut trace, &original.1).unwrap();
        let child_target = tile_for(&renderer, &original.0);
        let parent_target = tile_for(&renderer, &original.1);
        let scratch = [
            trace.snapshot_for(target),
            trace.snapshot_for(parent_target),
            trace.snapshot_for(child_target),
        ];
        assert_ne!(scratch[0], scratch[1]);
        assert_ne!(scratch[0], scratch[2]);
        assert_ne!(scratch[1], scratch[2]);
        let budget = (
            renderer.backdrop_pixels,
            renderer.backdrop_filters,
            renderer.backdrop_fallbacks,
            renderer.optical_vertices,
        );
        assert_eq!(
            budget.1, 1,
            "nested budgets must not leak into the main frame"
        );
        let changed = make(UiColor::BLUE, Some(&original));
        let failed_target = if fail_child {
            child_target
        } else {
            parent_target
        };
        trace = FailingTileTrace {
            fail_target: Some(failed_target),
            accepted_before_failure: 1,
            ..Default::default()
        };
        assert!(matches!(
            render(&mut renderer, &mut trace, &changed.1),
            Err(FrameError::Execution(()))
        ));
        assert_eq!(trace.rejected, Some(failed_target));
        assert!(
            trace.trace.targets.contains(&failed_target),
            "a prior accepted repair must already have changed the failed tile"
        );
        assert_eq!((renderer.width(), renderer.height()), (320, 300));
        assert_eq!(renderer.tile_depth, 0);
        assert_eq!(renderer.tile_translation, Point::ZERO);
        assert_eq!(renderer.tile_backdrops.len(), 2);
        assert!(renderer.backdrop.is_some());
        assert!((renderer.tile_backdrops.iter()).all(|kept| kept.iter().any(Option::is_some)));
        assert_eq!(
            (
                renderer.backdrop_pixels,
                renderer.backdrop_filters,
                renderer.backdrop_fallbacks,
                renderer.optical_vertices,
            ),
            budget
        );
        assert_eq!(
            renderer
                .raster_tiles
                .iter()
                .find(|tile| tile.texture == parent_target)
                .unwrap()
                .list,
            0,
            "a partially reconstructed parent must never retain its old or new identity"
        );
        assert!(
            renderer
                .raster_tiles
                .iter()
                .all(|tile| tile.list != changed.1.identity())
        );
        if fail_child {
            assert_eq!(
                renderer
                    .raster_tiles
                    .iter()
                    .find(|tile| tile.texture == child_target)
                    .unwrap()
                    .list,
                0
            );
        } else {
            assert_eq!(
                tile_for(&renderer, &changed.0),
                child_target,
                "the completed child remains usable when its parent's later repair fails"
            );
        }

        // Retry without discard_frame: even before the platform's conservative
        // invalidation, no incomplete tile may be treated as a cache hit.
        trace = FailingTileTrace::default();
        render(&mut renderer, &mut trace, &changed.1).unwrap();
        let repaired_parent = tile_for(&renderer, &changed.1);
        assert!(trace.trace.targets.contains(&repaired_parent));
        tile_for(&renderer, &changed.0);

        // Force both depths to execute again and observe their snapshot texture
        // IDs, not just Some/None: a misplaced scratch image can otherwise pass
        // dimension/depth checks while retaining the wrong resource ownership.
        let next = make(UiColor::RED, Some(&changed));
        trace = FailingTileTrace::default();
        render(&mut renderer, &mut trace, &next.1).unwrap();
        assert_eq!(trace.snapshot_for(target), scratch[0]);
        assert_eq!(trace.snapshot_for(tile_for(&renderer, &next.1)), scratch[1]);
        assert_eq!(trace.snapshot_for(tile_for(&renderer, &next.0)), scratch[2]);
        assert_eq!((renderer.width(), renderer.height()), (320, 300));
        assert_eq!(renderer.tile_depth, 0);
        assert_eq!(renderer.tile_translation, Point::ZERO);
    }

    #[test]
    fn nested_child_render_failure_restores_state_and_retries_partial_tiles() {
        check_nested_tile_failure(true);
    }

    #[test]
    fn nested_parent_render_failure_restores_state_and_retries_partial_tiles() {
        check_nested_tile_failure(false);
    }

    #[test]
    fn failed_tile_is_not_committed_and_restores_frame_dimensions() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut trace = Trace {
            fail: true,
            ..Default::default()
        };
        let list = layer(UiColor::RED);
        assert!(frame(&mut renderer, &mut trace, &list, 0.).is_err());
        assert_eq!((renderer.width(), renderer.height()), (200, 120));
        assert!(renderer.raster_tiles.iter().all(|tile| tile.list == 0));
        frame(&mut renderer, &mut trace, &list, 0.).unwrap();
        assert!(
            renderer
                .raster_tiles
                .iter()
                .any(|tile| tile.list == list.identity())
        );
        renderer.discard_frame();
        assert!(renderer.raster_tiles.iter().all(|tile| tile.list == 0));
    }
}
