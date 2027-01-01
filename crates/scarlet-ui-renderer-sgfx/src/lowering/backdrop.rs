//! Destination-dependent glass material, with portable fixed-pipeline and
//! optional per-pixel WGSL paths. A filter reads the finished passes of earlier
//! stages; those of one stage share theirs, see `stages`.
//!
//! One full-target snapshot is retained, but only the expanded source rectangle
//! is copied. Without shaders, frosted working images use 16..256 power-of-two
//! size classes. Refractive materials, and all on the per-pixel path, keep
//! full-resolution scratch images, or smaller ones there for a wide blur. All
//! reuse their resources, and a frame copies at most 8 Mpixels.
//! Budget exhaustion or insufficient working resolution uses an explicit
//! opaque-tint fallback, never a fake or silently over-broad blur.
use super::*;
use scarlet_ui_core::geometry::Rect;
use sgfx_core::ir::{BlendComponent, BlendFactor, BlendOp};
mod analytic;

const MAX_SNAPSHOT_PIXELS: u64 = 16_777_216;
const MAX_FRAME_COPY_PIXELS: u64 = 8_388_608;
const MAX_FRAME_FILTERS: u32 = 64;
/// Room that glass leaves for the rest of a frame, and for its last mesh.
const OTHER_VERTICES: usize = 81_920;
const MAX_PHYSICAL_RADIUS: f32 = 64.;
const WEIGHTS: [f32; 9] = [1., 8., 28., 56., 70., 56., 28., 8., 1.];
const QUAD_VERTICES: u32 = 6;
const MAX_BLUR_TAPS: usize = 65;
const WORK_VERTICES: u32 = QUAD_VERTICES * (1 + 2 * MAX_BLUR_TAPS as u32);
/// Vertices of the filters that are blurred at once.
pub(super) const WORK_CAPACITY: u32 = 8 * WORK_VERTICES;
pub(super) const COMPOSITE_COMMANDS: usize = 16;

/// Dense Gaussian sampling, pairing adjacent texels through linear filtering.
/// Keeping taps at most two physical texels apart avoids the repeated text/
/// dot patterns produced by stretching a nine-tap kernel over a wide radius.
fn blur_kernel(radius: f32) -> Vec<(f32, f32)> {
    let support = libm::ceilf(radius.min(MAX_PHYSICAL_RADIUS)) as usize;
    let mut variance = radius * radius / 8.;
    if radius <= 4.0 {
        // Small blurs are defined by nine samples a part of a texel apart.
        // Filtering between texels widens those a little, so do the same.
        for (index, weight) in WEIGHTS.iter().enumerate() {
            let offset = libm::fabsf(index as f32 - 4.) * radius * 0.25;
            let part = offset - libm::floorf(offset);
            variance += weight / 256. * part * (1. - part);
        }
    }
    gaussian_kernel(variance, support)
}

/// Taps for a Gaussian that ends this many texels from the middle.
fn gaussian_kernel(variance: f32, support: usize) -> Vec<(f32, f32)> {
    let weight = |x: usize| libm::expf(-((x * x) as f32) / (2. * variance));
    let mut taps = Vec::with_capacity(MAX_BLUR_TAPS);
    taps.push((0., 1.));
    let mut total = 1.;
    for x in (1..=support).step_by(2) {
        let a = weight(x);
        let b = if x < support { weight(x + 1) } else { 0. };
        let sum = a + b;
        let offset = x as f32 + b / sum;
        taps.push((-offset, sum));
        taps.push((offset, sum));
        total += 2. * sum;
    }
    for tap in &mut taps {
        tap.1 /= total;
    }
    taps
}

fn working_radii(filter: Backdrop, working: Option<&WorkingImages>) -> [f32; 2] {
    match working {
        Some(w) => [
            filter.radius * w.width as f32 / filter.bounds.width as f32,
            filter.radius * w.height as f32 / filter.bounds.height as f32,
        ],
        None => [filter.radius; 2],
    }
}

fn portable_blur_kernel(radius: f32) -> Vec<(f32, f32)> {
    let mut taps = blur_kernel(radius);
    // Each fixed-pipeline tap lands in an UNORM8 attachment. Distribute
    // exactly 255 units, preserving constant color/alpha through both
    // passes instead of accumulating rounding loss in translucent glass.
    let mut remaining = 255.;
    for tap in &mut taps[1..] {
        let units = libm::roundf(tap.1 * 255.);
        remaining -= units;
        tap.1 = units / 255.;
    }
    taps[0].1 = remaining / 255.;
    taps
}

fn blur_tap_count(radius: f32) -> u32 {
    1 + 2 * (libm::ceilf(radius.min(MAX_PHYSICAL_RADIUS)) as u32).div_ceil(2)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Backdrop {
    bounds: PixelBounds,
    radius: f32,
    opacity: f32,
    tint: [f32; 4],
    // None uses the full-resolution snapshot and one reusable blur scratch.
    working: Option<usize>,
    optics: Option<[f32; 8]>,
}
impl Backdrop {
    /// What it reads.
    pub(super) fn bounds(&self) -> PixelBounds {
        self.bounds
    }
    /// The small images it is blurred in, if not at full resolution.
    pub(super) fn working(&self) -> Option<usize> {
        self.working
    }
    pub(super) fn is_analytic(&self) -> bool {
        self.optics.is_some()
    }
}

/// What it takes to blur for all filters of one stage.
#[derive(Default)]
pub(super) struct StageWork {
    bytes: Vec<u8>,
    /// The parameters of those with analytic optics.
    parameters: Vec<u8>,
    /// Each filter's draw, and where its vertices are or the slot of its
    /// parameters.
    filters: Vec<(usize, u32)>,
}

impl StageWork {
    pub(super) fn is_empty(&self) -> bool {
        self.filters.is_empty()
    }
    /// The slot or the vertices of the filter at this index of the draws.
    pub(super) fn place(&self, draw: usize) -> Option<u32> {
        let at = self
            .filters
            .binary_search_by_key(&draw, |(index, _)| *index);
        at.ok().map(|at| self.filters[at].1)
    }
    /// At most this many commands encode it.
    pub(super) fn commands(&self) -> usize {
        32 + 40 * self.filters.len()
    }
}

struct WorkingImages {
    width: u32,
    height: u32,
    first: TextureId,
    second: TextureId,
}
pub(super) struct Resources {
    snapshot: TextureId,
    vertex_buffer: BufferId,
    replace: RenderPipelineId,
    additive_texture: RenderPipelineId,
    additive_solid: RenderPipelineId,
    erase: RenderPipelineId,
    working: Vec<WorkingImages>,
    full_resolution_work: Option<TextureId>,
    analytic: Option<analytic::Resources>,
}

impl SgfxPaintEncoder {
    /// Enable per-pixel glass on backends supporting SGFX WGSL pipelines.
    /// Portable fixed-pipeline backends keep the mesh implementation by default.
    pub fn set_analytic_glass(&mut self, enabled: bool) {
        self.analytic_glass = enabled;
    }
    /// Number of materials rendered as opaque tint because the bounded blur
    /// budget or minimum working resolution was exceeded in the latest frame.
    pub const fn backdrop_fallback_count(&self) -> u32 {
        self.backdrop_fallbacks
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_backdrop(
        &mut self,
        tessellator: &mut Tessellator,
        draws: &mut Vec<Draw>,
        rect: Rect,
        corner_radius: f32,
        blur_radius: f32,
        tint: UiColor,
        refraction: f32,
        opacity: f32,
        scale: f32,
    ) -> Result<()> {
        if !blur_radius.is_finite() || !corner_radius.is_finite() || !refraction.is_finite() {
            return Err(Error::InvalidFrame);
        }
        let color = ui_color(tint, 1.)?;
        let opacity = opacity.clamp(0., 1.);
        if opacity <= 0. {
            return Ok(());
        }
        let physical = FloatRect::from_logical(rect, scale);
        if physical.is_empty() {
            return Ok(());
        }
        // Scrolling can leave whole materials outside an ancestor's viewport.
        // Reject those before building optical geometry or requesting scratch images.
        let Some(visible) = tessellator.effective_scissor() else {
            return Ok(());
        };
        if physical
            .intersect(FloatRect::new(
                visible.x as f32,
                visible.y as f32,
                visible.width as f32,
                visible.height as f32,
            ))
            .is_none()
        {
            return Ok(());
        }
        let lens = scarlet_ui_core::glass::decoded_lens(refraction);
        let refraction = if self.analytic_glass && lens.is_some() && blur_radius > 0. {
            refraction
        } else {
            scarlet_ui_core::glass::plain_refraction(rect, refraction)
        };
        let radius = (blur_radius.max(0.) * scale).min(MAX_PHYSICAL_RADIUS);
        let Some(bounds) = source_bounds(physical, radius, self.width, self.height) else {
            return Ok(());
        };
        if radius <= 0. {
            if let Some(geometry) = tessellator.fill_rounded_rect(rect, corner_radius)? {
                push_draw(
                    draws,
                    tessellator,
                    geometry,
                    ui_color(tint, opacity)?,
                    DrawSource::Solid,
                )?;
            }
            // An external compositor may own diffusion. A zero local blur
            // still carries the standard glass rim, without a backdrop copy,
            // scratch texture or filter pass over this window's empty canvas.
            if refraction > 0.0 {
                self.lower_glass_rim(
                    tessellator,
                    draws,
                    rect,
                    corner_radius,
                    opacity,
                    refraction,
                    scale,
                )?;
            }
            return Ok(());
        }
        // Shaders give frosted glass its color too, with a refraction of zero.
        let analytic = self.analytic_glass;
        let full_resolution = analytic || refraction > 0.0;
        // At full resolution, filter only what the visible part reads.
        let bounds = if full_resolution {
            // A lens brings what it shows from far inside.
            let shift = if lens.is_some() {
                0.5 * physical.width.min(physical.height) + 1.0
            } else {
                1.4 * 12.0 * scale + 1.0
            };
            let samples = FloatRect::new(
                visible.x as f32 - shift,
                visible.y as f32 - shift,
                visible.width as f32 + 2.0 * shift,
                visible.height as f32 + 2.0 * shift,
            );
            match source_bounds(samples, radius, self.width, self.height)
                .and_then(|read| intersect_bounds(bounds, read))
            {
                Some(bounds) => bounds,
                None => return Ok(()),
            }
        } else {
            bounds
        };
        let pixels = u64::from(bounds.width) * u64::from(bounds.height);
        if u64::from(self.width) * u64::from(self.height) > MAX_SNAPSHOT_PIXELS
            || self.backdrop_pixels.saturating_add(pixels) > MAX_FRAME_COPY_PIXELS
            || self.backdrop_filters >= MAX_FRAME_FILTERS
            || (!full_resolution && !adequate_resolution(bounds, radius))
        {
            // A lens has no color of its own, and its body is below it already.
            if lens.is_some() {
                self.backdrop_fallbacks = self.backdrop_fallbacks.saturating_add(1);
                return Ok(());
            }
            if let Some(geometry) = tessellator.fill_rounded_rect(rect, corner_radius)? {
                self.backdrop_fallbacks = self.backdrop_fallbacks.saturating_add(1);
                return push_draw(
                    draws,
                    tessellator,
                    geometry,
                    [color[0], color[1], color[2], opacity],
                    DrawSource::Solid,
                );
            }
            return Ok(());
        }
        // Optical detail is optional under load. Keep room for clipping and
        // foreground geometry; degraded glass still uses the ordinary blur.
        let refraction = if analytic || self.has_room_for_optics(tessellator) {
            refraction
        } else {
            0.0
        };
        // The material and ancestor clips affect only the output, never the halo.
        let clip_material = !analytic && refraction <= 0.0;
        if clip_material {
            tessellator.push_clip(rect, corner_radius)?;
        }
        let sampling = if full_resolution {
            FloatRect::new(0., 0., self.width as f32, self.height as f32)
        } else {
            FloatRect::new(
                bounds.x as f32,
                bounds.y as f32,
                bounds.width as f32,
                bounds.height as f32,
            )
        };
        let u0 = (physical.x - sampling.x) / sampling.width;
        let v0 = (physical.y - sampling.y) / sampling.height;
        let u1 = (physical.right() - sampling.x) / sampling.width;
        let v1 = (physical.bottom() - sampling.y) / sampling.height;
        let geometry = if analytic {
            tessellator.textured_rect(physical, [[u0, v0], [u1, v0], [u1, v1], [u0, v1]])
        } else if refraction > 0.0 {
            tessellator.refractive_rect(rect, corner_radius, sampling, refraction.clamp(0.0, 1.0))
        } else {
            tessellator.textured_rect(physical, [[u0, v0], [u1, v0], [u1, v1], [u0, v1]])
        };
        if clip_material {
            tessellator.pop_clip();
        }
        let Some(geometry) = geometry? else {
            return Ok(());
        };
        if !analytic {
            tessellator.spread_alpha(geometry)?;
        }
        if refraction > 0.0 && !analytic {
            self.optical_vertices += geometry.vertex_count as usize;
        }
        let working = self.prepare_backdrop(bounds, radius, full_resolution)?;
        self.backdrop_pixels += pixels;
        self.backdrop_filters += 1;
        tessellator.keep_draws_apart();
        // Even a material at the start of the scene must observe the background
        // clear. SGFX does not admit an empty render pass.
        if draws.is_empty() {
            let dummy = tessellator.dummy_draw()?;
            push_draw(draws, tessellator, dummy, [0.; 4], DrawSource::Solid)?;
        }
        push_draw(
            draws,
            tessellator,
            geometry,
            [1.; 4],
            DrawSource::Backdrop(Backdrop {
                bounds,
                radius,
                opacity,
                tint: color,
                working,
                optics: analytic.then_some([
                    physical.x,
                    physical.y,
                    physical.width,
                    physical.height,
                    corner_radius * scale,
                    scale,
                    refraction,
                    0.,
                ]),
            }),
        )?;
        if refraction > 0.0 && !analytic {
            self.lower_glass_rim(
                tessellator,
                draws,
                rect,
                corner_radius,
                opacity,
                refraction,
                scale,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_glass_rim(
        &mut self,
        tessellator: &mut Tessellator,
        draws: &mut Vec<Draw>,
        rect: Rect,
        corner_radius: f32,
        opacity: f32,
        refraction: f32,
        scale: f32,
    ) -> Result<()> {
        // The rim carries its own half-pixel coverage fringe. Preserve
        // ancestor clips, but do not cut that fringe at the glass boundary.
        if let Some(draw) = self.cached_glass_rim(
            tessellator,
            rect,
            corner_radius,
            opacity * refraction,
            scale,
        )? {
            draws.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
            draws.push(draw);
            return Ok(());
        }
        // The rim is lost before the rest of the frame is.
        if !self.has_room_for_optics(tessellator) {
            return Ok(());
        }
        let rim = tessellator.glass_rim(rect, corner_radius, opacity * refraction.clamp(0.0, 1.0));
        if let Some(geometry) = rim? {
            self.optical_vertices += geometry.vertex_count as usize;
            draws.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
            draws.push(Draw {
                geometry,
                source: DrawSource::Solid,
                vertex_buffer: None,
                offset: [0.0, 0.0],
                snap_phase: [0.0, 0.0],
                map: None,
                opacity: 1.0,
                stage: 0,
            });
        }
        Ok(())
    }

    /// Whether glass can take more of the vertices of a frame. The recordings
    /// of a frame are lowered on their own, but all have to fit in it.
    fn has_room_for_optics(&self, tessellator: &Tessellator) -> bool {
        let used = self.optical_vertices.max(tessellator.vertices().len());
        // A tile is small, so there is less of the rest.
        let other = if self.tile_depth > 0 {
            OTHER_VERTICES / 2
        } else {
            OTHER_VERTICES
        };
        used + other < crate::geometry::MAX_FRAME_VERTICES
    }

    fn prepare_backdrop(
        &mut self,
        bounds: PixelBounds,
        radius: f32,
        full_resolution: bool,
    ) -> Result<Option<usize>> {
        if self.backdrop.is_none() {
            let table = &self.table;
            let component = BlendComponent::new(BlendFactor::One, BlendFactor::One, BlendOp::Add);
            let additive = BlendState::new(component, component);
            let component = BlendComponent::new(
                BlendFactor::Zero,
                BlendFactor::OneMinusSourceAlpha,
                BlendOp::Add,
            );
            let erase = BlendState::new(component, component);
            self.backdrop = Some(Resources {
                snapshot: texture(
                    table,
                    self.width,
                    self.height,
                    TextureUsage::COPY_DST
                        | TextureUsage::SAMPLED
                        | TextureUsage::RENDER_ATTACHMENT,
                )?,
                vertex_buffer: table
                    .define_buffer(
                        BufferDesc::new(
                            u64::from(WORK_CAPACITY * PAINT_VERTEX_STRIDE),
                            BufferUsage::VERTEX | BufferUsage::COPY_DST,
                        )
                        .map_err(|_| Error::sgfx(Stage::DefineResources))?,
                    )
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?
                    .id(),
                replace: pipeline(table, true, BlendState::REPLACE)?,
                additive_texture: pipeline(table, true, additive)?,
                additive_solid: pipeline(table, false, additive)?,
                erase: pipeline(table, false, erase)?,
                working: Vec::new(),
                full_resolution_work: None,
                analytic: None,
            });
        }
        let (width, height) = working_extent(bounds, radius);
        let resources = self.backdrop.as_mut().ok_or(Error::InvalidFrame)?;
        if full_resolution {
            if resources.full_resolution_work.is_none() {
                resources.full_resolution_work = Some(texture(
                    &self.table,
                    self.width,
                    self.height,
                    TextureUsage::SAMPLED | TextureUsage::RENDER_ATTACHMENT,
                )?);
            }
            if self.analytic_glass && resources.analytic.is_none() {
                resources.analytic = Some(analytic::Resources::new(
                    &self.table,
                    resources.snapshot,
                    resources.full_resolution_work.unwrap(),
                    self.sampler,
                )?);
            }
            if let Some(analytic) = &mut resources.analytic {
                analytic.prepare(&self.table, self.width, self.height, self.sampler, radius)?;
            }
            return Ok(None);
        }
        if let Some(index) = resources
            .working
            .iter()
            .position(|images| images.width == width && images.height == height)
        {
            return Ok(Some(index));
        }
        let usage = TextureUsage::SAMPLED | TextureUsage::RENDER_ATTACHMENT;
        resources
            .working
            .try_reserve(1)
            .map_err(|_| Error::FrameTooComplex)?;
        resources.working.push(WorkingImages {
            width,
            height,
            first: texture(&self.table, width, height, usage)?,
            second: texture(&self.table, width, height, usage)?,
        });
        Ok(Some(resources.working.len() - 1))
    }

    fn working_images(&self, filter: Backdrop) -> Option<&WorkingImages> {
        self.backdrop.as_ref()?.working.get(filter.working?)
    }

    /// How many vertices [`work_vertices`] makes, or what takes as much of the
    /// capacity as one of the slots for parameters.
    pub(super) fn backdrop_work_vertices(&self, filter: Backdrop) -> u32 {
        if filter.is_analytic() {
            return WORK_CAPACITY.div_ceil(analytic::SLOTS as u32);
        }
        let radii = working_radii(filter, self.working_images(filter));
        QUAD_VERTICES * (1 + blur_tap_count(radii[0]) + blur_tap_count(radii[1]))
    }

    pub(super) fn backdrop_stage_work(&self, draws: &[Draw]) -> Result<StageWork> {
        let mut work = StageWork::default();
        let mut vertices = Vec::new();
        for (index, draw) in draws.iter().enumerate() {
            let DrawSource::Backdrop(filter) = draw.source else {
                continue;
            };
            if filter.is_analytic() {
                let slot =
                    analytic::add_parameters(&mut work.parameters, filter, self.width, self.height);
                work.filters.push((index, slot));
                continue;
            }
            work.filters.push((index, vertices.len() as u32));
            let working = self.working_images(filter);
            vertices.extend(work_vertices(filter, working, self.width, self.height));
        }
        if !vertices.is_empty() {
            work.bytes = encode_paint_vertices(&vertices)?;
        }
        Ok(work)
    }

    /// Append the copies and passes that blur for the visible filters of a
    /// stage. The buffer is written in order too, so all stages can use it.
    pub(super) fn encode_backdrops<'r, 'data>(
        &self,
        encoder: &mut CommandEncoder<'r, 'data>,
        table: &'r ResourceTable,
        target: TextureId,
        draws: &[Draw],
        work: &'data StageWork,
        visible: impl Fn(&Draw) -> Option<PixelBounds>,
    ) -> Result<()> {
        let resources = self.backdrop.as_ref().ok_or(Error::InvalidFrame)?;
        let (materials, filters): (Vec<_>, Vec<(Draw, Backdrop, u32)>) = work
            .filters
            .iter()
            .filter_map(|&(index, place)| match draws[index].source {
                DrawSource::Backdrop(filter) if visible(&draws[index]).is_some() => {
                    Some((draws[index], filter, place))
                }
                _ => None,
            })
            .partition(|(_, filter, _)| filter.is_analytic());
        if !filters.is_empty() {
            self.blur_portably(encoder, table, target, &filters, work)?;
        }
        // These use the snapshot until they are drawn. The others are finished
        // with it here.
        if !materials.is_empty() {
            let analytic = resources.analytic.as_ref().ok_or(Error::InvalidFrame)?;
            analytic.blur(
                encoder,
                table,
                &work.parameters,
                resources.snapshot,
                target,
                &materials,
            )?;
        }
        Ok(())
    }

    fn blur_portably<'r, 'data>(
        &self,
        encoder: &mut CommandEncoder<'r, 'data>,
        table: &'r ResourceTable,
        target: TextureId,
        filters: &[(Draw, Backdrop, u32)],
        work: &'data StageWork,
    ) -> Result<()> {
        let resources = self.backdrop.as_ref().ok_or(Error::InvalidFrame)?;
        let stage = |_| Error::sgfx(Stage::EncodeCommands);
        let target = table.texture_ref(target).map_err(stage)?;
        let snapshot = table.texture_ref(resources.snapshot).map_err(stage)?;
        let buffer = table.buffer_ref(resources.vertex_buffer).map_err(stage)?;
        let sampler = table.sampler_ref(self.sampler).map_err(stage)?;
        encoder
            .write_buffer(buffer, 0, &work.bytes)
            .map_err(stage)?;
        for (_, filter, _) in filters {
            let copy = pixel_rect(filter.bounds)?;
            encoder
                .copy_texture_to_texture(target, copy, snapshot, copy)
                .map_err(stage)?;
        }
        let mut blur = |source,
                        destination,
                        (width, height): (u32, u32),
                        area,
                        pipeline,
                        quads: &mut dyn Iterator<Item = (u32, u32)>|
         -> Result<()> {
            let descriptor = RenderPassDesc::new(
                table,
                destination,
                area,
                LoadOp::Clear(ir_color([0.; 4])?),
                StoreOp::Store,
            )
            .map_err(stage)?;
            let mut pass = encoder.begin_render_pass(descriptor).map_err(stage)?;
            pass.set_pipeline(table.render_pipeline_ref(pipeline).map_err(stage)?)
                .map_err(stage)?;
            pass.set_vertex_buffer(buffer, 0).map_err(stage)?;
            pass.set_texture(source).map_err(stage)?;
            pass.set_sampler(sampler).map_err(stage)?;
            pass.set_uniforms(DrawUniforms::new(
                pixel_transform(width, height)?,
                ir_color([1.; 4])?,
            ))
            .map_err(stage)?;
            for (first, count) in quads {
                pass.draw(count, first).map_err(stage)?;
            }
            pass.end().map_err(stage)
        };
        // Behind the quad that reduces the source.
        let quads = |filter: Backdrop, first: u32| {
            let radii = working_radii(filter, self.working_images(filter));
            let horizontal = blur_tap_count(radii[0]) * QUAD_VERTICES;
            let vertical = blur_tap_count(radii[1]) * QUAD_VERTICES;
            let first = first + QUAD_VERTICES;
            [(first, horizontal), (first + horizontal, vertical)]
        };
        for (_, filter, first_vertex) in filters {
            let Some(working) = self.working_images(*filter) else {
                continue;
            };
            let size = (working.width, working.height);
            let area = PixelRect::new(0, 0, size.0, size.1).map_err(stage)?;
            let first = table.texture_ref(working.first).map_err(stage)?;
            let second = table.texture_ref(working.second).map_err(stage)?;
            let [horizontal, vertical] = quads(*filter, *first_vertex);
            for (source, destination, pipeline, quad) in [
                (
                    snapshot,
                    first,
                    resources.replace,
                    (*first_vertex, QUAD_VERTICES),
                ),
                (first, second, resources.additive_texture, horizontal),
                (second, first, resources.additive_texture, vertical),
            ] {
                let quads = &mut core::iter::once(quad);
                blur(source, destination, size, area, pipeline, quads)?;
            }
        }
        // Refractive glass keeps source pixels at their original resolution.
        // Blur directly between snapshot and scratch; no downsample pass.
        let full: Vec<_> = filters
            .iter()
            .filter(|(_, filter, _)| filter.working.is_none())
            .collect();
        let bounds: Vec<_> = full.iter().map(|(_, filter, _)| filter.bounds).collect();
        if let Some(area) = super::bounding_area(&bounds) {
            let area = pixel_rect(area)?;
            let scratch = resources.full_resolution_work.ok_or(Error::InvalidFrame)?;
            let scratch = table.texture_ref(scratch).map_err(stage)?;
            let size = (self.width, self.height);
            for (axis, source, destination) in [(0, snapshot, scratch), (1, scratch, snapshot)] {
                let mut quads = full
                    .iter()
                    .map(|(_, filter, first)| quads(*filter, *first)[axis]);
                let pipeline = resources.additive_texture;
                blur(source, destination, size, area, pipeline, &mut quads)?;
            }
        }
        Ok(())
    }

    /// Draw glass in the pass of its stage.
    pub(super) fn composite_backdrop<'r>(
        &self,
        pass: &mut RenderPassEncoder<'_, 'r, '_>,
        table: &'r ResourceTable,
        draw: Draw,
        filter: Backdrop,
        place: u32,
        scissor: PixelBounds,
    ) -> Result<()> {
        let resources = self.backdrop.as_ref().ok_or(Error::InvalidFrame)?;
        if filter.is_analytic() {
            let analytic = resources.analytic.as_ref().ok_or(Error::InvalidFrame)?;
            let vertices = self.vertex_buffer;
            return analytic.composite(pass, table, vertices, draw, filter, place, scissor);
        }
        let stage = |_| Error::sgfx(Stage::EncodeCommands);
        let blurred = self
            .working_images(filter)
            .map_or(resources.snapshot, |working| working.first);
        let blurred = table.texture_ref(blurred).map_err(stage)?;
        let sampler = table.sampler_ref(self.sampler).map_err(stage)?;
        pass.set_vertex_buffer(table.buffer_ref(self.vertex_buffer).map_err(stage)?, 0)
            .map_err(stage)?;
        pass.set_scissor(Some(pixel_rect(scissor)?))
            .map_err(stage)?;
        let transform = pixel_transform(self.width, self.height)?;
        // Replace the affected destination by its blurred/tinted value, weighted
        // by opacity. Samples are already premultiplied, so never multiply their
        // RGB by sampled alpha again. This also handles transparent backdrops.
        for (pipeline, color, textured) in [
            (resources.erase, [0., 0., 0., filter.opacity], false),
            (
                resources.additive_texture,
                [filter.opacity * (1. - filter.tint[3]); 4],
                true,
            ),
            (
                resources.additive_solid,
                [
                    filter.tint[0] * filter.tint[3] * filter.opacity,
                    filter.tint[1] * filter.tint[3] * filter.opacity,
                    filter.tint[2] * filter.tint[3] * filter.opacity,
                    filter.tint[3] * filter.opacity,
                ],
                false,
            ),
        ] {
            pass.set_pipeline(table.render_pipeline_ref(pipeline).map_err(stage)?)
                .map_err(stage)?;
            if textured {
                pass.set_texture(blurred).map_err(stage)?;
                pass.set_sampler(sampler).map_err(stage)?;
            }
            pass.set_uniforms(DrawUniforms::new(transform, ir_color(color)?))
                .map_err(stage)?;
            pass.draw(draw.geometry.vertex_count, draw.geometry.first_vertex)
                .map_err(stage)?;
        }
        Ok(())
    }
}

fn source_bounds(rect: FloatRect, radius: f32, width: u32, height: u32) -> Option<PixelBounds> {
    // Both downsampling and reconstruction consume source pixels. Keep this
    // footprint in addition to the kernel support so stale snapshot padding is
    // never sampled by the material's output geometry.
    let halo = libm::ceilf(radius + permitted_reduction(radius)) + 1.;
    let x = libm::floorf(rect.x - halo).max(0.).min(width as f32) as u32;
    let y = libm::floorf(rect.y - halo).max(0.).min(height as f32) as u32;
    let right = libm::ceilf(rect.right() + halo).max(0.).min(width as f32) as u32;
    let bottom = libm::ceilf(rect.bottom() + halo).max(0.).min(height as f32) as u32;
    (right > x && bottom > y).then_some(PixelBounds {
        x,
        y,
        width: right.saturating_sub(x),
        height: bottom.saturating_sub(y),
    })
}
fn permitted_reduction(radius: f32) -> f32 {
    (radius / 4.).max(1.)
}
fn adequate_resolution(bounds: PixelBounds, radius: f32) -> bool {
    let maximum = 256. * permitted_reduction(radius);
    bounds.width as f32 <= maximum && bounds.height as f32 <= maximum
}

fn working_extent(bounds: PixelBounds, radius: f32) -> (u32, u32) {
    let reduction = permitted_reduction(radius);
    let size = |value| {
        (libm::ceilf(value as f32 / reduction) as u32)
            .clamp(16, 256)
            .next_power_of_two()
    };
    (size(bounds.width), size(bounds.height))
}
fn pixel_rect(bounds: PixelBounds) -> Result<PixelRect> {
    PixelRect::new(bounds.x, bounds.y, bounds.width, bounds.height)
        .map_err(|_| Error::sgfx(Stage::EncodeCommands))
}
pub(super) fn texture(
    table: &ResourceTable,
    width: u32,
    height: u32,
    usage: TextureUsage,
) -> Result<TextureId> {
    let extent = Extent2D::new(width, height).map_err(|_| Error::sgfx(Stage::DefineResources))?;
    table
        .define_texture(
            TextureDesc::new(TextureFormat::Bgra8Unorm, extent, usage)
                .map_err(|_| Error::sgfx(Stage::DefineResources))?,
        )
        .map(|texture| texture.id())
        .map_err(|_| Error::sgfx(Stage::DefineResources))
}
fn pipeline(table: &ResourceTable, textured: bool, blend: BlendState) -> Result<RenderPipelineId> {
    let mut attributes = alloc::vec![
        VertexAttribute::new(0, VertexFormat::Float32x4, 0),
        VertexAttribute::new(1, VertexFormat::Float32x4, 16)
    ];
    if textured {
        attributes.push(VertexAttribute::new(2, VertexFormat::Float32x2, 32));
    }
    let layout = VertexBufferLayout::new(PAINT_VERTEX_STRIDE, attributes)
        .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    let descriptor = RenderPipelineDesc::new(
        TextureFormat::Bgra8Unorm,
        PrimitiveTopology::TriangleList,
        layout,
        if textured {
            FragmentProgram::TextureVertexColor(TextureSampleMode::Rgba)
        } else {
            FragmentProgram::VertexColor
        },
        blend,
        RasterState::new(sgfx_core::ir::CullMode::None, FrontFace::CounterClockwise),
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    table
        .define_render_pipeline(descriptor)
        .map(|pipeline| pipeline.id())
        .map_err(|_| Error::sgfx(Stage::DefineResources))
}
fn work_vertices(
    filter: Backdrop,
    working: Option<&WorkingImages>,
    width: u32,
    height: u32,
) -> Vec<Vertex> {
    let mut vertices = Vec::with_capacity(WORK_VERTICES as usize);
    let b = filter.bounds;
    let mut quad = |uv: [[f32; 2]; 4], weight| {
        let (x, y, w, h) = match working {
            Some(working) => (0., 0., working.width as f32, working.height as f32),
            None => (b.x as f32, b.y as f32, b.width as f32, b.height as f32),
        };
        let positions = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        for index in [0, 1, 2, 0, 2, 3] {
            vertices.push(Vertex {
                position: positions[index],
                color: [weight; 4],
                tex_coord: uv[index],
            });
        }
    };
    let (u0, v0, u1, v1) = (
        b.x as f32 / width as f32,
        b.y as f32 / height as f32,
        (b.x + b.width) as f32 / width as f32,
        (b.y + b.height) as f32 / height as f32,
    );
    quad([[u0, v0], [u1, v0], [u1, v1], [u0, v1]], 1.);
    let (left, top, right, bottom, sample_width, sample_height) = if let Some(w) = working {
        (0., 0., 1., 1., w.width, w.height)
    } else {
        (u0, v0, u1, v1, width, height)
    };
    for (axis, radius) in working_radii(filter, working).into_iter().enumerate() {
        for (offset, weight) in portable_blur_kernel(radius) {
            let shift = offset
                / if axis == 0 {
                    sample_width as f32
                } else {
                    sample_height as f32
                };
            let (u, v) = if axis == 0 { (shift, 0.) } else { (0., shift) };
            quad(
                [
                    [left + u, top + v],
                    [right + u, top + v],
                    [right + u, bottom + v],
                    [left + u, bottom + v],
                ],
                weight,
            );
        }
    }
    vertices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_kernels_preserve_energy_and_have_no_sampling_gaps() {
        for step in 1..=640 {
            let radius = step as f32 / 10.;
            for mut taps in [blur_kernel(radius), portable_blur_kernel(radius)] {
                assert_eq!(taps.len(), blur_tap_count(radius) as usize);
                assert!(taps.len() <= MAX_BLUR_TAPS);
                assert!((taps.iter().map(|t| t.1).sum::<f32>() - 1.).abs() < 0.00001);
                assert!(taps.iter().all(|t| t.1 >= 0. && t.1 <= 1.));
                taps.sort_by(|a, b| a.0.total_cmp(&b.0));
                assert!(taps.windows(2).all(|p| p[1].0 - p[0].0 <= 2.001));
            }
        }
    }
    use crate::lowering::tests::RecordingExecutor;
    use scarlet_ui_core::geometry::Point;

    #[test]
    fn zero_local_blur_keeps_the_glass_rim_without_backdrop_work() {
        for analytic in [false, true] {
            for refraction in [0., 1.] {
                let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
                renderer.set_analytic_glass(analytic);
                let mut paint = PaintContext::new();
                paint.refractive_glass_rounded_rect(
                    Rect::from_xywh(20., 20., 80., 40.),
                    12.,
                    0.,
                    UiColor::rgba(1., 1., 1., 0.88),
                    refraction,
                );
                // Repeated frames also exercise the retained optical cache.
                for _ in 0..2 {
                    let frame = renderer
                        .lower(
                            &paint,
                            1000,
                            PixelBounds {
                                x: 0,
                                y: 0,
                                width: 200,
                                height: 120,
                            },
                        )
                        .unwrap();
                    let material_draws: Vec<_> = frame
                        .draws
                        .iter()
                        .filter(|draw| !matches!(draw.source, DrawSource::ClearOnly))
                        .collect();
                    assert_eq!(material_draws.len(), if refraction > 0. { 2 } else { 1 });
                    assert!(
                        frame
                            .draws
                            .iter()
                            .all(|d| !matches!(d.source, DrawSource::Backdrop(_)))
                    );
                    if refraction > 0. {
                        assert!(
                            material_draws[1].geometry.vertex_count > 6,
                            "rim geometry must survive"
                        );
                    }
                    assert_eq!(renderer.backdrop_filters, 0);
                    assert_eq!(renderer.backdrop_pixels, 0);
                    assert!(renderer.backdrop.is_none());
                }
            }
        }
    }

    #[test]
    fn optical_mesh_is_bounded_and_degrades_to_blur_where_its_meshes_do_not_fit() {
        let mut encoder = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut paint = PaintContext::new();
        for _ in 0..64 {
            paint.refractive_glass_rounded_rect(
                Rect::from_xywh(20., 20., 80., 40.),
                12.,
                12.,
                UiColor::rgba(1., 1., 1., 0.2),
                1.,
            );
        }
        let frame = encoder
            .lower(
                &paint,
                1000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 200,
                    height: 120,
                },
            )
            .unwrap();
        let glass: Vec<_> = frame
            .draws
            .iter()
            .filter(|d| matches!(d.source, DrawSource::Backdrop(_)))
            .collect();
        assert_eq!(glass.len(), 64);
        assert!(frame.vertex_bytes.len() < MAX_FRAME_VERTICES * PAINT_VERTEX_STRIDE as usize);
        assert!(
            glass[..16]
                .iter()
                .all(|d| d.geometry.vertex_count > 6 && d.geometry.vertex_count < 8192)
        );
        assert!(glass[60..].iter().all(|d| d.geometry.vertex_count < 1000));
        assert_eq!(
            encoder.backdrop_fallback_count(),
            0,
            "optical cap still preserves blur"
        );
    }

    #[test]
    fn backdrop_is_an_ordered_barrier_and_reconstructs_only_its_read_closure() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(Rect::from_xywh(0., 0., 200., 120.), 0., UiColor::WHITE);
        paint.backdrop_filter_rounded_rect(
            Rect::from_xywh(20., 20., 80., 40.),
            8.,
            12.,
            UiColor::rgba(1., 1., 1., 0.2),
        );
        paint.fill_rounded_rect(Rect::from_xywh(40., 30., 2., 20.), 0., UiColor::BLACK);
        let mut executor = RecordingExecutor::default();
        renderer
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1000,
                &[(21, 21, 1, 1)],
            )
            .unwrap();
        let kinds: Vec<_> = executor.command_kinds.iter().flatten().copied().collect();
        let copy = kinds.iter().position(|kind| *kind == "copy").unwrap();
        assert!(kinds[..copy].contains(&"end-pass"));
        assert!(
            kinds[copy..]
                .iter()
                .filter(|kind| **kind == "begin-pass")
                .count()
                >= 4
        );
        assert_eq!(
            executor.render_areas[0],
            PixelRect::new(3, 3, 114, 74).unwrap()
        );
        assert!(!kinds.contains(&"set-programmable-pipeline"));
        assert_eq!(renderer.backdrop_fallback_count(), 0);
    }

    #[test]
    fn multiple_glasses_share_one_submission_and_cull_outside_scrollport() {
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(Rect::from_xywh(0., 0., 200., 120.), 0., UiColor::WHITE);
        paint.push_rounded_clip(Rect::from_xywh(0., 0., 100., 120.), 0.);
        for i in 0..12 {
            paint.backdrop_filter_rounded_rect(
                Rect::from_xywh(10., 10. + i as f32 * 5., 60., 30.),
                8.,
                8.,
                UiColor::WHITE.with_opacity(0.2),
            );
        }
        for _ in 0..64 {
            paint.refractive_glass_rounded_rect(
                Rect::from_xywh(110., 20., 80., 40.),
                12.,
                8.,
                UiColor::WHITE,
                1.,
            );
        }
        paint.pop_clip();
        let mut executor = RecordingExecutor::default();
        renderer
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1000,
                &[(0, 0, 200, 120)],
            )
            .unwrap();
        assert_eq!(
            executor.command_kinds.len(),
            1,
            "no per-material queue submission"
        );
        assert_eq!(
            executor.command_kinds[0]
                .iter()
                .filter(|k| **k == "copy")
                .count(),
            12
        );
        assert_eq!(
            renderer.backdrop_filters, 12,
            "invisible materials consume no filter budget"
        );
        assert_eq!(renderer.backdrop_fallback_count(), 0);
    }

    #[test]
    fn nested_material_is_never_an_isolated_retained_mesh() {
        let mut local = PaintContext::new();
        local.backdrop_filter_rounded_rect(
            Rect::from_xywh(0., 0., 80., 40.),
            8.,
            12.,
            UiColor::WHITE,
        );
        let mut paint = PaintContext::new();
        paint.draw_display_list(Point::new(20., 20.), local.into_display_list());
        let mut renderer = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut executor = RecordingExecutor::default();
        // Another background each time, or the finished pixels would be kept.
        for background in [UiColor::BLACK, UiColor::BLUE] {
            renderer
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    &paint,
                    background,
                    1000,
                    &[(0, 0, 200, 120)],
                )
                .unwrap();
        }
        assert!(renderer.retained_meshes.is_empty());
        assert_eq!(renderer.backdrop.as_ref().unwrap().working.len(), 1);
        assert_eq!(
            executor
                .command_kinds
                .iter()
                .flatten()
                .filter(|kind| **kind == "copy")
                .count(),
            2
        );
    }

    #[test]
    fn scratch_classes_and_copy_work_are_bounded() {
        for width in [1, 17, 200, 2_000, 20_000] {
            for radius in [0., 1., 12., 64.] {
                let (w, h) = working_extent(
                    PixelBounds {
                        x: 0,
                        y: 0,
                        width,
                        height: width,
                    },
                    radius,
                );
                assert!((16..=256).contains(&w) && (16..=256).contains(&h));
                assert!(w.is_power_of_two() && h.is_power_of_two());
            }
        }
        let mut renderer = SgfxPaintEncoder::new(5000, 5000, false).unwrap();
        let mut paint = PaintContext::new();
        paint.backdrop_filter_rounded_rect(
            Rect::from_xywh(20., 20., 80., 40.),
            8.,
            12.,
            UiColor::rgba(0.8, 0.8, 0.8, 0.2),
        );
        let frame = renderer
            .lower(
                &paint,
                1000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 5000,
                    height: 5000,
                },
            )
            .unwrap();
        assert!(
            frame
                .draws
                .iter()
                .all(|draw| !matches!(draw.source, DrawSource::Backdrop(_)))
        );
        assert_eq!(renderer.backdrop_fallback_count(), 1);
        assert!(renderer.backdrop.is_none());

        // A small blur on a large surface must not silently become a broad,
        // aliased blur because of the working-image size cap.
        let mut renderer = SgfxPaintEncoder::new(4000, 100, false).unwrap();
        let mut paint = PaintContext::new();
        paint.backdrop_filter_rounded_rect(
            Rect::from_xywh(0., 0., 4000., 100.),
            8.,
            1.,
            UiColor::WHITE,
        );
        let frame = renderer
            .lower(
                &paint,
                1000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 4000,
                    height: 100,
                },
            )
            .unwrap();
        assert!(
            frame
                .draws
                .iter()
                .all(|draw| !matches!(draw.source, DrawSource::Backdrop(_)))
        );
        assert_eq!(renderer.backdrop_fallback_count(), 1);
        assert!(renderer.backdrop.is_none());
    }

    #[test]
    fn a_lens_without_budget_leaves_what_is_below_it() {
        use scarlet_ui_core::glass::GlassLens;
        let full = PixelBounds {
            x: 0,
            y: 0,
            width: 5000,
            height: 5000,
        };
        for analytic in [false, true] {
            let mut renderer = SgfxPaintEncoder::new(5000, 5000, false).unwrap();
            renderer.set_analytic_glass(analytic);
            let mut paint = PaintContext::new();
            let rect = Rect::from_xywh(20., 20., 80., 40.);
            paint.glass_lens_rounded_rect(rect, 20., GlassLens::Drop, 1.);
            let frame = renderer.lower(&paint, 1000, full).unwrap();
            assert!(
                (frame.draws.iter()).all(|draw| matches!(draw.source, DrawSource::ClearOnly)),
                "analytic={analytic}: nothing may cover the label"
            );
            assert_eq!(renderer.backdrop_fallback_count(), 1);
        }
    }

    #[test]
    fn blur_weights_preserve_premultiplied_channels_and_scale() {
        let filter = Backdrop {
            bounds: PixelBounds {
                x: 10,
                y: 10,
                width: 100,
                height: 50,
            },
            radius: 12.,
            opacity: 1.,
            tint: [0.; 4],
            working: Some(0),
            optics: None,
        };
        assert_eq!(WEIGHTS.iter().sum::<f32>(), 256.);
        let mut renderer = SgfxPaintEncoder::new(200, 100, false).unwrap();
        renderer
            .prepare_backdrop(filter.bounds, filter.radius, false)
            .unwrap();
        let resources = renderer.backdrop.as_ref().unwrap();
        let vertices = work_vertices(filter, Some(&resources.working[0]), 200, 100);
        let radii = working_radii(filter, Some(&resources.working[0]));
        assert_eq!(
            vertices.len(),
            ((1 + blur_tap_count(radii[0]) + blur_tap_count(radii[1])) * QUAD_VERTICES) as usize
        );
        for vertex in &vertices[6..] {
            assert_eq!(vertex.color, [vertex.color[0]; 4]);
        }
        assert_eq!(
            source_bounds(FloatRect::new(20., 20., 40., 20.), 12., 200, 100).unwrap(),
            PixelBounds {
                x: 4,
                y: 4,
                width: 72,
                height: 52
            }
        );
    }
}
