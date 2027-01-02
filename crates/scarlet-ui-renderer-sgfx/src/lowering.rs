//! Paint-command to persistent SGFX IR lowering.
mod backdrop;
mod batching;
mod optical_cache;
mod retained;
mod shadow_cache;
mod stages;
mod still;
pub(crate) mod text_runs;
mod tiles;
mod transformed;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use scarlet_ui_core::buffer::Buffer;
use scarlet_ui_core::color::Color as UiColor;
use scarlet_ui_core::platform::DamageRect;
use scarlet_ui_core::geometry::Affine;
use scarlet_ui_core::backend::{GlyphRasterKey, RasterizedGlyph, RecordedPaint, rasterize_text_cached, rasterize_text_cached_with_font_stack};
use scarlet_ui_core::backend::{IconMaskKey, rasterize_icon};
use scarlet_ui_core::backend::{BufferHandle, PaintBuffer, PaintCommand, PaintExtension};
use scarlet_ui_core::drawing::PaintContext;
use sgfx_core::backend::CommandExecutor;
use sgfx_core::ir::{
    AddressMode, BlendState, BufferDesc, BufferId, BufferUsage, Color, CommandEncoder,
    CompareFunction, DepthLoadOp, DepthState, DrawUniforms, Extent2D, FilterMode, FragmentProgram,
    FrontFace, LoadOp, MAX_COMMANDS, PixelRect, PrimitiveTopology, RasterState, RenderPassDesc,
    RenderPassEncoder, RenderPipelineDesc, RenderPipelineId, ResourceTable, SamplerDesc, SamplerId,
    StoreOp, TextureDesc, TextureFormat, TextureId, TextureSampleMode, TextureUsage, TextureWrite,
    Transform, VertexAttribute, VertexBufferLayout, VertexFormat, Viewport,
};

use crate::canvas::{
    SgfxCanvasFrame, SgfxCanvasPaint, SgfxCanvasVertex, SgfxMesh, SgfxTexture, SgfxTextureSource,
};
use crate::error::{Error, ExceededLimit, FrameError, Result, Stage};
use crate::external_surface::{ExternalGpuSurfacePaint, SgfxFrameLease};
use crate::geometry::{
    FloatRect, GeometryRange, MAX_FRAME_VERTICES, PixelBounds, Shadow, Tessellator, Vertex,
};

const PAINT_VERTEX_STRIDE: u32 = 40;
/// More memory than for these is given back after a frame.
const MAX_KEPT_VERTICES: usize = 1 << 16;
const PASS_COMMANDS: usize = 2;
const CANVAS_PASS_COMMANDS: usize = PASS_COMMANDS + 2; // viewport and scissor
const MAX_PAINT_DRAW_COMMANDS: usize = 7;
const MAX_CANVAS_DRAW_COMMANDS: usize = 6;
const GLYPH_ATLAS_SIZE: u32 = 2_048;
const GLYPH_ATLAS_PADDING: u32 = 1;
const MAX_GLYPH_ENTRIES: usize = 1_024;
const MAX_ICON_ENTRIES: usize = 256;
const MAX_GLYPH_ATLASES: usize = 2;
const MAX_BUFFER_TEXTURES: usize = 128;
const CANVAS_VERTEX_STRIDE: u32 = 40;
const MAX_CANVASES: usize = 32;
const MAX_CANVAS_MESHES: usize = 256;
const MAX_CANVAS_TEXTURES: usize = 128;
const MAX_CANVAS_DRAWS: usize = 240;
const GRADIENT_BAND_COUNT: usize = 8;
const CANVAS_TARGET_TEX_COORDS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

#[derive(Clone, Copy, PartialEq)]
enum DrawSource {
    Solid,
    // A degenerate draw only for a damage pass with no visible geometry.
    ClearOnly,
    Texture(TextureId),
    PixelTexture(TextureId),
    PremultipliedTexture(TextureId),
    Glyph(TextureId),
    IconGlyph(TextureId),
    /// A mask that a transform moved off the pixel grid.
    SmoothGlyph(TextureId),
    // An ordered pass barrier, never batchable or retained as an isolated mesh.
    Backdrop(backdrop::Backdrop),
}

#[derive(Clone, Copy)]
struct Draw {
    geometry: GeometryRange,
    source: DrawSource,
    vertex_buffer: Option<BufferId>,
    offset: [f32; 2],
    // Text keeps its logical x and baseline; images/icons keep their fractional phase.
    snap_phase: [f32; 2],
    // Applied to the vertices by the GPU, for the mesh of a transformed recording.
    map: Option<scarlet_ui_core::geometry::Affine>,
    opacity: f32,
    /// See [`stages`].
    stage: u32,
}

enum UploadBytes<'frame> {
    Borrowed(&'frame [u8]),
    Shared(Arc<[u8]>),
}

impl UploadBytes<'_> {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Shared(bytes) => bytes,
        }
    }
}

struct TextureUpload<'frame> {
    texture: TextureId,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    bytes: UploadBytes<'frame>,
}

impl TextureUpload<'_> {
    /// An alpha mask with empty texels around it.
    fn with_border(&self, border: u32) -> TextureUpload<'static> {
        let (width, height) = (self.width + 2 * border, self.height + 2 * border);
        let mut bytes = alloc::vec![0; width as usize * height as usize];
        let rows = self.bytes.as_slice().chunks(self.bytes_per_row as usize);
        let targets = bytes.chunks_exact_mut(width as usize).skip(border as usize);
        for (row, target) in rows.zip(targets).take(self.height as usize) {
            target[border as usize..][..self.width as usize]
                .copy_from_slice(&row[..self.width as usize]);
        }
        TextureUpload {
            texture: self.texture,
            x: self.x - border,
            y: self.y - border,
            width,
            height,
            bytes_per_row: width,
            bytes: UploadBytes::Shared(Arc::from(bytes)),
        }
    }
}

struct LoweredFrame<'frame> {
    vertex_bytes: Vec<u8>,
    draws: Vec<Draw>,
    uploads: Vec<TextureUpload<'frame>>,
    transformed_meshes: Vec<(u64, u32, u32)>,
}

fn texture_upload_scheduled(
    uploads: &[TextureUpload<'_>],
    texture: TextureId,
    bounds: PixelBounds,
) -> bool {
    uploads.iter().any(|upload| {
        upload.texture == texture
            && upload.x == bounds.x
            && upload.y == bounds.y
            && upload.width == bounds.width
            && upload.height == bounds.height
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextureUploadState {
    Pending,
    Uploaded,
}

#[derive(Clone)]
struct BufferTexture {
    texture: TextureId,
    buffer_identity: u64,
    revision: u64,
    width: u32,
    height: u32,
    capacity_width: u32,
    capacity_height: u32,
    used_frame: u64,
    upload_state: TextureUploadState,
    source: Option<Weak<Buffer>>,
}

struct GlyphTexture {
    key: GlyphRasterKey,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    upload_state: TextureUploadState,
}

struct IconTexture {
    key: IconMaskKey,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    upload_state: TextureUploadState,
}

struct GlyphAtlas {
    texture: TextureId,
    entries: Vec<GlyphTexture>,
    /// Where each glyph is among these.
    index: hashbrown::HashMap<GlyphRasterKey, usize>,
    icon_entries: Vec<IconTexture>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    used_frame: u64,
    generation: u64,
    /// The first texel has been filled. Shapes have no texture coordinates, so
    /// drawn with this mask they stay whole, and can go with the text they are
    /// among.
    has_white: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtlasEntryKind {
    Glyph,
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlyphAtlasCacheAction {
    Append(usize),
    Recycle(usize),
    Create,
}

impl GlyphAtlas {
    fn new(texture: TextureId) -> Self {
        Self {
            texture,
            entries: Vec::new(),
            index: hashbrown::HashMap::new(),
            icon_entries: Vec::new(),
            // Beside the white texel.
            cursor_x: 1,
            cursor_y: 0,
            row_height: 1,
            used_frame: 0,
            generation: 0,
            has_white: false,
        }
    }

    fn reset(&mut self, frame_serial: u64) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.clear();
        self.index.clear();
        self.icon_entries.clear();
        self.cursor_x = 1;
        self.cursor_y = 0;
        self.row_height = 1;
        self.used_frame = frame_serial;
    }

    fn can_allocate(&self, kind: AtlasEntryKind, width: u32, height: u32) -> bool {
        let has_entry_capacity = match kind {
            AtlasEntryKind::Glyph => self.entries.len() < MAX_GLYPH_ENTRIES,
            AtlasEntryKind::Icon => self.icon_entries.len() < MAX_ICON_ENTRIES,
        };
        has_entry_capacity && self.next_slot(width, height).is_some()
    }

    fn allocate(&mut self, kind: AtlasEntryKind, width: u32, height: u32) -> Option<PixelBounds> {
        if !self.can_allocate(kind, width, height) {
            return None;
        }
        let (bounds, cursor_x, cursor_y, row_height) = self.next_slot(width, height)?;
        self.cursor_x = cursor_x;
        self.cursor_y = cursor_y;
        self.row_height = row_height;
        Some(bounds)
    }

    /// Every slot has empty texels on all sides, for filtering its edges.
    /// Neighbors share them.
    fn next_slot(&self, width: u32, height: u32) -> Option<(PixelBounds, u32, u32, u32)> {
        const LIMIT: u32 = GLYPH_ATLAS_SIZE - GLYPH_ATLAS_PADDING;
        let padded_width = width.checked_add(GLYPH_ATLAS_PADDING)?;
        let padded_height = height.checked_add(GLYPH_ATLAS_PADDING)?;
        if padded_width > LIMIT || padded_height > LIMIT {
            return None;
        }

        let mut x = self.cursor_x;
        let mut y = self.cursor_y;
        let mut row_height = self.row_height;
        if x.checked_add(padded_width)
            .is_none_or(|right| right > LIMIT)
        {
            x = 0;
            y = y.checked_add(row_height)?;
            row_height = 0;
        }
        if y.checked_add(padded_height)
            .is_none_or(|bottom| bottom > LIMIT)
        {
            return None;
        }

        Some((
            PixelBounds {
                x: x + GLYPH_ATLAS_PADDING,
                y: y + GLYPH_ATLAS_PADDING,
                width,
                height,
            },
            x.checked_add(padded_width)?,
            y,
            row_height.max(padded_height),
        ))
    }

    fn empty_can_allocate(width: u32, height: u32) -> bool {
        [width, height]
            .into_iter()
            .all(|side| side < GLYPH_ATLAS_SIZE - 2 * GLYPH_ATLAS_PADDING)
    }
}

fn glyph_atlas_cache_action(
    atlases: &[GlyphAtlas],
    frame_serial: u64,
    kind: AtlasEntryKind,
    width: u32,
    height: u32,
    max_atlases: usize,
) -> Option<GlyphAtlasCacheAction> {
    if !GlyphAtlas::empty_can_allocate(width, height) {
        return None;
    }
    if let Some(index) = atlases.iter().position(|atlas| {
        atlas.used_frame == frame_serial && atlas.can_allocate(kind, width, height)
    }) {
        return Some(GlyphAtlasCacheAction::Append(index));
    }
    if let Some(index) = atlases
        .iter()
        .position(|atlas| atlas.used_frame != frame_serial)
    {
        return Some(GlyphAtlasCacheAction::Recycle(index));
    }
    if atlases.len() < max_atlases {
        Some(GlyphAtlasCacheAction::Create)
    } else {
        None
    }
}

struct CanvasTarget {
    source: Weak<SgfxCanvasFrame>,
    handle_id: u64,
    texture: TextureId,
    depth: Option<TextureId>,
    width: u32,
    height: u32,
    capacity_width: u32,
    capacity_height: u32,
    used_in_frame: bool,
    revision: u64,
    initialized: bool,
    /// Draws are missing because their external texture was not bound.
    incomplete: bool,
}

struct CanvasMesh {
    source: Weak<SgfxMesh>,
    handle_id: u64,
    revision: u64,
    buffer: BufferId,
    vertex_count: u32,
    capacity_vertices: u32,
    uploaded: bool,
    used_in_frame: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CanvasMeshCacheAction {
    Reuse,
    Upload,
    Reallocate(u32),
}

fn canvas_mesh_cache_action(
    cached_revision: u64,
    capacity_vertices: u32,
    revision: u64,
    vertex_count: u32,
) -> Result<CanvasMeshCacheAction> {
    if cached_revision == revision {
        return Ok(CanvasMeshCacheAction::Reuse);
    }
    if vertex_count <= capacity_vertices {
        return Ok(CanvasMeshCacheAction::Upload);
    }
    vertex_count
        .checked_next_power_of_two()
        .map(CanvasMeshCacheAction::Reallocate)
        .ok_or(Error::FrameTooComplex)
}

fn canvas_frame_has_revision_conflict(frame: &SgfxCanvasFrame) -> bool {
    frame.draws.iter().enumerate().any(|(index, draw)| {
        frame.draws[..index].iter().any(|previous| {
            (previous.mesh.handle == draw.mesh.handle
                && previous.mesh.revision != draw.mesh.revision)
                || match (&previous.texture, &draw.texture) {
                    (Some(previous), Some(current)) => {
                        previous.handle == current.handle && previous.revision != current.revision
                    }
                    _ => false,
                }
        })
    })
}

fn validate_depth_support(requested: bool, supported: bool) -> Result<()> {
    if requested && !supported {
        Err(Error::DepthUnsupported)
    } else {
        Ok(())
    }
}

fn canvas_pass_reaches_frame_end(
    mesh_indices: &[usize],
    mut draw_index: usize,
    prefix_commands: usize,
) -> bool {
    let mut command_count = prefix_commands.saturating_add(CANVAS_PASS_COMMANDS);
    while draw_index < mesh_indices.len() {
        if mesh_indices.get(draw_index).is_none() {
            return false;
        }
        if command_count.saturating_add(MAX_CANVAS_DRAW_COMMANDS) > MAX_COMMANDS {
            return false;
        }
        command_count = command_count.saturating_add(MAX_CANVAS_DRAW_COMMANDS);
        draw_index += 1;
    }
    draw_index == mesh_indices.len()
}

struct CanvasTexture {
    handle_id: u64,
    revision: u64,
    texture: TextureId,
    source: Arc<SgfxTexture>,
    uploaded: bool,
    external_bound: bool,
}

/// One logical texture awaiting a platform image import.
#[derive(Clone, Debug)]
pub struct SgfxExternalTextureBinding {
    texture: TextureId,
    source: Arc<dyn PaintExtension>,
}

impl SgfxExternalTextureBinding {
    /// Logical sampled texture that must be mapped by the active SGFX session.
    pub const fn texture(&self) -> TextureId {
        self.texture
    }

    /// Type-erased platform image owner associated with this texture.
    pub fn source(&self) -> &dyn PaintExtension {
        self.source.as_ref()
    }
}

/// Persistent logical SGFX resources and retained ScarletUI paint caches.
///
/// Physical images and all execution state remain owned by SGFX backend
/// sessions composed around this encoder.
pub struct SgfxPaintEncoder {
    table: Rc<ResourceTable>,
    targets: Vec<TextureId>,
    vertex_buffer: BufferId,
    solid_pipeline: RenderPipelineId,
    texture_pipeline: RenderPipelineId,
    premultiplied_pipeline: RenderPipelineId,
    glyph_pipeline: RenderPipelineId,
    sampler: SamplerId,
    pixel_sampler: SamplerId,
    buffer_textures: Vec<BufferTexture>,
    glyph_atlases: Vec<GlyphAtlas>,
    glyph_atlas_rebuild_required: bool,
    /// What the last [`Error::FrameTooComplex`] was about, where known.
    exceeded: core::cell::Cell<Option<ExceededLimit>>,
    canvas_pipeline: RenderPipelineId,
    canvas_texture_pipeline: RenderPipelineId,
    canvas_depth_pipeline: Option<RenderPipelineId>,
    canvas_depth_texture_pipeline: Option<RenderPipelineId>,
    canvas_dummy_buffer: BufferId,
    canvas_targets: Vec<CanvasTarget>,
    canvas_meshes: Vec<CanvasMesh>,
    canvas_textures: Vec<CanvasTexture>,
    free_external_textures: Vec<(TextureId, TextureFormat, u32, u32)>,
    frame_serial: u64,
    width: u32,
    height: u32,
    supports_depth: bool,
    retained_meshes: Vec<retained::RetainedMesh>,
    retained_mesh_index: BTreeMap<(u64, u32), usize>,
    mesh_candidates: BTreeSet<(u64, u32)>,
    previous_mesh_candidates: BTreeSet<(u64, u32)>,
    retained_gpu_mesh_count: usize,
    recording_mesh: bool,
    shadow_cache: Option<shadow_cache::ShadowCache>,
    shape_cache: crate::geometry::ShapeCache,
    text_runs: text_runs::TextRuns,
    /// Memory for the vertices of a frame, kept from one to the next.
    vertex_storage: Vec<Vertex>,
    /// The same for the rectangles of the tiles themselves.
    tile_vertices: Vec<Vertex>,
    optical_cache: optical_cache::OpticalCache,
    transformed_meshes: transformed::TransformedMeshes,
    backdrop: Option<backdrop::Resources>,
    repair_target: Option<TextureId>,
    still: still::Still,
    backdrop_pixels: u64,
    backdrop_filters: u32,
    /// Vertices of the glass without a cached mesh, or of the whole frame.
    optical_vertices: usize,
    backdrop_fallbacks: u32,
    analytic_glass: bool,
    raster_tiles: Vec<tiles::Tile>,
    raster_layer_plans: Vec<tiles::LayerPlan>,
    raster_activities: Vec<tiles::Activity>,
    raster_motions: Vec<tiles::Motion>,
    tile_backdrops: Vec<[Option<backdrop::Resources>; tiles::MAX_COLUMNS as usize]>,
    tile_depth: usize,
    // Logical translation from window coordinates into the current raster tile.
    tile_translation: scarlet_ui_core::geometry::Point,
}

impl SgfxPaintEncoder {
    /// Define the persistent logical resources for a two-slot encoder.
    ///
    /// # Arguments
    ///
    /// * `width` - Physical target width in pixels.
    /// * `height` - Physical target height in pixels.
    /// * `supports_depth` - Whether retained canvases may request depth testing.
    ///
    /// # Returns
    ///
    /// A logical encoder, or a lowering error for invalid dimensions or SGFX
    /// resource-definition failure.
    pub fn new(width: u32, height: u32, supports_depth: bool) -> Result<Self> {
        Self::with_target_count(width, height, supports_depth, 2)
    }

    /// Define persistent logical resources with an explicit target count.
    ///
    /// Presentation integrations that retain the currently displayed image
    /// may need three targets so rendering can continue while one image is
    /// displayed and another is pending at the compositor.
    ///
    /// # Arguments
    ///
    /// * `width` - Physical target width in pixels.
    /// * `height` - Physical target height in pixels.
    /// * `supports_depth` - Whether retained canvases may request depth testing.
    /// * `target_count` - Number of logical presentation targets to allocate.
    ///
    /// # Returns
    ///
    /// A logical encoder, or a lowering error for invalid dimensions, an empty
    /// target set, or SGFX resource-definition failure.
    pub fn with_target_count(
        width: u32,
        height: u32,
        supports_depth: bool,
        target_count: usize,
    ) -> Result<Self> {
        if width == 0 || height == 0 || target_count == 0 {
            return Err(Error::InvalidFrame);
        }
        let table = Rc::new(ResourceTable::new());
        let extent =
            Extent2D::new(width, height).map_err(|_| Error::sgfx(Stage::DefineResources))?;
        let target_usage = TextureUsage::RENDER_ATTACHMENT
            | TextureUsage::COPY_SRC
            | TextureUsage::COPY_DST
            | TextureUsage::PRESENT;

        let mut targets = Vec::new();
        targets
            .try_reserve_exact(target_count)
            .map_err(|_| Error::FrameTooComplex)?;
        for _ in 0..target_count {
            let target = table
                .define_texture(
                    TextureDesc::new(TextureFormat::Bgra8Unorm, extent, target_usage)
                        .map_err(|_| Error::sgfx(Stage::DefineResources))?,
                )
                .map_err(|_| Error::sgfx(Stage::DefineResources))?
                .id();
            targets.push(target);
        }

        let vertex_bytes = u64::try_from(MAX_FRAME_VERTICES)
            .ok()
            .and_then(|count| count.checked_mul(u64::from(PAINT_VERTEX_STRIDE)))
            .ok_or(Error::FrameTooComplex)?;
        let vertex_buffer = table
            .define_buffer(
                BufferDesc::new(vertex_bytes, BufferUsage::VERTEX | BufferUsage::COPY_DST)
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?,
            )
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();

        let solid_pipeline = define_colored_pipeline(&table, FragmentProgram::VertexColor)?.id();
        let texture_pipeline = define_colored_pipeline(
            &table,
            FragmentProgram::TextureVertexColor(TextureSampleMode::Rgba),
        )?
        .id();
        let glyph_pipeline = define_colored_pipeline(
            &table,
            FragmentProgram::TextureVertexColor(TextureSampleMode::AlphaMask),
        )?
        .id();
        let premultiplied_pipeline = tiles::pipeline(&table)?;
        let sampler = table
            .define_sampler(SamplerDesc::new(
                // Keep scaled images and external surfaces smooth. Physical
                // glyph masks and integer-aligned tiles use pixel_sampler.
                FilterMode::Linear,
                FilterMode::Linear,
                AddressMode::ClampToEdge,
                AddressMode::ClampToEdge,
            ))
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();
        let pixel_sampler = table
            .define_sampler(SamplerDesc::new(
                FilterMode::Nearest,
                FilterMode::Nearest,
                AddressMode::ClampToEdge,
                AddressMode::ClampToEdge,
            ))
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();
        let glyph_atlas = GlyphAtlas::new(define_sampled_texture(
            &table,
            TextureFormat::R8Unorm,
            GLYPH_ATLAS_SIZE,
            GLYPH_ATLAS_SIZE,
        )?);
        let mut glyph_atlases = Vec::new();
        glyph_atlases
            .try_reserve_exact(1)
            .map_err(|_| Error::FrameTooComplex)?;
        glyph_atlases.push(glyph_atlas);
        let canvas_pipeline = define_canvas_pipeline(&table, false)?.id();
        let canvas_texture_pipeline = define_canvas_texture_pipeline(&table, false)?.id();
        let canvas_dummy_buffer = table
            .define_buffer(
                BufferDesc::new(
                    u64::from(CANVAS_VERTEX_STRIDE) * 3,
                    BufferUsage::VERTEX | BufferUsage::COPY_DST,
                )
                .map_err(|_| Error::sgfx(Stage::DefineResources))?,
            )
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();

        Ok(Self {
            retained_meshes: Vec::new(),
            retained_mesh_index: BTreeMap::new(),
            mesh_candidates: BTreeSet::new(),
            previous_mesh_candidates: BTreeSet::new(),
            retained_gpu_mesh_count: 0,
            analytic_glass: false,
            raster_tiles: Vec::new(),
            raster_layer_plans: Vec::new(),
            raster_activities: Vec::new(),
            raster_motions: Vec::new(),
            tile_backdrops: Vec::new(),
            tile_depth: 0,
            tile_translation: scarlet_ui_core::geometry::Point::ZERO,
            shadow_cache: None,
            text_runs: Default::default(),
            shape_cache: crate::geometry::ShapeCache::default(),
            vertex_storage: Vec::new(),
            tile_vertices: Vec::new(),
            optical_cache: optical_cache::OpticalCache::default(),
            transformed_meshes: transformed::TransformedMeshes::default(),
            backdrop: None,
            repair_target: None,
            still: still::Still::default(),
            backdrop_pixels: 0,
            backdrop_filters: 0,
            optical_vertices: 0,
            backdrop_fallbacks: 0,
            recording_mesh: false,
            table,
            targets,
            vertex_buffer,
            solid_pipeline,
            texture_pipeline,
            premultiplied_pipeline,
            glyph_pipeline,
            sampler,
            pixel_sampler,
            buffer_textures: Vec::new(),
            glyph_atlases,
            glyph_atlas_rebuild_required: false,
            exceeded: core::cell::Cell::new(None),
            canvas_pipeline,
            canvas_texture_pipeline,
            canvas_depth_pipeline: None,
            canvas_depth_texture_pipeline: None,
            canvas_dummy_buffer,
            canvas_targets: Vec::new(),
            canvas_meshes: Vec::new(),
            canvas_textures: Vec::new(),
            free_external_textures: Vec::new(),
            frame_serial: 0,
            width,
            height,
            supports_depth,
        })
    }

    /// Clone the resource table shared with a backend executor.
    ///
    /// # Returns
    ///
    /// Shared ownership of this encoder's logical resource table.
    pub fn resource_table(&self) -> Rc<ResourceTable> {
        Rc::clone(&self.table)
    }

    /// External slots no longer referenced by this frame. A bound slot must
    /// be detached only after accepted GPU work retires, before recycling it.
    pub fn unused_external_textures(&self, paint: &PaintContext<'_>) -> Vec<(TextureId, bool)> {
        if paint.commands().iter().any(is_nested) {
            return self.unused_external_textures(&extension_context(paint));
        }
        let mut active = Vec::new();
        for command in paint.commands() {
            let PaintCommand::Extension { payload, .. } = command else {
                continue;
            };
            if let Some(surface) = payload
                .as_ref()
                .as_any()
                .downcast_ref::<ExternalGpuSurfacePaint>()
            {
                active.push(surface.texture.handle.id());
            } else if let Some(canvas) = payload.as_ref().as_any().downcast_ref::<SgfxCanvasPaint>()
            {
                for draw in &canvas.frame.draws {
                    if let Some(texture) = &draw.texture {
                        active.push(texture.handle.id());
                    }
                }
            }
        }
        self.canvas_textures
            .iter()
            .filter(|t| {
                if t.source.external_source().is_none() || active.contains(&t.handle_id) {
                    return false;
                }
                // A producer can retain a small pool of reusable BGRA wrappers.
                // Keep its imported views across alternating frames while any
                // outside owner retains the wrapper. Count the texture Arc, not
                // its platform payload, which can have unrelated capability owners.
                // Immutable NV12 frames keep their eager retirement policy.
                !(matches!(&t.source.source, SgfxTextureSource::ExternalBgra8(_))
                    && Arc::strong_count(&t.source) > 1)
            })
            .map(|t| (t.texture, t.external_bound))
            .collect()
    }

    /// Recycle an external logical slot after the platform has retired its reads
    /// and detached the old image. Descriptor-compatible slots avoid exhausting
    /// the immutable resource table during indefinite video playback.
    pub fn retire_external_texture(&mut self, texture: TextureId) -> Result<()> {
        let index = self
            .canvas_textures
            .iter()
            .position(|t| t.texture == texture && t.source.external_source().is_some())
            .ok_or(Error::InvalidFrame)?;
        let old = self.canvas_textures.remove(index);
        let format = if old.source.is_nv12() {
            TextureFormat::Nv12
        } else {
            TextureFormat::Bgra8Unorm
        };
        self.free_external_textures
            .push((texture, format, old.source.width, old.source.height));
        Ok(())
    }

    /// Define external canvas textures referenced by this paint list and return
    /// every image that the platform session has not imported yet.
    pub fn prepare_external_textures(
        &mut self,
        paint: &PaintContext<'_>,
    ) -> Result<Vec<SgfxExternalTextureBinding>> {
        if paint.commands().iter().any(is_nested) {
            return self.prepare_external_textures(&extension_context(paint));
        }
        let mut pending = Vec::new();
        for command in paint.commands() {
            let PaintCommand::Extension { payload, .. } = command else {
                continue;
            };
            if let Some(surface) = payload
                .as_ref()
                .as_any()
                .downcast_ref::<ExternalGpuSurfacePaint>()
            {
                self.prepare_external_texture(&surface.texture, &mut pending)?;
            } else if let Some(canvas) = payload.as_ref().as_any().downcast_ref::<SgfxCanvasPaint>()
            {
                for draw in &canvas.frame.draws {
                    if let Some(texture) = draw.texture.as_ref() {
                        self.prepare_external_texture(texture, &mut pending)?;
                    }
                }
            }
        }
        Ok(pending)
    }

    fn prepare_external_texture(
        &mut self,
        texture: &Arc<SgfxTexture>,
        pending: &mut Vec<SgfxExternalTextureBinding>,
    ) -> Result<()> {
        let Some(source) = texture.external_source() else {
            return Ok(());
        };
        let source = Arc::clone(source);
        let index = self.canvas_texture(texture)?;
        let cached = &self.canvas_textures[index];
        if cached.external_bound
            || pending
                .iter()
                .any(|binding| binding.texture == cached.texture)
        {
            return Ok(());
        }
        pending.push(SgfxExternalTextureBinding {
            texture: cached.texture,
            source,
        });
        Ok(())
    }

    /// Record that the active backend session imported an external texture.
    pub fn mark_external_texture_bound(&mut self, texture: TextureId) -> Result<()> {
        let cached = self
            .canvas_textures
            .iter_mut()
            .find(|cached| cached.texture == texture)
            .ok_or(Error::InvalidFrame)?;
        if cached.source.external_source().is_none() {
            return Err(Error::InvalidFrame);
        }
        cached.external_bound = true;
        // The same revision of a canvas can now show more than it did.
        for target in &mut self.canvas_targets {
            target.initialized &= !target.incomplete;
        }
        Ok(())
    }

    /// Invalidate cached canvas contents after discarding a partially encoded frame.
    ///
    /// # Returns
    ///
    /// Nothing. Call only after all accepted work retired successfully. A canvas
    /// may have been modified by an accepted pass before a later pass was rejected,
    /// so its previous revision no longer certifies its pixels. Accepted mesh and
    /// texture uploads remain valid and are not needlessly uploaded again. The
    /// next presentation target must also be fully repainted by the platform.
    pub fn discard_frame(&mut self) {
        self.still.invalidate();
        for tile in &mut self.raster_tiles {
            tile.invalidate();
        }
        if let Some(cache) = self.shadow_cache.as_mut() {
            cache.list_id = 0;
        }
        for target in &mut self.canvas_targets {
            target.initialized = false;
        }
    }

    /// Describe why [`Self::encode_frame`] failed, for a log or a failure report.
    ///
    /// # Arguments
    ///
    /// * `error` - The error that the last call returned.
    ///
    /// # Returns
    ///
    /// The error's message. For a frame that was too complex it also names the
    /// limit, where known, and how much was needed when encoding stopped.
    pub fn failure_reason<E: core::fmt::Display>(
        &self,
        error: &FrameError<E>,
    ) -> alloc::string::String {
        match (error, self.exceeded.get()) {
            (FrameError::Lowering(Error::FrameTooComplex), Some(exceeded)) => {
                alloc::format!("{error} ({exceeded})")
            }
            _ => alloc::format!("{error}"),
        }
    }

    /// Note a limit that the frame does not fit in.
    fn too_complex(&self, name: &'static str, limit: usize, needed: usize) -> Error {
        self.exceeded.set(Some(ExceededLimit {
            name,
            limit,
            needed,
        }));
        Error::FrameTooComplex
    }

    /// Return the logical presentation texture for a target slot.
    ///
    /// # Arguments
    ///
    /// * `slot` - Logical target slot, in the range selected at construction.
    ///
    /// # Returns
    ///
    /// The slot's texture identifier, or `None` for an invalid slot.
    pub fn target_texture(&self, slot: usize) -> Option<TextureId> {
        self.targets.get(slot).copied()
    }

    /// Return the physical width encoded into logical target resources.
    ///
    /// # Returns
    ///
    /// Target width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Return the physical height encoded into logical target resources.
    ///
    /// # Returns
    ///
    /// Target height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Encode one ScarletUI frame and submit its ordered command buffers.
    ///
    /// # Arguments
    ///
    /// * `executor` - Backend-owned executor supplied by the composition root
    ///   and bound to this encoder's resources.
    /// * `slot` - Logical destination target slot.
    /// * `copy_from` - Optional distinct source slot copied before painting.
    /// * `paint` - Backend-neutral paint commands and borrowed buffer data.
    /// * `background` - Straight-alpha background clear color.
    /// * `scale_milli` - Physical scale in milli-units.
    /// * `render_areas` - Physical `(x, y, width, height)` regions to redraw.
    ///
    /// # Returns
    ///
    /// Success after the executor accepts all ordered command buffers, a portable
    /// lowering error, or the executor's backend-owned error. Success alone does
    /// not establish GPU completion. When using [`crate::FrameExecutor`], require
    /// `CompletionStatus::Complete` from [`crate::FrameExecutor::wait`] before
    /// handing the target to presentation.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the existing public frame-encoding signature source compatible"
    )]
    pub fn encode_frame<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        slot: usize,
        copy_from: Option<usize>,
        paint: &PaintContext<'_>,
        background: UiColor,
        scale_milli: u32,
        render_areas: &[DamageRect],
    ) -> core::result::Result<(), FrameError<E::Error>> {
        let started = scarlet_ui_core::debug::frame_log_enabled().then(Instant::now);
        self.exceeded.set(None);
        let render_areas = self.validate_render_areas(render_areas)?;
        let full = PixelBounds {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        let dependency_passes = !(render_areas.len() == 1 && render_areas[0] == full)
            && paint
                .paint_dependencies(scale_milli)
                .iter()
                .any(|dep| dep.reads != scarlet_ui_core::backend::PaintRegion::Empty);
        self.backdrop_pixels = 0;
        self.backdrop_filters = 0;
        self.optical_vertices = 0;
        self.backdrop_fallbacks = 0;
        let target = *self.targets.get(slot).ok_or(Error::InvalidFrame)?;
        if let Some(source_slot) = copy_from {
            self.copy_target(executor, source_slot, slot)?;
        }
        self.advance_frame_serial();
        let retained = paint
            .commands()
            .iter()
            .any(|command| matches!(command, PaintCommand::DrawDisplayList { .. }));
        if paint.commands().iter().any(is_nested) {
            // Canvas payloads keep their existing preparation and import path.
            self.prepare_canvases(executor, &extension_context(paint), scale_milli)?;
        } else {
            self.prepare_canvases(executor, paint, scale_milli)?;
        }
        if self.draw_on_still(
            executor,
            target,
            paint,
            background,
            scale_milli,
            &render_areas,
        )? {
            return Ok(());
        }
        let mut render_areas = render_areas;
        if dependency_passes {
            let repairs = self.plan_repairs(paint, scale_milli, &render_areas);
            if repairs != [(full, full)] {
                return self.draw_repairs(
                    executor,
                    target,
                    None,
                    paint,
                    background,
                    scale_milli,
                    &repairs,
                );
            }
            render_areas = alloc::vec![full];
        }
        let render_bounds = bounding_area(&render_areas).ok_or(Error::InvalidFrame)?;
        let mut lowered = if retained {
            self.lower_retained(executor, paint, scale_milli, render_bounds)?
        } else {
            self.lower(paint, scale_milli, render_bounds)?
        };
        batching::batch_draws(self, &mut lowered)?;
        let lower_us = started.map(|start| start.elapsed().as_micros());
        let result = self.submit(executor, target, background, &render_areas, &lowered);
        if let Some(start) = started {
            eprintln!(
                "[ScrollTiming] lower_us={} encode_us={} retained_draws={} frame_vertex_bytes={} paint_draws={}",
                lower_us.unwrap_or_default(),
                start.elapsed().as_micros(),
                lowered
                    .draws
                    .iter()
                    .filter(|draw| draw.vertex_buffer.is_some())
                    .count(),
                lowered.vertex_bytes.len(),
                lowered
                    .draws
                    .iter()
                    .filter(|draw| !matches!(draw.source, DrawSource::ClearOnly))
                    .count()
            );
        }
        result
    }

    fn logical_areas(
        &self,
        areas: &[PixelBounds],
        scale_milli: u32,
    ) -> Vec<scarlet_ui_core::geometry::Rect> {
        let factor = scale_milli.max(1) as f32 / 1000.;
        areas
            .iter()
            .map(|r| {
                scarlet_ui_core::geometry::Rect::from_xywh(
                    r.x as f32 / factor,
                    r.y as f32 / factor,
                    r.width as f32 / factor,
                    r.height as f32 / factor,
                )
            })
            .collect()
    }

    /// Pairs of an area to repair and the one to draw for it.
    fn plan_repairs(
        &self,
        paint: &PaintContext<'_>,
        scale_milli: u32,
        areas: &[PixelBounds],
    ) -> Vec<(PixelBounds, PixelBounds)> {
        let factor = scale_milli.max(1) as f32 / 1000.;
        let viewport = scarlet_ui_core::geometry::Rect::from_xywh(
            0.,
            0.,
            self.width as f32 / factor,
            self.height as f32 / factor,
        );
        let physical = |r: scarlet_ui_core::geometry::Rect| {
            // Whole pixels must not grow by the rounding of the division.
            let x = libm::floorf(r.left() * factor + 0.01).max(0.) as u32;
            let y = libm::floorf(r.top() * factor + 0.01).max(0.) as u32;
            let right = (libm::ceilf(r.right() * factor - 0.01) as u32).min(self.width);
            let bottom = (libm::ceilf(r.bottom() * factor - 0.01) as u32).min(self.height);
            (right > x && bottom > y).then_some(PixelBounds {
                x,
                y,
                width: right - x,
                height: bottom - y,
            })
        };
        let requested = self.logical_areas(areas, scale_milli);
        let closures = paint
            .reconstruction_regions(&requested, viewport, scale_milli)
            .into_iter()
            .filter_map(physical)
            .collect::<Vec<_>>();
        // Materials around an area show what changed in it, too.
        let areas = paint
            .dependent_damage(&requested, viewport, scale_milli)
            .into_iter()
            .filter_map(physical)
            .collect::<Vec<_>>();
        let requested = self.logical_areas(&areas, scale_milli);
        let local = (requested.iter().zip(&areas))
            .map(|(rect, area)| {
                let region = paint.local_reconstruction_region(*rect, viewport, scale_milli)?;
                Some((*area, bounding_area(&[*area, physical(region)?])?))
            })
            .collect::<Option<Vec<_>>>();
        let pixels = |area: &PixelBounds| u64::from(area.width) * u64::from(area.height);
        // Those are drawn beside the target and then copied.
        let cost = |(area, region): &(PixelBounds, PixelBounds)| {
            pixels(region) + if area == region { 0 } else { pixels(area) / 2 }
        };
        if let Some(local) = local
            && local.iter().map(cost).sum::<u64>() < closures.iter().map(pixels).sum::<u64>()
        {
            return local;
        }
        // Filters cannot sample last frame's foreground in a gap between these.
        closures.into_iter().map(|area| (area, area)).collect()
    }

    /// Draw each area apart from the others, on the pixels of `still` if there
    /// is one.
    #[expect(clippy::too_many_arguments, reason = "The parts of one frame")]
    fn draw_repairs<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        target: TextureId,
        still: Option<TextureId>,
        paint: &PaintContext<'_>,
        background: UiColor,
        scale_milli: u32,
        repairs: &[(PixelBounds, PixelBounds)],
    ) -> core::result::Result<(), FrameError<E::Error>> {
        let factor = scale_milli.max(1) as f32 / 1000.;
        let retained = paint
            .commands()
            .iter()
            .any(|command| matches!(command, PaintCommand::DrawDisplayList { .. }));
        for (repaired, area) in repairs {
            // Each is a picture of its own, as large as the budget is for.
            self.backdrop_pixels = 0;
            self.backdrop_filters = 0;
            self.optical_vertices = 0;
            let mut clipped = PaintContext::new();
            clipped.push_clip(scarlet_ui_core::geometry::Rect::from_xywh(
                area.x as f32 / factor,
                area.y as f32 / factor,
                area.width as f32 / factor,
                area.height as f32 / factor,
            ));
            clipped.append_retained_at(paint, scarlet_ui_core::geometry::Point::ZERO);
            clipped.pop_clip();
            let mut frame = if retained {
                self.lower_retained(executor, &clipped, scale_milli, *area)?
            } else {
                self.lower(&clipped, scale_milli, *area)?
            };
            batching::batch_draws(self, &mut frame)?;
            if repaired == area {
                self.submit_on(executor, target, still, background, &[*area], &frame)?;
            } else {
                // The surroundings are only good enough to be read by the
                // materials in the repaired part. Keep them off the target.
                let scratch = self.repair_target()?;
                self.submit_on(executor, scratch, still, background, &[*area], &frame)?;
                self.copy_texture(executor, scratch, target, *repaired)?;
            }
        }
        Ok(())
    }

    fn copy_target<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        source_slot: usize,
        destination_slot: usize,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        if source_slot == destination_slot {
            return Err(FrameError::Lowering(Error::InvalidFrame));
        }
        let source = *self.targets.get(source_slot).ok_or(Error::InvalidFrame)?;
        let destination = *(self.targets.get(destination_slot)).ok_or(Error::InvalidFrame)?;
        let full = PixelBounds {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        self.copy_texture(executor, source, destination, full)
    }

    /// A picture as large as the targets, to draw the surroundings of a part of
    /// a material on.
    fn repair_target(&mut self) -> Result<TextureId> {
        if let Some(texture) = self.repair_target {
            return Ok(texture);
        }
        let usage =
            TextureUsage::RENDER_ATTACHMENT | TextureUsage::COPY_SRC | TextureUsage::COPY_DST;
        let texture = backdrop::texture(&self.table, self.width, self.height, usage)?;
        self.repair_target = Some(texture);
        Ok(texture)
    }

    fn copy_texture<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        source: TextureId,
        destination: TextureId,
        area: PixelBounds,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        let table = Rc::clone(&self.table);
        let source = table
            .texture_ref(source)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let destination = table
            .texture_ref(destination)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let area = PixelRect::new(area.x, area.y, area.width, area.height)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let mut encoder = CommandEncoder::new(&table);
        encoder
            .copy_texture_to_texture(source, area, destination, area)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let commands = encoder
            .finish()
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        executor.execute(&commands).map_err(FrameError::Execution)
    }

    fn advance_frame_serial(&mut self) {
        core::mem::swap(
            &mut self.mesh_candidates,
            &mut self.previous_mesh_candidates,
        );
        self.mesh_candidates.clear();
        self.frame_serial = self.frame_serial.wrapping_add(1);
        if self.frame_serial == 0 {
            self.frame_serial = 1;
            for texture in &mut self.buffer_textures {
                texture.used_frame = 0;
            }
            for atlas in &mut self.glyph_atlases {
                atlas.used_frame = 0;
            }
        }
    }

    fn validate_render_areas(&self, areas: &[DamageRect]) -> Result<Vec<PixelBounds>> {
        let mut validated = Vec::new();
        validated
            .try_reserve_exact(areas.len())
            .map_err(|_| Error::FrameTooComplex)?;
        for &(x, y, width, height) in areas {
            if width == 0 || height == 0 || x >= self.width || y >= self.height {
                continue;
            }
            let right = x.saturating_add(width).min(self.width);
            let bottom = y.saturating_add(height).min(self.height);
            validated.push(PixelBounds {
                x,
                y,
                width: right - x,
                height: bottom - y,
            });
        }
        if validated.is_empty() {
            Err(Error::InvalidFrame)
        } else {
            Ok(validated)
        }
    }

    fn lower<'frame>(
        &mut self,
        paint: &'frame PaintContext<'_>,
        scale_milli: u32,
        render_area: PixelBounds,
    ) -> Result<LoweredFrame<'frame>> {
        let mut buffer_textures_before = Vec::new();
        buffer_textures_before
            .try_reserve_exact(self.buffer_textures.len())
            .map_err(|_| Error::FrameTooComplex)?;
        buffer_textures_before.extend(self.buffer_textures.iter().cloned());
        self.glyph_atlas_rebuild_required = false;
        let backdrop_budget_before = (
            self.backdrop_pixels,
            self.backdrop_filters,
            self.backdrop_fallbacks,
            self.optical_vertices,
        );
        match self.lower_once(paint, scale_milli, render_area) {
            Err(Error::FrameTooComplex) if self.glyph_atlas_rebuild_required => {
                // Cached atlas pages may contain glyphs from many older frames. Rebuild
                // once before reporting a genuinely over-complex current frame.
                for atlas in &mut self.glyph_atlases {
                    atlas.reset(self.frame_serial);
                }
                for (texture, previous) in self
                    .buffer_textures
                    .iter_mut()
                    .zip(buffer_textures_before.iter().cloned())
                {
                    *texture = previous;
                }
                for texture in self
                    .buffer_textures
                    .iter_mut()
                    .skip(buffer_textures_before.len())
                {
                    // The first lowering pass never submitted this new texture. Keep
                    // the resource reusable, but force the retry to upload its pixels.
                    texture.upload_state = TextureUploadState::Pending;
                    texture.used_frame = 0;
                }
                self.glyph_atlas_rebuild_required = false;
                (
                    self.backdrop_pixels,
                    self.backdrop_filters,
                    self.backdrop_fallbacks,
                    self.optical_vertices,
                ) = backdrop_budget_before;
                self.lower_once(paint, scale_milli, render_area)
            }
            result => result,
        }
    }

    fn lower_once<'frame>(
        &mut self,
        paint: &'frame PaintContext<'_>,
        scale_milli: u32,
        render_area: PixelBounds,
    ) -> Result<LoweredFrame<'frame>> {
        let render_bounds = FloatRect::new(
            render_area.x as f32,
            render_area.y as f32,
            render_area.width as f32,
            render_area.height as f32,
        );
        let mut tessellator =
            Tessellator::new(scale_milli, self.width, self.height, render_bounds)?;
        tessellator.shape_cache = core::mem::take(&mut self.shape_cache);
        tessellator.use_storage(core::mem::take(&mut self.vertex_storage));
        self.transformed_meshes.begin_frame(self.frame_serial);
        let mut draws = Vec::new();
        let mut uploads = Vec::new();
        let mut buffer_mappings: Vec<(u64, TextureId)> = Vec::new();
        self.lower_commands(
            paint,
            scale_milli,
            1.0,
            &mut tessellator,
            &mut draws,
            &mut uploads,
            &mut buffer_mappings,
        )
        .map_err(|error| self.note_vertices(&tessellator, error))?;

        // SGFX requires every render pass to contain at least one draw. Keep a
        // separate placeholder for damage that only clears removed content.
        // Never merge its degenerate triangle into visible geometry: software
        // Vulkan rasterizers can drop the preceding primitives in that draw.
        let geometry = tessellator
            .dummy_draw()
            .map_err(|error| self.note_vertices(&tessellator, error))?;
        push_draw(
            &mut draws,
            &mut tessellator,
            geometry,
            [0.0, 0.0, 0.0, 0.0],
            DrawSource::ClearOnly,
        )?;
        let vertex_bytes = encode_paint_vertices(tessellator.vertices())?;
        self.shape_cache = core::mem::take(&mut tessellator.shape_cache);
        let storage = tessellator.into_storage();
        if storage.capacity() <= MAX_KEPT_VERTICES {
            self.vertex_storage = storage;
        }
        Ok(LoweredFrame {
            vertex_bytes,
            draws,
            uploads,
            transformed_meshes: self.transformed_meshes.take_recorded(),
        })
    }

    fn note_vertices(&self, tessellator: &Tessellator, error: Error) -> Error {
        match tessellator.vertices_needed {
            Some(needed) => self.too_complex("vertices", MAX_FRAME_VERTICES, needed),
            None => error,
        }
    }

    /// Lower a flat recording at the tessellator's current transform.
    #[expect(clippy::too_many_arguments, reason = "The parts of one frame")]
    fn lower_commands<'frame>(
        &mut self,
        paint: &'frame PaintContext<'_>,
        scale_milli: u32,
        inherited_opacity: f32,
        tessellator: &mut Tessellator,
        draws: &mut Vec<Draw>,
        uploads: &mut Vec<TextureUpload<'frame>>,
        buffer_mappings: &mut Vec<(u64, TextureId)>,
    ) -> Result<()> {
        let mut opacity = inherited_opacity;
        let scale = scale_milli.max(1) as f32 / 1000.0;

        for command in paint.commands() {
            match command {
                PaintCommand::DrawDisplayList { .. } => return Err(Error::InvalidFrame),
                PaintCommand::DrawTransformed { transform, list } => {
                    let inner = list.flat_context();
                    let factor = raster_factor(*transform, inner, scale);
                    if let Some(scope) = tessellator.enter_transform(*transform, factor as f32) {
                        // Mesh replay cannot reproduce the snapping in here.
                        let recording = core::mem::take(&mut self.recording_mesh);
                        let scale_milli = scale_milli.max(1).saturating_mul(factor);
                        let mut lowered = self.draw_transformed_mesh(
                            list,
                            scale_milli,
                            opacity,
                            tessellator,
                            draws,
                            uploads,
                            buffer_mappings,
                        );
                        if let Ok(false) = lowered {
                            lowered = self
                                .lower_commands(
                                    inner,
                                    scale_milli,
                                    opacity,
                                    tessellator,
                                    draws,
                                    uploads,
                                    buffer_mappings,
                                )
                                .map(|()| true);
                        }
                        self.recording_mesh = recording;
                        tessellator.leave_transform(scope);
                        lowered?;
                    }
                }
                PaintCommand::FillPath { path, color } => {
                    if let Some(geometry) = tessellator.fill_path(path)? {
                        push_draw(
                            draws,
                            tessellator,
                            geometry,
                            ui_color(*color, opacity)?,
                            DrawSource::Solid,
                        )?;
                    }
                }
                PaintCommand::FillRoundedRect {
                    rect,
                    corner_radius,
                    color,
                } => {
                    if let Some(geometry) = tessellator.fill_rounded_rect(*rect, *corner_radius)? {
                        push_draw(
                            draws,
                            tessellator,
                            geometry,
                            ui_color(*color, opacity)?,
                            DrawSource::Solid,
                        )?;
                    }
                }
                PaintCommand::BackdropFilterRoundedRect {
                    rect,
                    corner_radius,
                    blur_radius,
                    tint,
                    refraction,
                } => {
                    if tessellator.is_transformed() {
                        // Recording keeps blurs outside transforms. Here a
                        // material is only its tint and rim.
                        if let Some(geometry) =
                            tessellator.fill_rounded_rect(*rect, *corner_radius)?
                        {
                            let color = ui_color(*tint, opacity)?;
                            push_draw(draws, tessellator, geometry, color, DrawSource::Solid)?;
                        }
                        if *refraction > 0.0
                            && let Some(geometry) = tessellator.glass_rim(
                                *rect,
                                *corner_radius,
                                opacity * refraction.min(1.0),
                            )?
                        {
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
                        continue;
                    }
                    self.lower_backdrop(
                        tessellator,
                        draws,
                        *rect,
                        *corner_radius,
                        *blur_radius,
                        *tint,
                        *refraction,
                        opacity,
                        scale,
                    )?;
                }
                PaintCommand::FillVerticalGradientRoundedRect {
                    rect,
                    corner_radius,
                    top_color,
                    bottom_color,
                } => {
                    if !rect.size.height.is_finite() || rect.size.height <= 0.0 {
                        continue;
                    }
                    if tessellator.is_transformed() {
                        // Antialiased edges between bands would show as seams.
                        if let Some(geometry) =
                            tessellator.fill_rounded_rect(*rect, *corner_radius)?
                        {
                            tessellator.color_vertically(
                                geometry,
                                *rect,
                                ui_color(*top_color, opacity)?,
                                ui_color(*bottom_color, opacity)?,
                            );
                            push_draw(draws, tessellator, geometry, [1.0; 4], DrawSource::Solid)?;
                        }
                        continue;
                    }
                    tessellator.push_clip(*rect, *corner_radius)?;
                    let band_height = rect.size.height / GRADIENT_BAND_COUNT as f32;
                    for index in 0..GRADIENT_BAND_COUNT {
                        let top = rect.origin.y + band_height * index as f32;
                        let bottom = if index + 1 == GRADIENT_BAND_COUNT {
                            rect.origin.y + rect.size.height
                        } else {
                            rect.origin.y + band_height * (index + 1) as f32
                        };
                        let band = scarlet_ui_core::geometry::Rect::from_xywh(
                            rect.origin.x,
                            top,
                            rect.size.width,
                            (bottom - top).max(0.0),
                        );
                        if let Some(geometry) = tessellator.fill_rounded_rect(band, 0.0)? {
                            let amount = (index as f32 + 0.5) / GRADIENT_BAND_COUNT as f32;
                            push_draw(
                                draws,
                                tessellator,
                                geometry,
                                ui_color(
                                    interpolate_ui_color(*top_color, *bottom_color, amount),
                                    opacity,
                                )?,
                                DrawSource::Solid,
                            )?;
                        }
                    }
                    tessellator.pop_clip();
                }
                PaintCommand::DrawRoundedRectShadow {
                    rect,
                    corner_radius,
                    offset,
                    blur_radius,
                    spread_radius,
                    color,
                } => {
                    if ![
                        rect.origin.x,
                        rect.origin.y,
                        rect.size.width,
                        rect.size.height,
                        *corner_radius,
                        offset.dx,
                        offset.dy,
                        *blur_radius,
                        *spread_radius,
                    ]
                    .iter()
                    .all(|value| value.is_finite())
                    {
                        return Err(Error::InvalidFrame);
                    }
                    let full = ui_color(*color, opacity)?;
                    let shadow = Shadow {
                        rect: scarlet_ui_core::geometry::Rect::from_xywh(
                            rect.origin.x + offset.dx,
                            rect.origin.y + offset.dy,
                            rect.size.width,
                            rect.size.height,
                        ),
                        radius: *corner_radius,
                        blur: *blur_radius,
                        spread: *spread_radius,
                        alpha: full[3],
                    };
                    let color = [full[0], full[1], full[2], 1.];
                    if let Some(draw) =
                        self.cached_shadow_mesh(tessellator, shadow, color, scale_milli)?
                    {
                        draws.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
                        draws.push(draw);
                        continue;
                    }
                    if let Some(geometry) = tessellator.fill_shadow(shadow)? {
                        push_draw(draws, tessellator, geometry, color, DrawSource::Solid)?;
                    }
                }
                PaintCommand::StrokePath {
                    path,
                    stroke_width,
                    color,
                } => {
                    if let Some(geometry) = tessellator.stroke_path(path, *stroke_width)? {
                        push_draw(
                            draws,
                            tessellator,
                            geometry,
                            ui_color(*color, opacity)?,
                            DrawSource::Solid,
                        )?;
                    }
                }
                PaintCommand::StrokeRect {
                    rect,
                    stroke_width,
                    color,
                } => {
                    if let Some(geometry) = tessellator.stroke_rect(*rect, 0.0, *stroke_width)? {
                        push_draw(
                            draws,
                            tessellator,
                            geometry,
                            ui_color(*color, opacity)?,
                            DrawSource::Solid,
                        )?;
                    }
                }
                PaintCommand::StrokeRoundedRect {
                    rect,
                    corner_radius,
                    stroke_width,
                    color,
                } => {
                    if let Some(geometry) =
                        tessellator.stroke_rect(*rect, *corner_radius, *stroke_width)?
                    {
                        push_draw(
                            draws,
                            tessellator,
                            geometry,
                            ui_color(*color, opacity)?,
                            DrawSource::Solid,
                        )?;
                    }
                }
                PaintCommand::DrawText {
                    position,
                    text,
                    color,
                    font_size_px,
                    font_stack,
                } => {
                    if !position.x.is_finite()
                        || !position.y.is_finite()
                        || !font_size_px.is_finite()
                    {
                        return Err(Error::InvalidFrame);
                    }
                    let ascent = match font_stack {
                        Some(stack) => {
                            scarlet_ui_core::graphics::font_metrics_sized_with_font_stack(
                                *font_size_px * scale,
                                stack,
                            )
                        }
                        None => {
                            scarlet_ui_core::graphics::font_metrics_sized(*font_size_px * scale)
                        }
                    }
                    .ascent;
                    let origin_x = scale_text_origin(position.x, scale_milli);
                    let origin_y = scarlet_ui_core::graphics::text_origin_y_physical(
                        position.y,
                        *font_size_px,
                        scale_milli,
                        font_stack.as_deref(),
                    );
                    let color = ui_color(*color, opacity)?;
                    let glyphs = match font_stack {
                        Some(stack) => rasterize_text_cached_with_font_stack(
                            text,
                            *font_size_px,
                            scale_milli,
                            stack,
                        ),
                        None => rasterize_text_cached(text, *font_size_px, scale_milli),
                    };
                    let place = |glyph: &RasterizedGlyph| {
                        FloatRect::new(
                            origin_x.saturating_add(glyph.x) as f32,
                            origin_y.saturating_add(glyph.y) as f32,
                            glyph.width as f32,
                            glyph.height as f32,
                        )
                    };
                    let snap_phase = if self.recording_mesh {
                        [position.x, position.y + ascent / scale]
                    } else {
                        [0., 0.]
                    };
                    let exact = text_runs::exact_origin(origin_x, origin_y);
                    if let Some(origin) = exact
                        && let Some((texture, run)) =
                            self.text_runs
                                .get(&glyphs, &mut self.glyph_atlases, self.frame_serial)
                    {
                        let [x, y] = origin;
                        let bounds = run.bounds;
                        let bounds =
                            FloatRect::new(bounds.x + x, bounds.y + y, bounds.width, bounds.height);
                        if tessellator.takes_quads(core::iter::once(bounds)) {
                            let start = tessellator.vertices().len();
                            tessellator.push_quads(origin, &run.quads, color)?;
                            if let Some(geometry) = tessellator.finish_range(start)? {
                                let source = DrawSource::Glyph(texture);
                                merge_draw(draws, tessellator, geometry, source, snap_phase)?;
                            }
                            continue;
                        }
                    }
                    let visible =
                        || (glyphs.iter()).filter(|glyph| glyph.width != 0 && glyph.height != 0);
                    // Most text is not cut anywhere. Then its glyphs can be drawn
                    // together, without a look at the clips for each of them.
                    let together = tessellator.takes_quads(visible().map(place));
                    let mut run: Option<(TextureId, usize)> = None;
                    // All of it, once it is in one atlas.
                    let mut kept = (together && exact.is_some()).then(Vec::new);
                    for glyph in visible() {
                        let (texture, atlas_bounds, upload_required) =
                            self.glyph_texture(glyph.key, glyph.width, glyph.height)?;
                        if upload_required
                            && !texture_upload_scheduled(uploads, texture, atlas_bounds)
                        {
                            uploads.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
                            uploads.push(TextureUpload {
                                texture,
                                x: atlas_bounds.x,
                                y: atlas_bounds.y,
                                width: glyph.width,
                                height: glyph.height,
                                bytes_per_row: glyph.width,
                                bytes: UploadBytes::Shared(Arc::clone(&glyph.mask)),
                            });
                        }
                        let destination = place(glyph);
                        if together {
                            if let Some((previous, start)) = run
                                && previous != texture
                            {
                                kept = None;
                                if let Some(geometry) = tessellator.finish_range(start)? {
                                    let source = DrawSource::Glyph(previous);
                                    merge_draw(draws, tessellator, geometry, source, snap_phase)?;
                                }
                                run = None;
                            }
                            run.get_or_insert((texture, tessellator.vertices().len()));
                            let [near, _, far, _] = atlas_tex_coords(atlas_bounds);
                            if upload_required {
                                kept = None;
                            }
                            if let Some(kept) = &mut kept {
                                let size = [glyph.width as f32, glyph.height as f32];
                                let rect = FloatRect::new(
                                    glyph.x as f32,
                                    glyph.y as f32,
                                    size[0],
                                    size[1],
                                );
                                kept.push(text_runs::Quad { rect, near, far });
                            }
                            tessellator.push_quad(destination, near, far, color)?;
                            continue;
                        }
                        if let (Some(geometry), smooth) =
                            tessellator.mask_rect(destination, atlas_tex_coords(atlas_bounds))?
                        {
                            push_draw_phase(
                                draws,
                                tessellator,
                                geometry,
                                color,
                                if smooth {
                                    DrawSource::SmoothGlyph(texture)
                                } else {
                                    DrawSource::Glyph(texture)
                                },
                                snap_phase,
                            )?;
                        }
                    }
                    if let Some((texture, start)) = run
                        && let Some(geometry) = tessellator.finish_range(start)?
                    {
                        let source = DrawSource::Glyph(texture);
                        merge_draw(draws, tessellator, geometry, source, snap_phase)?;
                        if let Some(quads) = kept
                            && let Some(atlas) =
                                (self.glyph_atlases.iter()).find(|atlas| atlas.texture == texture)
                        {
                            let frame = self.frame_serial;
                            self.text_runs.insert(&glyphs, atlas, quads, frame);
                        }
                    }
                }
                PaintCommand::DrawIcon {
                    rect,
                    icon,
                    style,
                    color,
                } => {
                    if !rect.origin.x.is_finite()
                        || !rect.origin.y.is_finite()
                        || !rect.size.width.is_finite()
                        || !rect.size.height.is_finite()
                    {
                        return Err(Error::InvalidFrame);
                    }
                    let pixel_size =
                        libm::ceilf(rect.size.width.min(rect.size.height).max(1.0) * scale)
                            .min(u16::MAX as f32) as u16;
                    let raster = rasterize_icon(*icon, pixel_size, *style);
                    let (texture, atlas_bounds, upload_required) =
                        self.icon_texture(raster.key, raster.width, raster.height)?;
                    if upload_required && !texture_upload_scheduled(uploads, texture, atlas_bounds)
                    {
                        uploads.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
                        uploads.push(TextureUpload {
                            texture,
                            x: atlas_bounds.x,
                            y: atlas_bounds.y,
                            width: raster.width,
                            height: raster.height,
                            bytes_per_row: raster.width,
                            bytes: UploadBytes::Shared(raster.mask),
                        });
                    }
                    let destination = FloatRect::new(
                        truncated_scaled(rect.origin.x, scale),
                        truncated_scaled(rect.origin.y, scale),
                        raster.width as f32,
                        raster.height as f32,
                    );
                    if let (Some(geometry), smooth) =
                        tessellator.mask_rect(destination, atlas_tex_coords(atlas_bounds))?
                    {
                        push_draw_phase(
                            draws,
                            tessellator,
                            geometry,
                            ui_color(*color, opacity)?,
                            if smooth {
                                DrawSource::SmoothGlyph(texture)
                            } else if self.recording_mesh {
                                DrawSource::IconGlyph(texture)
                            } else {
                                DrawSource::Glyph(texture)
                            },
                            if self.recording_mesh {
                                [
                                    physical_phase(rect.origin.x, scale),
                                    physical_phase(rect.origin.y, scale),
                                ]
                            } else {
                                [0., 0.]
                            },
                        )?;
                    }
                }
                PaintCommand::DrawBuffer { dst, buffer_idx } => {
                    let Some(buffer) = paint.buffer(BufferHandle(*buffer_idx)) else {
                        continue;
                    };
                    if let Some((geometry, texture, upload)) = self.lower_buffer(
                        tessellator,
                        buffer_mappings,
                        buffer,
                        FloatRect::new(0.0, 0.0, buffer.width() as f32, buffer.height() as f32),
                        FloatRect::new(
                            truncated_scaled(dst.origin.x, scale),
                            truncated_scaled(dst.origin.y, scale),
                            buffer.width() as f32,
                            buffer.height() as f32,
                        ),
                    )? {
                        self.retain_buffer_source(texture, paint, *buffer_idx);
                        uploads.extend(upload);
                        push_draw_phase(
                            draws,
                            tessellator,
                            geometry,
                            [1.0, 1.0, 1.0, opacity],
                            DrawSource::Texture(texture),
                            if self.recording_mesh {
                                [
                                    physical_phase(dst.origin.x, scale),
                                    physical_phase(dst.origin.y, scale),
                                ]
                            } else {
                                [0., 0.]
                            },
                        )?;
                    }
                }
                PaintCommand::DrawBufferRect {
                    dst,
                    src,
                    buffer_idx,
                    opacity: command_opacity,
                } => {
                    let Some(buffer) = paint.buffer(BufferHandle(*buffer_idx)) else {
                        continue;
                    };
                    let scaled_source =
                        FloatRect::from_logical(*src, buffer.scale_milli() as f32 / 1000.0);
                    let source = FloatRect::new(
                        truncated(scaled_source.x),
                        truncated(scaled_source.y),
                        truncated(scaled_source.width),
                        truncated(scaled_source.height),
                    );
                    let destination = FloatRect::new(
                        truncated_scaled(dst.origin.x, scale),
                        truncated_scaled(dst.origin.y, scale),
                        truncated_scaled(dst.size.width, scale),
                        truncated_scaled(dst.size.height, scale),
                    );
                    if let Some((geometry, texture, upload)) = self.lower_buffer(
                        tessellator,
                        buffer_mappings,
                        buffer,
                        source,
                        destination,
                    )? {
                        self.retain_buffer_source(texture, paint, *buffer_idx);
                        uploads.extend(upload);
                        let combined_opacity = finite_unit(*command_opacity)? * opacity;
                        push_draw_phase(
                            draws,
                            tessellator,
                            geometry,
                            [1.0, 1.0, 1.0, combined_opacity],
                            DrawSource::Texture(texture),
                            if self.recording_mesh {
                                [
                                    physical_phase(dst.origin.x, scale),
                                    physical_phase(dst.origin.y, scale),
                                ]
                            } else {
                                [0., 0.]
                            },
                        )?;
                    }
                }
                PaintCommand::PushClip {
                    rect,
                    corner_radius,
                } => tessellator.push_clip(*rect, *corner_radius)?,
                PaintCommand::PopClip => tessellator.pop_clip(),
                PaintCommand::SetOpacity {
                    opacity: next_opacity,
                } => {
                    opacity = inherited_opacity * finite_unit(*next_opacity)?;
                }
                PaintCommand::Extension { rect, payload, .. } => {
                    if let Some(image) = payload
                        .as_ref()
                        .as_any()
                        .downcast_ref::<crate::scaled_buffer::ScaledBufferPaint>()
                    {
                        let buffer = &image.buffer;
                        if let Some((geometry, texture, upload)) = self.lower_buffer(
                            tessellator,
                            buffer_mappings,
                            buffer,
                            FloatRect::new(0.0, 0.0, buffer.width() as f32, buffer.height() as f32),
                            FloatRect::new(
                                truncated_scaled(rect.origin.x, scale),
                                truncated_scaled(rect.origin.y, scale),
                                truncated_scaled(rect.size.width, scale),
                                truncated_scaled(rect.size.height, scale),
                            ),
                        )? {
                            uploads.extend(upload);
                            push_draw(
                                draws,
                                tessellator,
                                geometry,
                                [1.0, 1.0, 1.0, opacity],
                                if tessellator.is_transformed() {
                                    DrawSource::Texture(texture)
                                } else {
                                    DrawSource::PixelTexture(texture)
                                },
                            )?;
                        }
                        continue;
                    }
                    if let Some(surface) = payload
                        .as_ref()
                        .as_any()
                        .downcast_ref::<ExternalGpuSurfacePaint>()
                    {
                        if surface.texture.external_source().is_none() {
                            return Err(Error::InvalidFrame);
                        }
                        // The view has painted its placeholder below.
                        if !self.can_sample(&surface.texture) {
                            continue;
                        }
                        let texture_index = self.canvas_texture(&surface.texture)?;
                        let texture = &self.canvas_textures[texture_index];
                        let destination = FloatRect::new(
                            truncated_scaled(rect.origin.x, scale),
                            truncated_scaled(rect.origin.y, scale),
                            truncated_scaled(rect.size.width, scale),
                            truncated_scaled(rect.size.height, scale),
                        );
                        if let Some(geometry) =
                            tessellator.image_rect(destination, CANVAS_TARGET_TEX_COORDS)?
                        {
                            push_draw(
                                draws,
                                tessellator,
                                geometry,
                                [1.0, 1.0, 1.0, opacity],
                                DrawSource::Texture(texture.texture),
                            )?;
                        }
                        continue;
                    }
                    let Some(canvas) = payload.as_ref().as_any().downcast_ref::<SgfxCanvasPaint>()
                    else {
                        continue;
                    };
                    // Prepared without knowledge of any transform.
                    let canvas_scale = tessellator.frame_scale();
                    let canvas_width = rasterized_canvas_extent(
                        rect.size.width,
                        canvas_scale,
                        canvas.frame.raster_scale,
                    )?;
                    let canvas_height = rasterized_canvas_extent(
                        rect.size.height,
                        canvas_scale,
                        canvas.frame.raster_scale,
                    )?;
                    let Some(texture) = self.canvas_targets.iter().find(|target| {
                        target.handle_id == canvas.handle.id()
                            && target.width == canvas_width
                            && target.height == canvas_height
                            && target.depth.is_some() == canvas.frame.depth_test
                            && target.initialized
                    }) else {
                        continue;
                    };
                    let destination = FloatRect::new(
                        truncated_scaled(rect.origin.x, scale),
                        truncated_scaled(rect.origin.y, scale),
                        truncated_scaled(rect.size.width, scale),
                        truncated_scaled(rect.size.height, scale),
                    );
                    let u = texture.width as f32 / texture.capacity_width as f32;
                    let v = texture.height as f32 / texture.capacity_height as f32;
                    if let Some(geometry) =
                        tessellator.image_rect(destination, [[0., 0.], [u, 0.], [u, v], [0., v]])?
                    {
                        push_draw(
                            draws,
                            tessellator,
                            geometry,
                            [1.0, 1.0, 1.0, opacity],
                            DrawSource::Texture(texture.texture),
                        )?;
                    }
                }
            }
        }

        Ok(())
    }

    fn prepare_canvases<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        paint: &PaintContext<'_>,
        scale_milli: u32,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        let scale = scale_milli.max(1) as f32 / 1000.0;
        for target in &mut self.canvas_targets {
            target.used_in_frame = false;
        }
        for mesh in &mut self.canvas_meshes {
            mesh.used_in_frame = false;
        }
        // Reserve the whole paint before allocating anything. A later canvas
        // can use a new snapshot of a cached handle whose old Weak has expired.
        // Exact sizes are protected too: an earlier resize must not steal a
        // target that a later command will still sample at its original size.
        for command in paint.commands() {
            let PaintCommand::Extension { rect, payload, .. } = command else {
                continue;
            };
            let Some(canvas) = payload.as_ref().as_any().downcast_ref::<SgfxCanvasPaint>() else {
                continue;
            };
            let width =
                rasterized_canvas_extent(rect.size.width, scale, canvas.frame.raster_scale)?;
            let height =
                rasterized_canvas_extent(rect.size.height, scale, canvas.frame.raster_scale)?;
            for target in &mut self.canvas_targets {
                if target.handle_id == canvas.handle.id()
                    && target.depth.is_some() == canvas.frame.depth_test
                {
                    target.source = Arc::downgrade(&canvas.frame);
                    target.used_in_frame |= target.width == width && target.height == height;
                }
            }
            for mesh in &mut self.canvas_meshes {
                mesh.used_in_frame |= canvas
                    .frame
                    .draws
                    .iter()
                    .any(|draw| draw.mesh.handle.id() == mesh.handle_id);
            }
        }
        for command in paint.commands() {
            let PaintCommand::Extension { rect, payload, .. } = command else {
                continue;
            };
            let Some(canvas) = payload.as_ref().as_any().downcast_ref::<SgfxCanvasPaint>() else {
                continue;
            };
            let width =
                rasterized_canvas_extent(rect.size.width, scale, canvas.frame.raster_scale)?;
            let height =
                rasterized_canvas_extent(rect.size.height, scale, canvas.frame.raster_scale)?;
            let target_index =
                self.canvas_target(canvas.handle.id(), width, height, canvas.frame.depth_test)?;
            self.canvas_targets[target_index].used_in_frame = true;
            // Refresh even on the unchanged path, without retaining CPU draws.
            self.canvas_targets[target_index].source = Arc::downgrade(&canvas.frame);
            let unchanged = {
                let target = &self.canvas_targets[target_index];
                target.initialized && target.revision == canvas.frame.revision
            };
            if unchanged {
                continue;
            }
            self.render_canvas(executor, target_index, &canvas.frame)?;
            let target = &mut self.canvas_targets[target_index];
            target.revision = canvas.frame.revision;
            target.initialized = true;
        }
        Ok(())
    }

    fn canvas_target(
        &mut self,
        handle_id: u64,
        width: u32,
        height: u32,
        depth_test: bool,
    ) -> Result<usize> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidFrame);
        }
        let matches_handle = |target: &CanvasTarget| {
            target.handle_id == handle_id && target.depth.is_some() == depth_test
        };
        // A handle may appear at multiple sizes in one paint list. Preserve
        // targets already used by this frame, but recycle prior-frame sizes.
        let existing = self
            .canvas_targets
            .iter()
            .position(|target| {
                matches_handle(target) && target.width == width && target.height == height
            })
            .or_else(|| {
                self.canvas_targets
                    .iter()
                    .position(|target| matches_handle(target) && !target.used_in_frame)
            })
            .or_else(|| {
                self.canvas_targets
                    .iter()
                    .enumerate()
                    .filter(|(_, target)| {
                        !target.used_in_frame
                            && target.source.strong_count() == 0
                            && target.depth.is_some() == depth_test
                    })
                    // Prefer an allocation that already fits before growing.
                    .min_by_key(|(_, target)| {
                        width > target.capacity_width || height > target.capacity_height
                    })
                    .map(|(index, _)| index)
            });
        if let Some(index) = existing {
            let target = &mut self.canvas_targets[index];
            if width <= target.capacity_width && height <= target.capacity_height {
                if target.handle_id != handle_id || target.width != width || target.height != height
                {
                    target.handle_id = handle_id;
                    target.width = width;
                    target.height = height;
                    target.source = Weak::new();
                    target.revision = 0;
                    target.initialized = false;
                }
                return Ok(index);
            }
        }
        validate_depth_support(depth_test, self.supports_depth)?;
        if existing.is_none() && self.canvas_targets.len() >= MAX_CANVASES {
            return Err(self.too_complex("canvases", MAX_CANVASES, MAX_CANVASES + 1));
        }
        // Keep one cache entry per concurrent canvas size. Capacity growth bounds
        // immutable texture definitions during arbitrarily many resize steps.
        let old_capacity = existing
            .map(|i| {
                (
                    self.canvas_targets[i].capacity_width,
                    self.canvas_targets[i].capacity_height,
                )
            })
            .unwrap_or((0, 0));
        // Bound speculative capacity by the presentation extent. Otherwise
        // a 2196x1358 canvas allocates and clears 4096x2048 color and depth
        // attachments each frame. Preserve the high-water capacity on both
        // axes when recycling oversampled targets, so alternating wide/tall
        // requests cannot keep shrinking and reallocating the other axis.
        let capacity_width = width
            .max(old_capacity.0)
            .checked_next_power_of_two()
            .ok_or(Error::InvalidFrame)?
            .min(self.width.max(width).max(old_capacity.0));
        let capacity_height = height
            .max(old_capacity.1)
            .checked_next_power_of_two()
            .ok_or(Error::InvalidFrame)?
            .min(self.height.max(height).max(old_capacity.1));
        let extent =
            Extent2D::new(capacity_width, capacity_height).map_err(|_| Error::InvalidFrame)?;
        let texture = self
            .table
            .define_texture(
                TextureDesc::new(
                    TextureFormat::Bgra8Unorm,
                    extent,
                    TextureUsage::RENDER_ATTACHMENT | TextureUsage::SAMPLED,
                )
                .map_err(|_| Error::sgfx(Stage::DefineResources))?,
            )
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();
        let depth = if depth_test {
            Some(
                self.table
                    .define_texture(
                        TextureDesc::new(
                            TextureFormat::Depth32Float,
                            extent,
                            TextureUsage::RENDER_ATTACHMENT,
                        )
                        .map_err(|_| Error::sgfx(Stage::DefineResources))?,
                    )
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?
                    .id(),
            )
        } else {
            None
        };
        let target = CanvasTarget {
            source: Weak::new(),
            handle_id,
            texture,
            depth,
            width,
            height,
            capacity_width,
            capacity_height,
            used_in_frame: false,
            revision: 0,
            initialized: false,
            incomplete: false,
        };
        if let Some(index) = existing {
            self.canvas_targets[index] = target;
            Ok(index)
        } else {
            self.canvas_targets.push(target);
            Ok(self.canvas_targets.len() - 1)
        }
    }

    fn canvas_mesh(&mut self, mesh: &Arc<SgfxMesh>) -> Result<usize> {
        let existing = self
            .canvas_meshes
            .iter()
            .position(|cached| cached.handle_id == mesh.handle.id())
            .or_else(|| {
                self.canvas_meshes
                    .iter()
                    .enumerate()
                    .filter(|(_, cached)| {
                        !cached.used_in_frame && cached.source.strong_count() == 0
                    })
                    .min_by_key(|(_, cached)| {
                        mesh.vertices.len() > cached.capacity_vertices as usize
                    })
                    .map(|(index, _)| index)
            });
        if let Some(index) = existing {
            let cached = &self.canvas_meshes[index];
            // A weak reference preserves allocation identity without retaining
            // CPU vertices. The immutable snapshot was validated on first use.
            if cached.handle_id == mesh.handle.id()
                && cached.revision == mesh.revision
                && core::ptr::eq(cached.source.as_ptr(), Arc::as_ptr(mesh))
            {
                self.canvas_meshes[index].used_in_frame = true;
                return Ok(index);
            }
        }
        if mesh.vertices.is_empty() || !mesh.vertices.len().is_multiple_of(3) {
            return Err(Error::FrameTooComplex);
        }
        if !mesh.vertices.iter().all(|vertex| {
            vertex.position.iter().all(|value| value.is_finite())
                && vertex.color.iter().all(|value| value.is_finite())
                && vertex.tex_coord.iter().all(|value| value.is_finite())
        }) {
            return Err(Error::InvalidFrame);
        }
        let vertex_count =
            u32::try_from(mesh.vertices.len()).map_err(|_| Error::FrameTooComplex)?;
        if let Some(index) = existing {
            let action = canvas_mesh_cache_action(
                self.canvas_meshes[index].revision,
                self.canvas_meshes[index].capacity_vertices,
                mesh.revision,
                vertex_count,
            )?;
            // Revisions are local to a handle. Equal revisions of a recycled
            // slot still require uploading the replacement's vertices.
            let action = if self.canvas_meshes[index].handle_id != mesh.handle.id() {
                if vertex_count <= self.canvas_meshes[index].capacity_vertices {
                    CanvasMeshCacheAction::Upload
                } else {
                    CanvasMeshCacheAction::Reallocate(
                        vertex_count
                            .checked_next_power_of_two()
                            .ok_or(Error::FrameTooComplex)?,
                    )
                }
            } else {
                action
            };
            if action == CanvasMeshCacheAction::Reuse {
                self.canvas_meshes[index].source = Arc::downgrade(mesh);
                self.canvas_meshes[index].used_in_frame = true;
                return Ok(index);
            }
            if let CanvasMeshCacheAction::Reallocate(capacity_vertices) = action {
                let byte_size = u64::from(capacity_vertices)
                    .checked_mul(u64::from(CANVAS_VERTEX_STRIDE))
                    .ok_or(Error::FrameTooComplex)?;
                self.canvas_meshes[index].buffer = self
                    .table
                    .define_buffer(
                        BufferDesc::new(byte_size, BufferUsage::VERTEX | BufferUsage::COPY_DST)
                            .map_err(|_| Error::sgfx(Stage::DefineResources))?,
                    )
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?
                    .id();
                self.canvas_meshes[index].capacity_vertices = capacity_vertices;
            }
            self.canvas_meshes[index].source = Arc::downgrade(mesh);
            self.canvas_meshes[index].handle_id = mesh.handle.id();
            self.canvas_meshes[index].revision = mesh.revision;
            self.canvas_meshes[index].vertex_count = vertex_count;
            self.canvas_meshes[index].uploaded = false;
            self.canvas_meshes[index].used_in_frame = true;
            return Ok(index);
        }
        if self.canvas_meshes.len() >= MAX_CANVAS_MESHES {
            return Err(self.too_complex(
                "canvas meshes",
                MAX_CANVAS_MESHES,
                MAX_CANVAS_MESHES + 1,
            ));
        }
        let capacity_vertices = vertex_count;
        let byte_size = u64::from(capacity_vertices)
            .checked_mul(u64::from(CANVAS_VERTEX_STRIDE))
            .ok_or(Error::FrameTooComplex)?;
        let buffer = self
            .table
            .define_buffer(
                BufferDesc::new(byte_size, BufferUsage::VERTEX | BufferUsage::COPY_DST)
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?,
            )
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();
        self.canvas_meshes.push(CanvasMesh {
            source: Arc::downgrade(mesh),
            handle_id: mesh.handle.id(),
            revision: mesh.revision,
            buffer,
            vertex_count,
            capacity_vertices,
            uploaded: false,
            used_in_frame: true,
        });
        Ok(self.canvas_meshes.len() - 1)
    }

    /// Whether a texture has pixels to draw. Those of an external one are there
    /// once the platform has bound its image, which not every platform can do.
    ///
    /// An external texture that is not bound must not get a cache entry from
    /// drawing. A platform without imports retires none, so a video would fill
    /// the cache.
    fn can_sample(&self, texture: &SgfxTexture) -> bool {
        texture.external_source().is_none()
            || self
                .canvas_textures
                .iter()
                .any(|cached| cached.handle_id == texture.handle.id() && cached.external_bound)
    }

    fn canvas_texture(&mut self, texture: &Arc<SgfxTexture>) -> Result<usize> {
        if texture.width == 0 || texture.height == 0 {
            return Err(Error::InvalidFrame);
        }
        let (format, external_bound) = if let Some(pixels) = texture.rgba8_pixels() {
            let expected_len = usize::try_from(texture.width)
                .ok()
                .and_then(|width| {
                    usize::try_from(texture.height)
                        .ok()
                        .and_then(|height| width.checked_mul(height))
                })
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or(Error::FrameTooComplex)?;
            if pixels.len() != expected_len {
                return Err(Error::InvalidFrame);
            }
            (TextureFormat::Rgba8Unorm, true)
        } else {
            (
                if texture.is_nv12() {
                    TextureFormat::Nv12
                } else {
                    TextureFormat::Bgra8Unorm
                },
                false,
            )
        };
        if let Some(index) = self
            .canvas_textures
            .iter()
            .position(|cached| cached.handle_id == texture.handle.id())
        {
            let cached = &mut self.canvas_textures[index];
            let cached_format = if cached.source.rgba8_pixels().is_some() {
                TextureFormat::Rgba8Unorm
            } else if cached.source.is_nv12() {
                TextureFormat::Nv12
            } else {
                TextureFormat::Bgra8Unorm
            };
            if cached.source.width != texture.width
                || cached.source.height != texture.height
                || cached_format != format
            {
                return Err(Error::InvalidFrame);
            }
            if cached.revision == texture.revision {
                return Ok(index);
            }
            if texture.rgba8_pixels().is_none() {
                return Err(Error::InvalidFrame);
            }
            cached.revision = texture.revision;
            cached.source = Arc::clone(texture);
            cached.uploaded = false;
            return Ok(index);
        }
        if self.canvas_textures.len() >= MAX_CANVAS_TEXTURES {
            return Err(Error::InvalidFrame);
        }
        let reusable = self
            .free_external_textures
            .iter()
            .position(|&(_, f, w, h)| {
                !external_bound && f == format && w == texture.width && h == texture.height
            });
        let texture_id = if let Some(index) = reusable {
            self.free_external_textures.swap_remove(index).0
        } else {
            define_sampled_texture(&self.table, format, texture.width, texture.height)?
        };
        self.canvas_textures.push(CanvasTexture {
            handle_id: texture.handle.id(),
            revision: texture.revision,
            texture: texture_id,
            source: Arc::clone(texture),
            uploaded: false,
            external_bound,
        });
        Ok(self.canvas_textures.len() - 1)
    }

    fn render_canvas<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        target_index: usize,
        frame: &SgfxCanvasFrame,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        if frame.draws.len() > MAX_CANVAS_DRAWS {
            return Err(self
                .too_complex("draws in a canvas", MAX_CANVAS_DRAWS, frame.draws.len())
                .into());
        }
        if canvas_frame_has_revision_conflict(frame) {
            return Err(FrameError::Lowering(Error::InvalidFrame));
        }
        if frame.depth_test {
            self.ensure_canvas_depth_pipelines()?;
        }
        let mut draws = Vec::new();
        let mut mesh_indices = Vec::new();
        let mut texture_indices = Vec::new();
        draws
            .try_reserve_exact(frame.draws.len())
            .map_err(|_| Error::FrameTooComplex)?;
        mesh_indices
            .try_reserve_exact(frame.draws.len())
            .map_err(|_| Error::FrameTooComplex)?;
        texture_indices
            .try_reserve_exact(frame.draws.len())
            .map_err(|_| Error::FrameTooComplex)?;
        for draw in &frame.draws {
            if let Some(texture) = &draw.texture
                && !self.can_sample(texture)
            {
                continue;
            }
            draws.push(draw);
            mesh_indices.push(self.canvas_mesh(&draw.mesh)?);
            texture_indices.push(
                draw.texture
                    .as_ref()
                    .map(|texture| self.canvas_texture(texture))
                    .transpose()?,
            );
        }
        // From here on only `draws` counts, also for where the last pass ends.
        self.canvas_targets
            .get_mut(target_index)
            .ok_or(Error::InvalidFrame)?
            .incomplete = draws.len() < frame.draws.len();

        let table = Rc::clone(&self.table);
        let target_state = self
            .canvas_targets
            .get(target_index)
            .ok_or(Error::InvalidFrame)?;
        let target = table
            .texture_ref(target_state.texture)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        // Clear the entire attachment, including padding. Partial depth clears
        // are unsupported by WGPU; the viewport/scissor below bound the draws.
        let area = PixelRect::new(
            0,
            0,
            target_state.capacity_width,
            target_state.capacity_height,
        )
        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let viewport = Viewport::new(
            0.,
            0.,
            target_state.width as f32,
            target_state.height as f32,
            0.,
            1.,
        )
        .map_err(|_| Error::InvalidFrame)?;
        let scissor = PixelRect::new(0, 0, target_state.width, target_state.height)
            .map_err(|_| Error::InvalidFrame)?;
        let color_pipeline_id = if frame.depth_test {
            self.canvas_depth_pipeline.ok_or(Error::InvalidFrame)?
        } else {
            self.canvas_pipeline
        };
        let texture_pipeline_id = if frame.depth_test {
            self.canvas_depth_texture_pipeline
                .ok_or(Error::InvalidFrame)?
        } else {
            self.canvas_texture_pipeline
        };
        let color_pipeline = table
            .render_pipeline_ref(color_pipeline_id)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let texture_pipeline = table
            .render_pipeline_ref(texture_pipeline_id)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let depth = target_state
            .depth
            .map(|depth| table.texture_ref(depth))
            .transpose()
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let sampler = table
            .sampler_ref(self.sampler)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let mut uploads: Vec<(usize, Vec<u8>)> = Vec::new();
        for (draw, mesh_index) in draws.iter().zip(mesh_indices.iter().copied()) {
            let cached = &self.canvas_meshes[mesh_index];
            if cached.uploaded || uploads.iter().any(|(index, _)| *index == mesh_index) {
                continue;
            }
            let bytes = encode_canvas_vertices(&draw.mesh)?;
            uploads.push((mesh_index, bytes));
        }
        let mut texture_uploads = Vec::new();
        for texture_index in texture_indices.iter().flatten().copied() {
            let cached = &self.canvas_textures[texture_index];
            if cached.source.external_source().is_some() {
                continue;
            }
            if cached.uploaded || texture_uploads.contains(&texture_index) {
                continue;
            }
            texture_uploads.push(texture_index);
        }
        let clear = ir_color(ui_color(frame.clear_color, 1.0)?)?;
        if draws.is_empty() {
            let mut encoder = CommandEncoder::new(&table);
            let dummy_vertices = canvas_dummy_vertices();
            let dummy_bytes = encode_canvas_vertex_slice(&dummy_vertices)?;
            let dummy = table
                .buffer_ref(self.canvas_dummy_buffer)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            encoder
                .write_buffer(dummy, 0, &dummy_bytes)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            let descriptor =
                RenderPassDesc::new(&table, target, area, LoadOp::Clear(clear), StoreOp::Store)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            let descriptor = if let Some(depth) = depth {
                descriptor
                    .with_depth_attachment(
                        &table,
                        depth,
                        DepthLoadOp::Clear(1.0),
                        StoreOp::DontCare,
                    )
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?
            } else {
                descriptor
            };
            let mut pass = encoder
                .begin_render_pass(descriptor)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.set_viewport(viewport)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.set_scissor(Some(scissor))
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.set_pipeline(color_pipeline)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.set_vertex_buffer(dummy, 0)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.set_uniforms(DrawUniforms::new(
                Transform::identity(),
                Color::rgba(0.0, 0.0, 0.0, 0.0).map_err(|_| Error::InvalidFrame)?,
            ))
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.draw(3, 0)
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            pass.end().map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            let commands = encoder
                .finish()
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            executor.execute(&commands).map_err(FrameError::Execution)?;
        } else {
            let mut draw_index = 0usize;
            let mut first_submission = true;
            while draw_index < draws.len() {
                let mut encoder = CommandEncoder::new(&table);
                let prefix_commands = if first_submission {
                    uploads.len().saturating_add(texture_uploads.len())
                } else {
                    0
                };
                if first_submission {
                    for (mesh_index, bytes) in &uploads {
                        let cached = &self.canvas_meshes[*mesh_index];
                        let buffer = table
                            .buffer_ref(cached.buffer)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        encoder
                            .write_buffer(buffer, 0, bytes)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    }
                    for texture_index in &texture_uploads {
                        let cached = &self.canvas_textures[*texture_index];
                        let texture = table
                            .texture_ref(cached.texture)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        let destination =
                            PixelRect::new(0, 0, cached.source.width, cached.source.height)
                                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        let bytes_per_row = cached
                            .source
                            .width
                            .checked_mul(4)
                            .ok_or(Error::FrameTooComplex)?;
                        let pixels = cached
                            .source
                            .rgba8_pixels()
                            .ok_or(Error::ExternalTextureUnbound)?;
                        let write = TextureWrite::new(destination, bytes_per_row, pixels)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        encoder
                            .write_texture(texture, write)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    }
                }
                let load = if first_submission {
                    LoadOp::Clear(clear)
                } else {
                    LoadOp::Load
                };
                let depth_store =
                    if canvas_pass_reaches_frame_end(&mesh_indices, draw_index, prefix_commands) {
                        StoreOp::DontCare
                    } else {
                        StoreOp::Store
                    };
                let descriptor = RenderPassDesc::new(&table, target, area, load, StoreOp::Store)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                let descriptor = if let Some(depth) = depth {
                    let depth_load = if first_submission {
                        DepthLoadOp::Clear(1.0)
                    } else {
                        DepthLoadOp::Load
                    };
                    descriptor
                        .with_depth_attachment(&table, depth, depth_load, depth_store)
                        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?
                } else {
                    descriptor
                };
                let mut pass = encoder
                    .begin_render_pass(descriptor)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                pass.set_viewport(viewport)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                pass.set_scissor(Some(scissor))
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                let mut command_count = prefix_commands.saturating_add(CANVAS_PASS_COMMANDS);

                while draw_index < draws.len() {
                    let draw = draws[draw_index];
                    let mesh_index = mesh_indices[draw_index];
                    let texture_index = texture_indices[draw_index];
                    let cached = &self.canvas_meshes[mesh_index];
                    if command_count.saturating_add(MAX_CANVAS_DRAW_COMMANDS) > MAX_COMMANDS {
                        break;
                    }

                    let buffer = table
                        .buffer_ref(cached.buffer)
                        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    let transform = Transform::from_columns(canvas_transform(
                        draw.transform,
                        frame.reference_aspect,
                        target_state.width,
                        target_state.height,
                    )?)
                    .map_err(|_| Error::InvalidFrame)?;
                    let tint = ir_color(ui_color(draw.tint, 1.0)?)?;
                    if let Some(texture_index) = texture_index {
                        let texture = table
                            .texture_ref(self.canvas_textures[texture_index].texture)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        pass.set_pipeline(texture_pipeline)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        pass.set_texture(texture)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        pass.set_sampler(sampler)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    } else {
                        pass.set_pipeline(color_pipeline)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    }
                    pass.set_vertex_buffer(buffer, 0)
                        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    pass.set_uniforms(DrawUniforms::new(transform, tint))
                        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                    pass.draw(cached.vertex_count, 0)
                        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;

                    command_count = command_count.saturating_add(MAX_CANVAS_DRAW_COMMANDS);
                    draw_index += 1;
                }
                if command_count == prefix_commands.saturating_add(CANVAS_PASS_COMMANDS) {
                    return Err(Error::FrameTooComplex.into());
                }
                pass.end().map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                let commands = encoder
                    .finish()
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                executor.execute(&commands).map_err(FrameError::Execution)?;
                first_submission = false;
            }
        }
        for (mesh_index, _) in &uploads {
            self.canvas_meshes[*mesh_index].uploaded = true;
        }
        for texture_index in texture_uploads {
            self.canvas_textures[texture_index].uploaded = true;
        }
        Ok(())
    }

    fn ensure_canvas_depth_pipelines(&mut self) -> Result<()> {
        validate_depth_support(true, self.supports_depth)?;
        if self.canvas_depth_pipeline.is_none() {
            self.canvas_depth_pipeline = Some(define_canvas_pipeline(&self.table, true)?.id());
        }
        if self.canvas_depth_texture_pipeline.is_none() {
            self.canvas_depth_texture_pipeline =
                Some(define_canvas_texture_pipeline(&self.table, true)?.id());
        }
        Ok(())
    }

    fn lower_buffer<'frame>(
        &mut self,
        tessellator: &mut Tessellator,
        mappings: &mut Vec<(u64, TextureId)>,
        buffer: &'frame Buffer,
        source: FloatRect,
        destination: FloatRect,
    ) -> Result<Option<(GeometryRange, TextureId, Vec<TextureUpload<'frame>>)>> {
        if buffer.width() == 0 || buffer.height() == 0 || source.is_empty() {
            return Ok(None);
        }
        let source_left = source.x.max(0.0).min(buffer.width() as f32);
        let source_top = source.y.max(0.0).min(buffer.height() as f32);
        let source_right = source.right().max(0.0).min(buffer.width() as f32);
        let source_bottom = source.bottom().max(0.0).min(buffer.height() as f32);
        if source_right <= source_left || source_bottom <= source_top {
            return Ok(None);
        }
        let scale_x = destination.width / source.width;
        let scale_y = destination.height / source.height;
        let clipped_destination = FloatRect::new(
            destination.x + (source_left - source.x) * scale_x,
            destination.y + (source_top - source.y) * scale_y,
            (source_right - source_left) * scale_x,
            (source_bottom - source_top) * scale_y,
        );
        // Determine allocation dimensions without consuming a slot for a
        // completely clipped image. The same slot remains available below.
        let (capacity_width, capacity_height) = match self.buffer_texture_slot(buffer) {
            Some(index) => {
                let texture = &self.buffer_textures[index];
                (texture.capacity_width, texture.capacity_height)
            }
            None => buffer_texture_capacity(buffer.width(), buffer.height())?,
        };
        let inverse_width = 1.0 / capacity_width as f32;
        let inverse_height = 1.0 / capacity_height as f32;
        let tex_coords = [
            [source_left * inverse_width, source_top * inverse_height],
            [source_right * inverse_width, source_top * inverse_height],
            [source_right * inverse_width, source_bottom * inverse_height],
            [source_left * inverse_width, source_bottom * inverse_height],
        ];
        let Some(geometry) = tessellator.image_rect(clipped_destination, tex_coords)? else {
            return Ok(None);
        };

        let buffer_identity = buffer.identity();
        if let Some((_, texture)) = mappings
            .iter()
            .find(|(mapped_identity, _)| *mapped_identity == buffer_identity)
        {
            return Ok(Some((geometry, *texture, Vec::new())));
        }
        let (texture, upload_required) = self.buffer_texture(buffer)?;
        mappings
            .try_reserve(1)
            .map_err(|_| Error::FrameTooComplex)?;
        mappings.push((buffer_identity, texture));
        if !upload_required {
            return Ok(Some((geometry, texture, Vec::new())));
        }
        let bytes_per_row = buffer
            .width()
            .checked_mul(4)
            .ok_or(Error::FrameTooComplex)?;
        let mut uploads = Vec::new();
        uploads.try_reserve(3).map_err(|_| Error::FrameTooComplex)?;
        uploads.push(TextureUpload {
            texture,
            x: 0,
            y: 0,
            width: buffer.width(),
            height: buffer.height(),
            bytes_per_row,
            bytes: UploadBytes::Borrowed(buffer.data()),
        });
        // A linear sampler must see the current image's edge, never unused
        // padding left by an older image. One duplicate column/row suffices;
        // UVs never address the remaining capacity. Full-capacity edges use
        // the sampler's existing ClampToEdge behavior.
        let row_bytes = usize::try_from(bytes_per_row).map_err(|_| Error::FrameTooComplex)?;
        let padded_right = buffer.width() < capacity_width;
        if padded_right {
            let mut edge = Vec::new();
            edge.try_reserve_exact(
                usize::try_from(buffer.height())
                    .map_err(|_| Error::FrameTooComplex)?
                    .checked_mul(4)
                    .ok_or(Error::FrameTooComplex)?,
            )
            .map_err(|_| Error::FrameTooComplex)?;
            for row in buffer.data().chunks_exact(row_bytes) {
                edge.extend_from_slice(&row[row_bytes - 4..]);
            }
            uploads.push(TextureUpload {
                texture,
                x: buffer.width(),
                y: 0,
                width: 1,
                height: buffer.height(),
                bytes_per_row: 4,
                bytes: UploadBytes::Shared(Arc::from(edge)),
            });
        }
        if buffer.height() < capacity_height {
            let bottom_width = buffer.width() + u32::from(padded_right);
            let bottom_bytes = bottom_width.checked_mul(4).ok_or(Error::FrameTooComplex)?;
            let mut edge = Vec::new();
            edge.try_reserve_exact(
                usize::try_from(bottom_bytes).map_err(|_| Error::FrameTooComplex)?,
            )
            .map_err(|_| Error::FrameTooComplex)?;
            let last_row = &buffer.data()[buffer.data().len() - row_bytes..];
            edge.extend_from_slice(last_row);
            if padded_right {
                edge.extend_from_slice(&last_row[row_bytes - 4..]);
            }
            uploads.push(TextureUpload {
                texture,
                x: 0,
                y: buffer.height(),
                width: bottom_width,
                height: 1,
                bytes_per_row: bottom_bytes,
                bytes: UploadBytes::Shared(Arc::from(edge)),
            });
        }
        Ok(Some((geometry, texture, uploads)))
    }

    fn buffer_texture_slot(&self, buffer: &Buffer) -> Option<usize> {
        self.buffer_textures
            .iter()
            .position(|texture| {
                texture.buffer_identity == buffer.identity()
                    && texture.width == buffer.width()
                    && texture.height == buffer.height()
            })
            .or_else(|| {
                self.buffer_textures
                    .iter()
                    .enumerate()
                    .filter(|(_, texture)| {
                        texture.used_frame != self.frame_serial
                            && texture.capacity_width >= buffer.width()
                            && texture.capacity_height >= buffer.height()
                            // A hidden cover is still reusable while its view/model
                            // owns the source. Recycle it only under slot pressure.
                            && (self.buffer_textures.len() >= MAX_BUFFER_TEXTURES
                                || texture.source.as_ref().is_none_or(|source| source.strong_count() == 0))
                    })
                    .min_by_key(|(_, texture)| {
                        (
                            texture.source.as_ref().is_some_and(|source| source.strong_count() > 0),
                            if self.buffer_textures.len() >= MAX_BUFFER_TEXTURES { texture.used_frame } else { 0 },
                            u64::from(texture.capacity_width) * u64::from(texture.capacity_height),
                        )
                    })
                    .map(|(index, _)| index)
            })
    }

    fn retain_buffer_source(&mut self, texture: TextureId, paint: &PaintContext<'_>, index: usize) {
        if let Some(cached) = self
            .buffer_textures
            .iter_mut()
            .find(|entry| entry.texture == texture)
        {
            cached.source = match paint.buffers().get(index) {
                Some(PaintBuffer::Shared(source)) => Some(Arc::downgrade(source)),
                _ => None,
            };
        }
    }

    fn buffer_texture(&mut self, buffer: &Buffer) -> Result<(TextureId, bool)> {
        let buffer_identity = buffer.identity();
        let revision = buffer.revision();
        let width = buffer.width();
        let height = buffer.height();
        if let Some(index) = self.buffer_texture_slot(buffer) {
            let texture = &mut self.buffer_textures[index];
            let upload_required = texture.buffer_identity != buffer_identity
                || texture.revision != revision
                || texture.upload_state == TextureUploadState::Pending;
            if upload_required {
                texture.upload_state = TextureUploadState::Pending;
            }
            if texture.buffer_identity != buffer_identity {
                texture.source = None;
            }
            texture.buffer_identity = buffer_identity;
            texture.revision = revision;
            texture.width = width;
            texture.height = height;
            texture.used_frame = self.frame_serial;
            return Ok((texture.texture, upload_required));
        }
        if self.buffer_textures.len() >= MAX_BUFFER_TEXTURES {
            return Err(self.too_complex("images", MAX_BUFFER_TEXTURES, MAX_BUFFER_TEXTURES + 1));
        }
        let (capacity_width, capacity_height) = buffer_texture_capacity(width, height)?;
        let texture = define_sampled_texture(
            &self.table,
            TextureFormat::Bgra8Unorm,
            capacity_width,
            capacity_height,
        )?;
        self.buffer_textures.push(BufferTexture {
            texture,
            buffer_identity,
            revision,
            width,
            height,
            capacity_width,
            capacity_height,
            used_frame: self.frame_serial,
            upload_state: TextureUploadState::Pending,
            source: None,
        });
        Ok((texture, true))
    }

    fn glyph_texture(
        &mut self,
        key: GlyphRasterKey,
        width: u32,
        height: u32,
    ) -> Result<(TextureId, PixelBounds, bool)> {
        for atlas in &mut self.glyph_atlases {
            if let Some(entry) = (atlas.index.get(&key))
                .and_then(|index| atlas.entries.get(*index))
                .filter(|entry| entry.width == width && entry.height == height)
            {
                let bounds = PixelBounds {
                    x: entry.x,
                    y: entry.y,
                    width: entry.width,
                    height: entry.height,
                };
                atlas.used_frame = self.frame_serial;
                return Ok((
                    atlas.texture,
                    bounds,
                    entry.upload_state == TextureUploadState::Pending,
                ));
            }
        }

        let atlas_index = self.glyph_atlas_for_insert(AtlasEntryKind::Glyph, width, height)?;
        let atlas = &mut self.glyph_atlases[atlas_index];
        atlas
            .entries
            .try_reserve(1)
            .map_err(|_| Error::FrameTooComplex)?;
        let Some(bounds) = atlas.allocate(AtlasEntryKind::Glyph, width, height) else {
            self.glyph_atlas_rebuild_required = true;
            return Err(Error::FrameTooComplex);
        };
        atlas.index.insert(key, atlas.entries.len());
        atlas.entries.push(GlyphTexture {
            key,
            x: bounds.x,
            y: bounds.y,
            width,
            height,
            upload_state: TextureUploadState::Pending,
        });
        Ok((atlas.texture, bounds, true))
    }

    fn icon_texture(
        &mut self,
        key: IconMaskKey,
        width: u32,
        height: u32,
    ) -> Result<(TextureId, PixelBounds, bool)> {
        for atlas in &mut self.glyph_atlases {
            if let Some(entry) = atlas
                .icon_entries
                .iter()
                .find(|entry| entry.key == key && entry.width == width && entry.height == height)
            {
                let bounds = PixelBounds {
                    x: entry.x,
                    y: entry.y,
                    width: entry.width,
                    height: entry.height,
                };
                atlas.used_frame = self.frame_serial;
                return Ok((
                    atlas.texture,
                    bounds,
                    entry.upload_state == TextureUploadState::Pending,
                ));
            }
        }

        let atlas_index = self.glyph_atlas_for_insert(AtlasEntryKind::Icon, width, height)?;
        let atlas = &mut self.glyph_atlases[atlas_index];
        atlas
            .icon_entries
            .try_reserve(1)
            .map_err(|_| Error::FrameTooComplex)?;
        let Some(bounds) = atlas.allocate(AtlasEntryKind::Icon, width, height) else {
            self.glyph_atlas_rebuild_required = true;
            return Err(Error::FrameTooComplex);
        };
        atlas.icon_entries.push(IconTexture {
            key,
            x: bounds.x,
            y: bounds.y,
            width,
            height,
            upload_state: TextureUploadState::Pending,
        });
        Ok((atlas.texture, bounds, true))
    }

    fn glyph_atlas_for_insert(
        &mut self,
        kind: AtlasEntryKind,
        width: u32,
        height: u32,
    ) -> Result<usize> {
        let action = glyph_atlas_cache_action(
            &self.glyph_atlases,
            self.frame_serial,
            kind,
            width,
            height,
            MAX_GLYPH_ATLASES,
        );
        let Some(action) = action else {
            self.glyph_atlas_rebuild_required = true;
            return Err(Error::FrameTooComplex);
        };
        match action {
            GlyphAtlasCacheAction::Append(index) => Ok(index),
            GlyphAtlasCacheAction::Recycle(index) => {
                self.glyph_atlases[index].reset(self.frame_serial);
                Ok(index)
            }
            GlyphAtlasCacheAction::Create => {
                self.glyph_atlases
                    .try_reserve(1)
                    .map_err(|_| Error::FrameTooComplex)?;
                let texture = define_sampled_texture(
                    &self.table,
                    TextureFormat::R8Unorm,
                    GLYPH_ATLAS_SIZE,
                    GLYPH_ATLAS_SIZE,
                )?;
                let mut atlas = GlyphAtlas::new(texture);
                atlas.reset(self.frame_serial);
                self.glyph_atlases.push(atlas);
                Ok(self.glyph_atlases.len() - 1)
            }
        }
    }

    fn submit<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        target: TextureId,
        background: UiColor,
        render_areas: &[PixelBounds],
        frame: &LoweredFrame<'_>,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        self.submit_on(executor, target, None, background, render_areas, frame)
    }

    /// Draw on the pixels of `still`, or on the background color.
    fn submit_on<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        target_id: TextureId,
        still: Option<TextureId>,
        background: UiColor,
        render_areas: &[PixelBounds],
        frame: &LoweredFrame<'_>,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        if frame.draws.is_empty() {
            return Ok(());
        }
        debug_assert!(
            !frame
                .draws
                .iter()
                .any(|draw| { draw.stage == 0 && matches!(draw.source, DrawSource::Backdrop(_)) }),
            "glass reads an earlier stage"
        );
        self.submit_texture_uploads(executor, frame)?;
        self.submit_transformed_meshes(executor, frame)?;
        self.submit_optical_uploads(executor)?;

        let table = Rc::clone(&self.table);
        let target = table
            .texture_ref(target_id)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let vertex_buffer = table
            .buffer_ref(self.vertex_buffer)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let sampler = table
            .sampler_ref(self.sampler)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let solid_pipeline = table
            .render_pipeline_ref(self.solid_pipeline)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let texture_pipeline = table
            .render_pipeline_ref(self.texture_pipeline)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let premultiplied_pipeline = table
            .render_pipeline_ref(self.premultiplied_pipeline)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let glyph_pipeline = table
            .render_pipeline_ref(self.glyph_pipeline)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let clear_color = ir_color(ui_color(background, 1.0)?)?;
        let transform = pixel_transform(self.width, self.height)?;
        let white = ir_color([1.0, 1.0, 1.0, 1.0])?;

        let stages: Vec<&[Draw]> = frame.draws.chunk_by(|a, b| a.stage == b.stage).collect();
        // Upload data must outlive the batched command stream.
        let work: Vec<backdrop::StageWork> = stages
            .iter()
            .map(|draws| self.backdrop_stage_work(draws))
            .collect::<Result<_>>()?;
        let stage_error = |_| Error::sgfx(Stage::EncodeCommands);
        let mut encoder = CommandEncoder::new(&table);
        let mut stream_commands = 0usize;
        let mut vertices_written = false;
        // Batch independent passes into one stream. Preserve their original
        // areas and clears; split only at IR capacity.
        macro_rules! reserve {
            ($commands:expr) => {
                if stream_commands.saturating_add($commands) > MAX_COMMANDS {
                    let commands = encoder.finish().map_err(stage_error)?;
                    executor.execute(&commands).map_err(FrameError::Execution)?;
                    encoder = CommandEncoder::new(&table);
                    stream_commands = 0;
                }
                if !vertices_written && !frame.vertex_bytes.is_empty() {
                    encoder
                        .write_buffer(vertex_buffer, 0, &frame.vertex_bytes)
                        .map_err(stage_error)?;
                    stream_commands += 1;
                    vertices_written = true;
                }
            };
        }
        for render_area in render_areas {
            let area = PixelRect::new(
                render_area.x,
                render_area.y,
                render_area.width,
                render_area.height,
            )
            .map_err(stage_error)?;
            let visible = |draw: &Draw| intersect_bounds(draw.geometry.scissor, *render_area);
            let mut first_pass = true;
            if let Some(still) = still {
                reserve!(1);
                let still = table.texture_ref(still).map_err(stage_error)?;
                encoder
                    .copy_texture_to_texture(still, area, target, area)
                    .map_err(stage_error)?;
                stream_commands += 1;
                first_pass = false;
            }
            for (draws, work) in stages.iter().zip(&work) {
                let any_visible = draws.iter().any(|draw| visible(draw).is_some());
                if first_pass && (!any_visible || !work.is_empty()) {
                    // The clear has to be there without anything to draw. SGFX
                    // does not admit an empty pass, so draw something unseen.
                    reserve!(PASS_COMMANDS + MAX_PAINT_DRAW_COMMANDS);
                    let descriptor = RenderPassDesc::new(
                        &table,
                        target,
                        area,
                        LoadOp::Clear(clear_color),
                        StoreOp::Store,
                    )
                    .map_err(stage_error)?;
                    let mut pass = encoder.begin_render_pass(descriptor).map_err(stage_error)?;
                    let draw = draws[0];
                    let buffer = match draw.vertex_buffer {
                        Some(id) => table.buffer_ref(id).map_err(stage_error)?,
                        None => vertex_buffer,
                    };
                    pass.set_pipeline(solid_pipeline).map_err(stage_error)?;
                    pass.set_vertex_buffer(buffer, 0).map_err(stage_error)?;
                    let unseen = ir_color([0.0; 4])?;
                    pass.set_uniforms(DrawUniforms::new(transform, unseen))
                        .map_err(stage_error)?;
                    pass.draw(3, draw.geometry.first_vertex)
                        .map_err(stage_error)?;
                    pass.end().map_err(stage_error)?;
                    stream_commands += PASS_COMMANDS + MAX_PAINT_DRAW_COMMANDS;
                    first_pass = false;
                }
                if !any_visible {
                    continue;
                }
                if !work.is_empty() {
                    reserve!(work.commands());
                    self.encode_backdrops(&mut encoder, &table, target_id, draws, work, visible)?;
                    stream_commands += work.commands();
                }
                let mut draw_index = 0usize;
                while draw_index < draws.len() {
                    // Clears need no pass of their own after the first one.
                    if visible(&draws[draw_index]).is_none()
                        || (matches!(draws[draw_index].source, DrawSource::ClearOnly)
                            && !first_pass)
                    {
                        draw_index += 1;
                        continue;
                    }
                    reserve!(PASS_COMMANDS + backdrop::COMPOSITE_COMMANDS);
                    let load = if first_pass {
                        LoadOp::Clear(clear_color)
                    } else {
                        LoadOp::Load
                    };
                    let descriptor =
                        RenderPassDesc::new(&table, target, area, load, StoreOp::Store)
                            .map_err(stage_error)?;
                    let mut pass = encoder.begin_render_pass(descriptor).map_err(stage_error)?;
                    let initial_command_count = stream_commands + PASS_COMMANDS;
                    let mut command_count = initial_command_count;

                    while draw_index < draws.len() {
                        let draw = draws[draw_index];
                        if matches!(draw.source, DrawSource::ClearOnly)
                            && command_count > initial_command_count
                        {
                            draw_index += 1;
                            continue;
                        }
                        let Some(scissor) = visible(&draw) else {
                            draw_index += 1;
                            continue;
                        };
                        if let DrawSource::Backdrop(filter) = draw.source {
                            if command_count + backdrop::COMPOSITE_COMMANDS > MAX_COMMANDS {
                                break;
                            }
                            let place = work.place(draw_index).ok_or(Error::InvalidFrame)?;
                            self.composite_backdrop(
                                &mut pass, &table, draw, filter, place, scissor,
                            )?;
                            command_count += backdrop::COMPOSITE_COMMANDS;
                            draw_index += 1;
                            continue;
                        }
                        if command_count.saturating_add(MAX_PAINT_DRAW_COMMANDS) > MAX_COMMANDS {
                            break;
                        }
                        let (pipeline, texture) = match draw.source {
                            DrawSource::Solid | DrawSource::ClearOnly => (solid_pipeline, None),
                            DrawSource::Backdrop(_) => unreachable!("backdrop is a drawn above"),
                            DrawSource::Texture(texture) | DrawSource::PixelTexture(texture) => {
                                (texture_pipeline, Some(texture))
                            }
                            DrawSource::PremultipliedTexture(texture) => {
                                (premultiplied_pipeline, Some(texture))
                            }
                            DrawSource::Glyph(texture)
                            | DrawSource::IconGlyph(texture)
                            | DrawSource::SmoothGlyph(texture) => (glyph_pipeline, Some(texture)),
                        };
                        pass.set_pipeline(pipeline)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        let selected_buffer = match draw.vertex_buffer {
                            Some(id) => table
                                .buffer_ref(id)
                                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?,
                            None => vertex_buffer,
                        };
                        pass.set_vertex_buffer(selected_buffer, 0)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        if let Some(texture) = texture {
                            let texture = table
                                .texture_ref(texture)
                                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                            pass.set_texture(texture)
                                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                            // Glyph masks are rasterized at the physical output
                            // size; retained tiles are replayed only at integer
                            // offsets/scale. Preserve those texels exactly instead
                            // of letting interpolation precision soften them again.
                            let selected_sampler = if matches!(
                                draw.source,
                                DrawSource::PixelTexture(_)
                                    | DrawSource::PremultipliedTexture(_)
                                    | DrawSource::Glyph(_)
                                    | DrawSource::IconGlyph(_)
                            ) {
                                table
                                    .sampler_ref(self.pixel_sampler)
                                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?
                            } else {
                                sampler
                            };
                            pass.set_sampler(selected_sampler)
                                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        }
                        let transform = if let Some(map) = draw.map {
                            transformed::mapped_pixel_transform(self.width, self.height, map)?
                        } else if draw.offset == [0., 0.] {
                            transform
                        } else {
                            translated_pixel_transform(self.width, self.height, draw.offset)?
                        };
                        let tint = if draw.opacity == 1.0 {
                            white
                        } else {
                            ir_color([1.0, 1.0, 1.0, draw.opacity])?
                        };
                        pass.set_uniforms(DrawUniforms::new(transform, tint))
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        let scissor =
                            PixelRect::new(scissor.x, scissor.y, scissor.width, scissor.height)
                                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        pass.set_scissor(Some(scissor))
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        pass.draw(draw.geometry.vertex_count, draw.geometry.first_vertex)
                            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                        command_count = command_count.saturating_add(MAX_PAINT_DRAW_COMMANDS);
                        draw_index += 1;
                    }
                    pass.end().map_err(stage_error)?;
                    stream_commands = command_count;
                    first_pass = false;
                }
            }
        }
        if stream_commands > 0 {
            let commands = encoder
                .finish()
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            executor.execute(&commands).map_err(FrameError::Execution)?;
        }
        Ok(())
    }

    fn submit_texture_uploads<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        frame: &LoweredFrame<'_>,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        if frame.uploads.is_empty() {
            return Ok(());
        }
        let table = Rc::clone(&self.table);
        // A frame may update many independent cached pictures. Keep each
        // texture's complete updates in its own logical submission instead of
        // aggregating the whole frame into one potentially oversized stream.
        // Native splitting of an individual upload remains backend-owned.
        for uploads in frame.uploads.chunk_by(|a, b| a.texture == b.texture) {
            let atlas = self
                .glyph_atlases
                .iter()
                .find(|atlas| atlas.texture == uploads[0].texture);
            let is_atlas = atlas.is_some();
            // Upload the empty texels around a mask too. The atlas can still
            // hold older masks there.
            let bordered = uploads
                .iter()
                .filter(|_| is_atlas)
                .map(|upload| upload.with_border(GLYPH_ATLAS_PADDING))
                .collect::<Vec<_>>();
            let mut encoder = CommandEncoder::new(&table);
            if atlas.is_some_and(|atlas| !atlas.has_white) {
                let stage_error = |_| Error::sgfx(Stage::EncodeCommands);
                let texture = table.texture_ref(uploads[0].texture).map_err(stage_error)?;
                let texel = PixelRect::new(0, 0, 1, 1).map_err(stage_error)?;
                let write = TextureWrite::new(texel, 1, &[u8::MAX]).map_err(stage_error)?;
                encoder.write_texture(texture, write).map_err(stage_error)?;
            }
            for upload in if is_atlas { &bordered } else { uploads } {
                let texture = table
                    .texture_ref(upload.texture)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                let destination = PixelRect::new(upload.x, upload.y, upload.width, upload.height)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                let write =
                    TextureWrite::new(destination, upload.bytes_per_row, upload.bytes.as_slice())
                        .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                encoder
                    .write_texture(texture, write)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            }
            let commands = encoder
                .finish()
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
            executor.execute(&commands).map_err(FrameError::Execution)?;
        }
        self.commit_texture_uploads(frame);
        Ok(())
    }

    fn commit_texture_uploads(&mut self, frame: &LoweredFrame<'_>) {
        for upload in &frame.uploads {
            for texture in &mut self.buffer_textures {
                if texture.texture == upload.texture
                    && upload.x == 0
                    && upload.y == 0
                    && texture.width == upload.width
                    && texture.height == upload.height
                {
                    texture.upload_state = TextureUploadState::Uploaded;
                }
            }
            for atlas in &mut self.glyph_atlases {
                if atlas.texture != upload.texture {
                    continue;
                }
                atlas.has_white = true;
                if let Some(entry) = atlas.entries.iter_mut().find(|entry| {
                    entry.x == upload.x
                        && entry.y == upload.y
                        && entry.width == upload.width
                        && entry.height == upload.height
                }) {
                    entry.upload_state = TextureUploadState::Uploaded;
                }
                if let Some(entry) = atlas.icon_entries.iter_mut().find(|entry| {
                    entry.x == upload.x
                        && entry.y == upload.y
                        && entry.width == upload.width
                        && entry.height == upload.height
                }) {
                    entry.upload_state = TextureUploadState::Uploaded;
                }
            }
        }
    }
}

/// Leases of every external image sampled by this frame. The caller retains
/// them until the frame's accepted GPU work has completed.
pub fn external_frame_leases(paint: &PaintContext<'_>) -> Vec<SgfxFrameLease> {
    fn visit(paint: &PaintContext<'_>, out: &mut Vec<SgfxFrameLease>) {
        for command in paint.commands() {
            match command {
                PaintCommand::Extension { payload, .. } => out.extend(
                    payload
                        .as_ref()
                        .as_any()
                        .downcast_ref::<ExternalGpuSurfacePaint>()
                        .and_then(|surface| surface.lease.clone()),
                ),
                PaintCommand::DrawDisplayList { list, .. }
                | PaintCommand::DrawTransformed { list, .. }
                    if list.has_extensions() =>
                {
                    visit(list.context(), out);
                }
                _ => {}
            }
        }
    }
    let mut leases = Vec::new();
    visit(paint, &mut leases);
    leases
}

/// Extra resolution for the text and icons of a transformed recording, limited
/// so that they fit the glyph atlases.
fn raster_factor(transform: Affine, paint: &PaintContext<'_>, scale: f32) -> u32 {
    const MAX_GLYPH_PIXELS: f32 = 256.0;
    const MAX_TEXT_AREA: f32 = (GLYPH_ATLAS_SIZE * GLYPH_ATLAS_SIZE / 2) as f32;
    let mut factor = transform.raster_factor();
    if factor == 1 {
        return factor;
    }
    let (mut largest, mut area) = (0.0f32, 0.0f32);
    for command in paint.commands() {
        let (size, count) = match command {
            PaintCommand::DrawText {
                text, font_size_px, ..
            } => (*font_size_px * scale, text.chars().count()),
            PaintCommand::DrawIcon { rect, .. } => {
                (rect.size.width.min(rect.size.height) * scale, 1)
            }
            _ => continue,
        };
        largest = largest.max(size);
        area += size * size * count as f32;
    }
    while factor > 1
        && (largest * factor as f32 > MAX_GLYPH_PIXELS
            || area * (factor * factor) as f32 > MAX_TEXT_AREA)
    {
        factor /= 2;
    }
    factor
}

/// Whether payloads can sit below this command.
fn is_nested(command: &PaintCommand) -> bool {
    matches!(
        command,
        PaintCommand::DrawDisplayList { .. } | PaintCommand::DrawTransformed { .. }
    )
}

fn extension_context(paint: &PaintContext<'_>) -> PaintContext<'static> {
    let mut extensions = PaintContext::new();
    fn visit(
        paint: &PaintContext<'_>,
        origin: scarlet_ui_core::geometry::Point,
        out: &mut PaintContext<'static>,
    ) {
        use scarlet_ui_core::geometry::{Point, Rect};
        for command in paint.commands() {
            match command {
                PaintCommand::Extension { rect, payload, .. } => out.draw_extension(
                    Rect::new(
                        Point::new(rect.origin.x + origin.x, rect.origin.y + origin.y),
                        rect.size,
                    ),
                    Arc::clone(payload),
                ),
                PaintCommand::DrawDisplayList {
                    origin: local,
                    list,
                } if list.has_extensions() => {
                    visit(
                        list.context(),
                        Point::new(origin.x + local.x, origin.y + local.y),
                        out,
                    );
                }
                // Only the payloads and their sizes matter to the callers.
                PaintCommand::DrawTransformed { list, .. } if list.has_extensions() => {
                    visit(list.context(), origin, out);
                }
                _ => {}
            }
        }
    }
    visit(
        paint,
        scarlet_ui_core::geometry::Point::ZERO,
        &mut extensions,
    );
    extensions
}

fn bounding_area(areas: &[PixelBounds]) -> Option<PixelBounds> {
    let mut bounds: Option<PixelBounds> = None;
    for area in areas {
        bounds = Some(match bounds {
            None => *area,
            Some(current) => {
                let left = current.x.min(area.x);
                let top = current.y.min(area.y);
                let right = current
                    .x
                    .saturating_add(current.width)
                    .max(area.x.saturating_add(area.width));
                let bottom = current
                    .y
                    .saturating_add(current.height)
                    .max(area.y.saturating_add(area.height));
                PixelBounds {
                    x: left,
                    y: top,
                    width: right.saturating_sub(left),
                    height: bottom.saturating_sub(top),
                }
            }
        });
    }
    bounds
}

fn intersect_bounds(left: PixelBounds, right: PixelBounds) -> Option<PixelBounds> {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let x2 = left
        .x
        .saturating_add(left.width)
        .min(right.x.saturating_add(right.width));
    let y2 = left
        .y
        .saturating_add(left.height)
        .min(right.y.saturating_add(right.height));
    if x2 <= x || y2 <= y {
        None
    } else {
        Some(PixelBounds {
            x,
            y,
            width: x2 - x,
            height: y2 - y,
        })
    }
}

fn define_colored_pipeline(
    table: &ResourceTable,
    fragment: FragmentProgram,
) -> Result<sgfx_core::ir::RenderPipelineRef<'_>> {
    let attributes = match fragment {
        FragmentProgram::VertexColor => alloc::vec![
            VertexAttribute::new(0, VertexFormat::Float32x4, 0),
            VertexAttribute::new(1, VertexFormat::Float32x4, 16),
        ],
        FragmentProgram::TextureVertexColor(
            TextureSampleMode::Rgba | TextureSampleMode::AlphaMask,
        ) => alloc::vec![
            VertexAttribute::new(0, VertexFormat::Float32x4, 0),
            VertexAttribute::new(1, VertexFormat::Float32x4, 16),
            VertexAttribute::new(2, VertexFormat::Float32x2, 32),
        ],
        _ => return Err(Error::InvalidFrame),
    };
    let layout = VertexBufferLayout::new(PAINT_VERTEX_STRIDE, attributes)
        .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    let descriptor = RenderPipelineDesc::new(
        TextureFormat::Bgra8Unorm,
        PrimitiveTopology::TriangleList,
        layout,
        fragment,
        BlendState::SOURCE_OVER_STRAIGHT_ALPHA,
        RasterState::new(sgfx_core::ir::CullMode::None, FrontFace::CounterClockwise),
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    table
        .define_render_pipeline(descriptor)
        .map_err(|_| Error::sgfx(Stage::DefineResources))
}

fn define_canvas_pipeline(
    table: &ResourceTable,
    depth_test: bool,
) -> Result<sgfx_core::ir::RenderPipelineRef<'_>> {
    let layout = VertexBufferLayout::new(
        CANVAS_VERTEX_STRIDE,
        alloc::vec![
            VertexAttribute::new(0, VertexFormat::Float32x4, 0),
            VertexAttribute::new(1, VertexFormat::Float32x4, 16),
        ],
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    let descriptor = RenderPipelineDesc::new(
        TextureFormat::Bgra8Unorm,
        PrimitiveTopology::TriangleList,
        layout,
        FragmentProgram::VertexColor,
        BlendState::SOURCE_OVER_STRAIGHT_ALPHA,
        // Canvas meshes are also used for 2D tessellation, where contour
        // winding can legitimately differ between shapes and fonts.
        RasterState::new(sgfx_core::ir::CullMode::None, FrontFace::CounterClockwise),
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    let descriptor = if depth_test {
        descriptor
            .with_depth_stencil(DepthState::new(
                TextureFormat::Depth32Float,
                CompareFunction::Less,
                true,
            ))
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
    } else {
        descriptor
    };
    table
        .define_render_pipeline(descriptor)
        .map_err(|_| Error::sgfx(Stage::DefineResources))
}

fn define_canvas_texture_pipeline(
    table: &ResourceTable,
    depth_test: bool,
) -> Result<sgfx_core::ir::RenderPipelineRef<'_>> {
    let layout = VertexBufferLayout::new(
        CANVAS_VERTEX_STRIDE,
        alloc::vec![
            VertexAttribute::new(0, VertexFormat::Float32x4, 0),
            VertexAttribute::new(1, VertexFormat::Float32x4, 16),
            VertexAttribute::new(2, VertexFormat::Float32x2, 32),
        ],
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    let descriptor = RenderPipelineDesc::new(
        TextureFormat::Bgra8Unorm,
        PrimitiveTopology::TriangleList,
        layout,
        FragmentProgram::TextureVertexColor(TextureSampleMode::Rgba),
        BlendState::SOURCE_OVER_STRAIGHT_ALPHA,
        RasterState::new(sgfx_core::ir::CullMode::None, FrontFace::CounterClockwise),
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    let descriptor = if depth_test {
        descriptor
            .with_depth_stencil(DepthState::new(
                TextureFormat::Depth32Float,
                CompareFunction::Less,
                true,
            ))
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
    } else {
        descriptor
    };
    table
        .define_render_pipeline(descriptor)
        .map_err(|_| Error::sgfx(Stage::DefineResources))
}

fn define_sampled_texture(
    table: &ResourceTable,
    format: TextureFormat,
    width: u32,
    height: u32,
) -> Result<TextureId> {
    let extent = Extent2D::new(width, height).map_err(|_| Error::InvalidFrame)?;
    let descriptor = TextureDesc::new(
        format,
        extent,
        if format == TextureFormat::Nv12 {
            TextureUsage::SAMPLED
        } else {
            TextureUsage::SAMPLED | TextureUsage::COPY_DST
        },
    )
    .map_err(|_| Error::sgfx(Stage::DefineResources))?;
    table
        .define_texture(descriptor)
        .map(|texture| texture.id())
        .map_err(|_| Error::FrameTooComplex)
}

fn push_draw(
    draws: &mut Vec<Draw>,
    tessellator: &mut Tessellator,
    geometry: GeometryRange,
    color: [f32; 4],
    source: DrawSource,
) -> Result<()> {
    push_draw_phase(draws, tessellator, geometry, color, source, [0., 0.])
}

fn push_draw_phase(
    draws: &mut Vec<Draw>,
    tessellator: &mut Tessellator,
    geometry: GeometryRange,
    color: [f32; 4],
    source: DrawSource,
    snap_phase: [f32; 2],
) -> Result<()> {
    if !matches!(source, DrawSource::Backdrop(_)) {
        tessellator.color_geometry(geometry, color)?;
    }
    merge_draw(draws, tessellator, geometry, source, snap_phase)
}

/// Draw geometry that has its colors, together with what is before it if possible.
fn merge_draw(
    draws: &mut Vec<Draw>,
    tessellator: &Tessellator,
    geometry: GeometryRange,
    source: DrawSource,
    snap_phase: [f32; 2],
) -> Result<()> {
    if let Some(previous) = draws.last_mut() {
        let previous_end = previous
            .geometry
            .first_vertex
            .checked_add(previous.geometry.vertex_count);
        if !matches!(source, DrawSource::Backdrop(_) | DrawSource::ClearOnly)
            && previous.vertex_buffer.is_none()
            && previous.source == source
            && previous.snap_phase == snap_phase
            && previous.geometry.scissor == geometry.scissor
            && previous.geometry.clip_bounds == geometry.clip_bounds
            && previous_end == Some(geometry.first_vertex)
            && tessellator.is_near(previous.geometry, geometry)
        {
            previous.geometry.vertex_count = previous
                .geometry
                .vertex_count
                .checked_add(geometry.vertex_count)
                .ok_or(Error::FrameTooComplex)?;
            return Ok(());
        }
    }
    draws.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
    draws.push(Draw {
        geometry,
        source,
        vertex_buffer: None,
        offset: [0., 0.],
        snap_phase,
        map: None,
        opacity: 1.0,
        stage: 0,
    });
    Ok(())
}

fn buffer_texture_capacity(width: u32, height: u32) -> Result<(u32, u32)> {
    if width == 0 || height == 0 {
        return Err(Error::InvalidFrame);
    }
    Ok((
        width
            .checked_next_power_of_two()
            .ok_or(Error::FrameTooComplex)?,
        height
            .checked_next_power_of_two()
            .ok_or(Error::FrameTooComplex)?,
    ))
}

fn atlas_tex_coords(bounds: PixelBounds) -> [[f32; 2]; 4] {
    let inverse_size = 1.0 / GLYPH_ATLAS_SIZE as f32;
    let left = bounds.x as f32 * inverse_size;
    let top = bounds.y as f32 * inverse_size;
    let right = bounds.x.saturating_add(bounds.width) as f32 * inverse_size;
    let bottom = bounds.y.saturating_add(bounds.height) as f32 * inverse_size;
    [[left, top], [right, top], [right, bottom], [left, bottom]]
}

fn encode_paint_vertices(vertices: &[Vertex]) -> Result<Vec<u8>> {
    let mut encoded: Vec<[[u8; 4]; PAINT_VERTEX_STRIDE as usize / 4]> = Vec::new();
    encoded
        // With room for what is drawn around them.
        .try_reserve_exact(vertices.len() + vertices.len() / 32)
        .map_err(|_| Error::FrameTooComplex)?;
    encoded.extend(vertices.iter().map(|vertex| {
        let ([x, y], [u, v]) = (vertex.position, vertex.tex_coord);
        let [r, g, b, a] = vertex.color.map(|component| component.clamp(0.0, 1.0));
        [x, y, 0.0, 1.0, r, g, b, a, u, v].map(f32::to_le_bytes)
    }));
    Ok(encoded.into_flattened().into_flattened())
}

fn encode_canvas_vertices(mesh: &SgfxMesh) -> Result<Vec<u8>> {
    encode_canvas_vertex_slice(&mesh.vertices)
}

fn encode_canvas_vertex_slice(vertices: &[SgfxCanvasVertex]) -> Result<Vec<u8>> {
    let capacity = vertices
        .len()
        .checked_mul(CANVAS_VERTEX_STRIDE as usize)
        .ok_or(Error::FrameTooComplex)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(capacity)
        .map_err(|_| Error::FrameTooComplex)?;
    for vertex in vertices {
        for component in vertex.position {
            bytes.extend_from_slice(&component.to_le_bytes());
        }
        for component in vertex.color {
            bytes.extend_from_slice(&component.clamp(0.0, 1.0).to_le_bytes());
        }
        for component in vertex.tex_coord {
            bytes.extend_from_slice(&component.to_le_bytes());
        }
    }
    Ok(bytes)
}

fn canvas_dummy_vertices() -> [SgfxCanvasVertex; 3] {
    [SgfxCanvasVertex::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0]); 3]
}

fn physical_canvas_extent(logical: f32, scale: f32) -> Result<u32> {
    if !logical.is_finite() || logical <= 0.0 || !scale.is_finite() || scale <= 0.0 {
        return Err(Error::InvalidFrame);
    }
    let physical = libm::ceilf(logical * scale);
    if !physical.is_finite() || physical < 1.0 || physical > u32::MAX as f32 {
        return Err(Error::InvalidFrame);
    }
    Ok(physical as u32)
}

fn rasterized_canvas_extent(logical: f32, scale: f32, raster_scale: f32) -> Result<u32> {
    if !raster_scale.is_finite() || raster_scale < 1.0 {
        return Err(Error::InvalidFrame);
    }
    physical_canvas_extent(logical, scale * raster_scale)
}

fn canvas_transform(
    mut transform: [f32; 16],
    reference_aspect: f32,
    width: u32,
    height: u32,
) -> Result<[f32; 16]> {
    if !reference_aspect.is_finite() || reference_aspect <= 0.0 || width == 0 || height == 0 {
        return Err(Error::InvalidFrame);
    }
    let target_aspect = width as f32 / height as f32;
    let horizontal_scale = reference_aspect / target_aspect;
    if !horizontal_scale.is_finite() || horizontal_scale <= 0.0 {
        return Err(Error::InvalidFrame);
    }
    for index in [0usize, 4, 8, 12] {
        transform[index] *= horizontal_scale;
    }
    if !transform.iter().all(|component| component.is_finite()) {
        return Err(Error::InvalidFrame);
    }
    Ok(transform)
}

fn ui_color(color: UiColor, opacity: f32) -> Result<[f32; 4]> {
    if ![color.r, color.g, color.b, color.a, opacity]
        .iter()
        .all(|component| component.is_finite())
    {
        return Err(Error::InvalidFrame);
    }
    Ok([
        color.r.clamp(0.0, 1.0),
        color.g.clamp(0.0, 1.0),
        color.b.clamp(0.0, 1.0),
        color.a.clamp(0.0, 1.0) * opacity.clamp(0.0, 1.0),
    ])
}

fn interpolate_ui_color(start: UiColor, end: UiColor, amount: f32) -> UiColor {
    let amount = amount.clamp(0.0, 1.0);
    UiColor {
        r: start.r + (end.r - start.r) * amount,
        g: start.g + (end.g - start.g) * amount,
        b: start.b + (end.b - start.b) * amount,
        a: start.a + (end.a - start.a) * amount,
    }
}

fn ir_color(components: [f32; 4]) -> Result<Color> {
    Color::rgba(components[0], components[1], components[2], components[3])
        .map_err(|_| Error::InvalidFrame)
}

fn finite_unit(value: f32) -> Result<f32> {
    if value.is_finite() {
        Ok(value.clamp(0.0, 1.0))
    } else {
        Err(Error::InvalidFrame)
    }
}

fn pixel_transform(width: u32, height: u32) -> Result<Transform> {
    if width == 0 || height == 0 {
        return Err(Error::InvalidFrame);
    }
    Transform::from_columns([
        2.0 / width as f32,
        0.0,
        0.0,
        0.0,
        0.0,
        -2.0 / height as f32,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        -1.0,
        1.0,
        0.0,
        1.0,
    ])
    .map_err(|_| Error::InvalidFrame)
}

fn translated_pixel_transform(width: u32, height: u32, offset: [f32; 2]) -> Result<Transform> {
    if width == 0 || height == 0 {
        return Err(Error::InvalidFrame);
    }
    Transform::from_columns([
        2. / width as f32,
        0.,
        0.,
        0.,
        0.,
        -2. / height as f32,
        0.,
        0.,
        0.,
        0.,
        1.,
        0.,
        -1. + 2. * offset[0] / width as f32,
        1. - 2. * offset[1] / height as f32,
        0.,
        1.,
    ])
    .map_err(|_| Error::InvalidFrame)
}

fn scale_text_origin(value: f32, scale_milli: u32) -> i32 {
    scarlet_ui_core::graphics::text_origin_physical(value, scale_milli)
}

/// The pixel that an image or an icon begins at. The fraction is cut off the same
/// way outside of the window, so that it moves with what is around it.
fn truncated_scaled(value: f32, scale: f32) -> f32 {
    scarlet_ui_core::graphics::pixel_below(value * scale)
}

/// How far a logical coordinate is past the pixel it begins at, in logical
/// pixels. At any scale, placing it whole pixels from there lands on the same
/// pixel as placing the coordinate itself.
fn physical_phase(value: f32, scale: f32) -> f32 {
    value - truncated_scaled(value, scale) / scale
}

fn truncated(value: f32) -> f32 {
    (value as i32) as f32
}

// Every text-rendering fixture initializes the same stack before rendering.
// Once prevents parallel tests from replacing it and invalidating warm caches.
#[cfg(test)]
fn ensure_test_font() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .expect("the bundled test font must be valid");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{SgfxCanvasDraw, SgfxCanvasVertex, SgfxMeshHandle, SgfxTextureHandle};
    use scarlet_ui_core::geometry::{Offset, Point, Rect, Size};
    use scarlet_ui_core::icon::{ALL_ICONS, IconStyle};
    use sgfx_core::ir::{Command, CommandBuffer};

    #[derive(Default)]
    pub(super) struct RecordingExecutor {
        pub(super) command_kinds: Vec<Vec<&'static str>>,
        draw_vertices: Vec<u32>,
        buffer_write_sizes: Vec<usize>,
        viewports: Vec<[f32; 6]>,
        scissors: Vec<Option<PixelRect>>,
        pub(super) render_areas: Vec<PixelRect>,
    }

    impl CommandExecutor for RecordingExecutor {
        type Error = ();

        fn execute<'r, 'data>(
            &mut self,
            commands: &CommandBuffer<'r, 'data>,
        ) -> core::result::Result<(), Self::Error> {
            let mut kinds = Vec::new();
            for command in commands.commands() {
                let kind = match command {
                    Command::CopyBufferToBuffer { .. } => "copy-buffer",
                    Command::SetProgrammablePipeline(_) => "set-programmable-pipeline",
                    Command::SetBlendConstant(_) => "set-blend-constant",
                    Command::SetBindGroup { .. } => "set-bind-group",
                    Command::BeginComputePass => "begin-compute-pass",
                    Command::EndComputePass => "end-compute-pass",
                    Command::SetComputePipeline(_) => "set-compute-pipeline",
                    Command::Dispatch { .. } => "dispatch",
                    Command::ResourceBarrier(_) => "resource-barrier",
                    Command::WriteBuffer { data, .. } => {
                        self.buffer_write_sizes.push(data.len());
                        "write-buffer"
                    }
                    Command::WriteTexture { .. } => "write-texture",
                    Command::CopyTextureToTexture { .. } => "copy",
                    Command::BlitTexture { .. } => "blit-texture",
                    Command::BeginRenderPass(desc) => {
                        self.render_areas.push(desc.area());
                        "begin-pass"
                    }
                    Command::EndRenderPass => "end-pass",
                    Command::SetPipeline(_) => "set-pipeline",
                    Command::SetVertexBuffer { .. } => "set-vertex-buffer",
                    Command::SetVertexBufferSlot { .. } => "set-vertex-buffer-slot",
                    Command::SetIndexBuffer { .. } => "set-index-buffer",
                    Command::SetTexture(_) => "set-texture",
                    Command::SetSampler(_) => "set-sampler",
                    Command::SetUniforms(_) => "set-uniforms",
                    Command::SetScissor(rect) => {
                        self.scissors.push(*rect);
                        "set-scissor"
                    }
                    Command::SetViewport(viewport) => {
                        self.viewports.push(viewport.components());
                        "set-viewport"
                    }
                    Command::SetPushConstants { .. } => "set-push-constants",
                    Command::SetDrawIndex(_) => "set-draw-index",
                    Command::Draw { vertex_count, .. } => {
                        self.draw_vertices.push(*vertex_count);
                        "draw"
                    }
                    Command::DrawInstanced { .. } => "draw-instanced",
                    Command::DrawIndexed { .. } => "draw-indexed",
                    Command::DrawIndexedInstanced { .. } => "draw-indexed-instanced",
                };
                kinds.push(kind);
            }
            self.command_kinds.push(kinds);
            Ok(())
        }
    }

    #[derive(Default)]
    struct FailOnceExecutor {
        fail_next: bool,
        texture_write_counts: Vec<usize>,
    }

    impl CommandExecutor for FailOnceExecutor {
        type Error = &'static str;

        fn execute<'r, 'data>(
            &mut self,
            commands: &CommandBuffer<'r, 'data>,
        ) -> core::result::Result<(), Self::Error> {
            self.texture_write_counts.push(
                commands
                    .commands()
                    .iter()
                    .filter(|command| matches!(command, Command::WriteTexture { .. }))
                    .count(),
            );
            if self.fail_next {
                self.fail_next = false;
                Err("injected upload failure")
            } else {
                Ok(())
            }
        }
    }

    fn test_glyph_atlas(table: &ResourceTable, used_frame: u64) -> GlyphAtlas {
        let texture = define_sampled_texture(
            table,
            TextureFormat::R8Unorm,
            GLYPH_ATLAS_SIZE,
            GLYPH_ATLAS_SIZE,
        )
        .unwrap();
        let mut atlas = GlyphAtlas::new(texture);
        atlas.used_frame = used_frame;
        atlas
    }

    fn fill_atlas_shelf(atlas: &mut GlyphAtlas) {
        atlas.cursor_x = 0;
        atlas.cursor_y = GLYPH_ATLAS_SIZE;
        atlas.row_height = 0;
    }

    fn triangle(z: f32) -> Vec<SgfxCanvasVertex> {
        alloc::vec![
            SgfxCanvasVertex::new([0.0, 0.0, z, 1.0], [1.0; 4]),
            SgfxCanvasVertex::new([1.0, 0.0, z, 1.0], [1.0; 4]),
            SgfxCanvasVertex::new([0.0, 1.0, z, 1.0], [1.0; 4]),
        ]
    }

    fn encoded_paint_colors(bytes: &[u8]) -> Vec<[f32; 4]> {
        bytes
            .chunks_exact(PAINT_VERTEX_STRIDE as usize)
            .map(|vertex| {
                let component =
                    |offset| f32::from_le_bytes(vertex[offset..offset + 4].try_into().unwrap());
                [component(16), component(20), component(24), component(28)]
            })
            .collect()
    }

    #[test]
    fn empty_canvas_dummy_buffer_contains_three_valid_vertices() {
        let vertices = canvas_dummy_vertices();
        let bytes = encode_canvas_vertex_slice(&vertices).unwrap();

        assert_eq!(bytes.len(), CANVAS_VERTEX_STRIDE as usize * 3);
        assert!(vertices.iter().all(|vertex| {
            vertex.position.iter().all(|value| value.is_finite())
                && vertex
                    .color
                    .iter()
                    .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
                && vertex.tex_coord.iter().all(|value| value.is_finite())
        }));
    }

    #[test]
    fn mesh_cache_reuses_updates_and_grows_to_power_of_two() {
        assert_eq!(
            canvas_mesh_cache_action(3, 8, 3, 8).unwrap(),
            CanvasMeshCacheAction::Reuse
        );
        assert_eq!(
            canvas_mesh_cache_action(3, 8, 4, 3).unwrap(),
            CanvasMeshCacheAction::Upload
        );
        assert_eq!(
            canvas_mesh_cache_action(4, 8, 5, 9).unwrap(),
            CanvasMeshCacheAction::Reallocate(16)
        );
        assert_eq!(
            canvas_mesh_cache_action(5, 16, 6, 3).unwrap(),
            CanvasMeshCacheAction::Upload
        );
    }

    #[test]
    fn glyph_atlas_reset_discards_history_and_restarts_shelf() {
        let table = ResourceTable::new();
        let mut atlas = test_glyph_atlas(&table, 3);
        let first = atlas
            .allocate(
                AtlasEntryKind::Glyph,
                GLYPH_ATLAS_SIZE - 2 * GLYPH_ATLAS_PADDING,
                10,
            )
            .unwrap();
        let second = atlas.allocate(AtlasEntryKind::Glyph, 8, 6).unwrap();
        // One empty texel around each, shared between them. The first texel of
        // all is the white one for shapes.
        assert_eq!((first.x, first.y), (1, 2));
        assert_eq!((second.x, second.y), (1, 13));
        atlas.entries.push(GlyphTexture {
            key: GlyphRasterKey {
                glyph_id: 'A' as u16,
                subpixel_x: 0,
                scale_bits: 16.0_f32.to_bits(),
                font_stack_id: 1,
                font_slot: 0,
            },
            x: second.x,
            y: second.y,
            width: second.width,
            height: second.height,
            upload_state: TextureUploadState::Uploaded,
        });

        atlas.reset(4);

        assert!(atlas.entries.is_empty());
        assert!(atlas.icon_entries.is_empty());
        assert_eq!(atlas.cursor_x, 1);
        assert_eq!(atlas.cursor_y, 0);
        assert_eq!(atlas.row_height, 1);
        assert!(!atlas.has_white);
        assert_eq!(atlas.used_frame, 4);
    }

    #[test]
    fn glyph_atlas_cache_prefers_current_page_with_room() {
        let table = ResourceTable::new();
        let active = test_glyph_atlas(&table, 7);
        let stale = test_glyph_atlas(&table, 6);

        assert_eq!(
            glyph_atlas_cache_action(&[active, stale], 7, AtlasEntryKind::Glyph, 16, 16, 2,),
            Some(GlyphAtlasCacheAction::Append(0))
        );
    }

    #[test]
    fn glyph_atlas_cache_recycles_only_a_page_unused_by_current_frame() {
        let table = ResourceTable::new();
        let mut active = test_glyph_atlas(&table, 7);
        let stale = test_glyph_atlas(&table, 6);
        fill_atlas_shelf(&mut active);

        assert_eq!(
            glyph_atlas_cache_action(&[active, stale], 7, AtlasEntryKind::Glyph, 16, 16, 2,),
            Some(GlyphAtlasCacheAction::Recycle(1))
        );
    }

    #[test]
    fn glyph_atlas_cache_creates_a_page_before_rejecting_current_frame() {
        let table = ResourceTable::new();
        let mut active = test_glyph_atlas(&table, 7);
        fill_atlas_shelf(&mut active);

        assert_eq!(
            glyph_atlas_cache_action(&[active], 7, AtlasEntryKind::Glyph, 16, 16, 2,),
            Some(GlyphAtlasCacheAction::Create)
        );
    }

    #[test]
    fn glyph_atlas_cache_rejects_only_when_all_current_pages_are_full() {
        let table = ResourceTable::new();
        let mut first = test_glyph_atlas(&table, 7);
        let mut second = test_glyph_atlas(&table, 7);
        fill_atlas_shelf(&mut first);
        fill_atlas_shelf(&mut second);

        assert_eq!(
            glyph_atlas_cache_action(&[first, second], 7, AtlasEntryKind::Glyph, 16, 16, 2,),
            None
        );
    }

    #[test]
    fn depth_support_is_required_only_for_opted_in_frames() {
        assert_eq!(validate_depth_support(false, false), Ok(()));
        assert_eq!(
            validate_depth_support(true, false),
            Err(Error::DepthUnsupported)
        );
        assert_eq!(validate_depth_support(true, true), Ok(()));
    }

    #[test]
    fn canvas_target_composite_preserves_vertical_orientation() {
        assert_eq!(CANVAS_TARGET_TEX_COORDS[0], [0.0, 0.0]);
        assert_eq!(CANVAS_TARGET_TEX_COORDS[1], [1.0, 0.0]);
        assert_eq!(CANVAS_TARGET_TEX_COORDS[2], [1.0, 1.0]);
        assert_eq!(CANVAS_TARGET_TEX_COORDS[3], [0.0, 1.0]);
    }

    #[test]
    fn changing_raster_buffer_dimensions_do_not_exhaust_historical_texture_slots() {
        let mut encoder = SgfxPaintEncoder::new(256, 256, false).unwrap();
        for height in 1..=256 {
            // Gallery images and retained layer buffers may change dimensions
            // without changing the window. Every frame here owns just one image.
            let image = Buffer::from_dimensions(256, height);
            let mut paint = PaintContext::new();
            paint.draw_buffer_ref(Rect::from_xywh(0., 0., 256., 256.), &image);
            let mut executor = RecordingExecutor::default();
            encoder
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    &paint,
                    UiColor::BLACK,
                    1_000,
                    &[(0, 0, 256, 256)],
                )
                .unwrap_or_else(|error| {
                    panic!("A frame with one {height}-pixel image failed: {error:?}")
                });
            assert!(encoder.buffer_textures.len() <= MAX_BUFFER_TEXTURES);
            assert_eq!(executor.draw_vertices, [6]);
        }
    }

    #[test]
    fn buffer_rect_scales_destination_independently_from_source_dpi_and_reuses_upload() {
        let image = Buffer::from_dimensions(320, 240);
        let mut paint = PaintContext::new();
        paint.draw_buffer_rect_ref(
            Rect::from_xywh(10.0, 10.0, 100.0, 80.0),
            Rect::from_xywh(40.0, 0.0, 240.0, 240.0),
            &image,
            1.0,
        );
        let mut encoder = SgfxPaintEncoder::new(800, 600, false).unwrap();
        let bounds = PixelBounds {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        };
        let frame = encoder.lower_once(&paint, 2000, bounds).unwrap();
        let floats: Vec<_> = frame
            .vertex_bytes
            .chunks_exact(PAINT_VERTEX_STRIDE as usize)
            .take(6)
            .map(|vertex| {
                (
                    f32::from_le_bytes(vertex[0..4].try_into().unwrap()),
                    f32::from_le_bytes(vertex[4..8].try_into().unwrap()),
                    f32::from_le_bytes(vertex[32..36].try_into().unwrap()),
                    f32::from_le_bytes(vertex[36..40].try_into().unwrap()),
                )
            })
            .collect();
        assert_eq!(
            floats.iter().map(|v| v.0).fold(f32::INFINITY, f32::min),
            20.0
        );
        assert_eq!(
            floats.iter().map(|v| v.0).fold(f32::NEG_INFINITY, f32::max),
            220.0
        );
        assert_eq!(
            floats.iter().map(|v| v.1).fold(f32::NEG_INFINITY, f32::max),
            180.0
        );
        let texture = &encoder.buffer_textures[0];
        let expected_u = 280.0 / texture.capacity_width as f32;
        let expected_v = 240.0 / texture.capacity_height as f32;
        assert!((floats.iter().map(|v| v.2).fold(0.0, f32::max) - expected_u).abs() < 0.0001);
        assert!((floats.iter().map(|v| v.3).fold(0.0, f32::max) - expected_v).abs() < 0.0001);
        encoder.commit_texture_uploads(&frame);
        let warm = encoder.lower_once(&paint, 2000, bounds).unwrap();
        assert!(
            warm.uploads.is_empty(),
            "Unchanged source was uploaded again"
        );
    }

    #[test]
    fn buffer_texture_pool_accepts_128_live_images_and_rejects_129() {
        let images = (0..MAX_BUFFER_TEXTURES + 1)
            .map(|_| Buffer::from_dimensions(4, 4))
            .collect::<Vec<_>>();
        let mut encoder = SgfxPaintEncoder::new(8, 8, false).unwrap();
        let mut paint = PaintContext::new();
        for image in &images[..MAX_BUFFER_TEXTURES] {
            paint.draw_buffer_ref(Rect::from_xywh(0., 0., 4., 4.), image);
        }
        let mut accepted = RecordingExecutor::default();
        encoder
            .encode_frame(
                &mut accepted,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            )
            .unwrap();
        assert_eq!(encoder.buffer_textures.len(), MAX_BUFFER_TEXTURES);
        assert_eq!(
            accepted
                .draw_vertices
                .iter()
                .filter(|&&count| count == 6)
                .count(),
            MAX_BUFFER_TEXTURES
        );

        paint.draw_buffer_ref(
            Rect::from_xywh(0., 0., 4., 4.),
            &images[MAX_BUFFER_TEXTURES],
        );
        let mut rejected = RecordingExecutor::default();
        assert!(matches!(
            encoder.encode_frame(
                &mut rejected,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            ),
            Err(FrameError::Lowering(Error::FrameTooComplex))
        ));
        assert!(rejected.command_kinds.is_empty());
        assert_eq!(encoder.buffer_textures.len(), MAX_BUFFER_TEXTURES);
    }

    #[test]
    fn shared_images_survive_offscreen_frames_without_reupload() {
        let images = [
            Arc::new(Buffer::from_dimensions(8, 8)),
            Arc::new(Buffer::from_dimensions(8, 8)),
        ];
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();
        for (frame, index) in [0, 1, 0, 1, 0].into_iter().enumerate() {
            let mut paint = PaintContext::new();
            paint.draw_buffer_rect_shared(
                Rect::from_xywh(0., 0., 8., 8.),
                Rect::from_xywh(0., 0., 8., 8.),
                Arc::clone(&images[index]),
                1.,
            );
            let mut executor = RecordingExecutor::default();
            encoder
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    &paint,
                    UiColor::BLACK,
                    1000,
                    &[(0, 0, 16, 16)],
                )
                .unwrap();
            let uploads = executor
                .command_kinds
                .iter()
                .flatten()
                .filter(|&&kind| kind == "write-texture")
                .count();
            assert_eq!(
                uploads,
                usize::from(frame < 2),
                "a live image returning to view must retain its GPU pixels"
            );
        }
        assert_eq!(encoder.buffer_textures.len(), 2);
        assert_eq!(
            Arc::strong_count(&images[0]),
            1,
            "the GPU cache must not keep CPU images alive"
        );
        drop(images);
        encoder.advance_frame_serial();
        let replacement = Buffer::from_dimensions(8, 8);
        encoder.buffer_texture(&replacement).unwrap();
        assert_eq!(
            encoder.buffer_textures.len(),
            2,
            "dropped images make their slots reusable"
        );
    }

    #[test]
    fn shared_images_recycle_oldest_live_slot_at_capacity() {
        let images: Vec<_> = (0..MAX_BUFFER_TEXTURES)
            .map(|_| Arc::new(Buffer::from_dimensions(4, 4)))
            .collect();
        let mut encoder = SgfxPaintEncoder::new(8, 8, false).unwrap();
        for image in &images {
            let mut paint = PaintContext::new();
            paint.draw_buffer_rect_shared(
                Rect::from_xywh(0., 0., 4., 4.),
                Rect::from_xywh(0., 0., 4., 4.),
                Arc::clone(image),
                1.,
            );
            encoder
                .encode_frame(
                    &mut RecordingExecutor::default(),
                    0,
                    None,
                    &paint,
                    UiColor::BLACK,
                    1000,
                    &[(0, 0, 8, 8)],
                )
                .unwrap();
        }
        let oldest = encoder.buffer_textures[0].texture;
        encoder.advance_frame_serial();
        let replacement = Buffer::from_dimensions(4, 4);
        assert_eq!(encoder.buffer_texture(&replacement).unwrap().0, oldest);
        assert_eq!(encoder.buffer_textures.len(), MAX_BUFFER_TEXTURES);
        assert!(encoder.buffer_texture_slot(&images[1]).is_some());
    }

    #[test]
    fn buffer_texture_reuse_selects_the_smallest_unused_capacity() {
        let small = Buffer::from_dimensions(17, 17);
        let large = Buffer::from_dimensions(33, 33);
        let mut encoder = SgfxPaintEncoder::new(64, 64, false).unwrap();
        encoder.advance_frame_serial();
        let small_texture = encoder.buffer_texture(&small).unwrap().0;
        let large_texture = encoder.buffer_texture(&large).unwrap().0;
        assert_ne!(small_texture, large_texture);
        encoder.advance_frame_serial();
        let replacement = Buffer::from_dimensions(12, 12);
        assert_eq!(
            encoder.buffer_texture(&replacement).unwrap().0,
            small_texture
        );
        // That slot is now occupied in this frame; another image uses the
        // larger capacity instead of overwriting a draw already being encoded.
        let second = Buffer::from_dimensions(12, 12);
        assert_eq!(encoder.buffer_texture(&second).unwrap().0, large_texture);
        assert_eq!(encoder.buffer_textures.len(), 2);
    }

    #[test]
    fn reused_buffer_uvs_and_linear_edges_ignore_stale_capacity_pixels() {
        let mut encoder = SgfxPaintEncoder::new(32, 32, false).unwrap();
        encoder.advance_frame_serial();
        let old = Buffer::from_dimensions(8, 8);
        let old_texture = encoder.buffer_texture(&old).unwrap().0;
        encoder.advance_frame_serial();
        let mut image = Buffer::from_dimensions(3, 2);
        for (index, pixel) in [
            0xff010203, 0xff111213, 0xff212223, 0xff313233, 0xff414243, 0xff515253,
        ]
        .into_iter()
        .enumerate()
        {
            image.set_pixel(index as u32 % 3, index as u32 / 3, pixel);
        }
        let mut tessellator =
            Tessellator::new(1_000, 32, 32, FloatRect::new(0., 0., 32., 32.)).unwrap();
        let mut mappings = Vec::new();
        let (geometry, texture, uploads) = encoder
            .lower_buffer(
                &mut tessellator,
                &mut mappings,
                &image,
                FloatRect::new(1., 0., 2., 2.),
                FloatRect::new(0., 0., 20., 20.),
            )
            .unwrap()
            .unwrap();
        assert_eq!(texture, old_texture);
        assert_eq!(encoder.buffer_textures.len(), 1);
        let vertices = &tessellator.vertices()[geometry.first_vertex as usize..]
            [..geometry.vertex_count as usize];
        let min_u = vertices
            .iter()
            .map(|v| v.tex_coord[0])
            .fold(f32::INFINITY, f32::min);
        let max_u = vertices.iter().map(|v| v.tex_coord[0]).fold(0., f32::max);
        let max_v = vertices.iter().map(|v| v.tex_coord[1]).fold(0., f32::max);
        assert_eq!((min_u, max_u, max_v), (1. / 8., 3. / 8., 2. / 8.));
        assert_eq!(uploads.len(), 3);
        assert_eq!((uploads[0].width, uploads[0].height), (3, 2));
        let right = &uploads[1];
        assert_eq!((right.x, right.y, right.width, right.height), (3, 0, 1, 2));
        assert_eq!(
            right.bytes.as_slice(),
            &[0x23, 0x22, 0x21, 0xff, 0x53, 0x52, 0x51, 0xff]
        );
        let bottom = &uploads[2];
        assert_eq!(
            (bottom.x, bottom.y, bottom.width, bottom.height),
            (0, 2, 4, 1)
        );
        assert_eq!(
            bottom.bytes.as_slice(),
            &[
                0x33, 0x32, 0x31, 0xff, 0x43, 0x42, 0x41, 0xff, 0x53, 0x52, 0x51, 0xff, 0x53, 0x52,
                0x51, 0xff
            ]
        );
        // At the normalized right/bottom UV, bilinear sampling touches the
        // original corner and its three duplicates, all from this new image.
        assert_eq!(
            &right.bytes.as_slice()[4..],
            &bottom.bytes.as_slice()[8..12]
        );
        assert_eq!(
            &bottom.bytes.as_slice()[8..12],
            &bottom.bytes.as_slice()[12..]
        );
        let (_, repeated_texture, repeated_uploads) = encoder
            .lower_buffer(
                &mut tessellator,
                &mut mappings,
                &image,
                FloatRect::new(0., 0., 3., 2.),
                FloatRect::new(0., 0., 3., 2.),
            )
            .unwrap()
            .unwrap();
        assert_eq!(repeated_texture, texture);
        assert!(repeated_uploads.is_empty());
    }

    #[test]
    fn failed_padded_buffer_upload_retries_image_and_edge_guards() {
        let buffer = Buffer::from_dimensions(3, 3);
        let mut paint = PaintContext::new();
        paint.draw_buffer_ref(Rect::from_xywh(0., 0., 3., 3.), &buffer);
        let mut encoder = SgfxPaintEncoder::new(8, 8, false).unwrap();
        let mut executor = FailOnceExecutor {
            fail_next: true,
            texture_write_counts: Vec::new(),
        };
        assert!(matches!(
            encoder.encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            ),
            Err(FrameError::Execution("injected upload failure"))
        ));
        for _ in 0..2 {
            encoder
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    &paint,
                    UiColor::BLACK,
                    1_000,
                    &[(0, 0, 8, 8)],
                )
                .unwrap();
        }
        assert_eq!(executor.texture_write_counts, [3, 3, 0, 0]);
    }

    #[test]
    fn clear_placeholder_is_only_submitted_for_empty_damage() {
        let mut paint = PaintContext::new();
        paint.push_clip(Rect::from_xywh(0., 0., 8., 8.));
        paint.fill_rect(Rect::from_xywh(0., 0., 8., 8.), UiColor::WHITE);
        paint.pop_clip();
        let mut encoder = SgfxPaintEncoder::new(16, 8, false).unwrap();
        let mut executor = RecordingExecutor::default();
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8), (8, 0, 8, 8)],
            )
            .unwrap();
        // The visible quad stays a six-vertex draw. The other damaged region
        // still gets a valid clear pass, without submitting an extra draw for
        // the region that already contains paint.
        assert_eq!(executor.draw_vertices, [6, 3]);
        assert_eq!(executor.render_areas.len(), 2);
        assert_eq!(executor.command_kinds.len(), 1);
    }

    #[test]
    fn frame_vertex_limit_reserves_the_mandatory_clear_draw() {
        let mut paint = PaintContext::new();
        let content_vertices = ((MAX_FRAME_VERTICES - 3) / 6) * 6;
        for _ in 0..content_vertices / 6 {
            paint.fill_rect(Rect::from_xywh(0., 0., 8., 8.), UiColor::WHITE);
        }
        let mut encoder = SgfxPaintEncoder::new(8, 8, false).unwrap();
        let mut executor = RecordingExecutor::default();
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            )
            .unwrap();
        assert_eq!(executor.draw_vertices, [content_vertices as u32]);

        paint.fill_rect(Rect::from_xywh(0., 0., 8., 8.), UiColor::WHITE);
        let mut rejected = RecordingExecutor::default();
        assert!(matches!(
            encoder.encode_frame(
                &mut rejected,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            ),
            Err(FrameError::Lowering(Error::FrameTooComplex))
        ));
        assert!(rejected.command_kinds.is_empty());
        let reason = |encoder: &SgfxPaintEncoder, error| {
            encoder.failure_reason(&FrameError::<Error>::Lowering(error))
        };
        let message = reason(&encoder, Error::FrameTooComplex);
        assert!(message.contains("vertices, limit 196608"), "{message}");
        assert!(!reason(&encoder, Error::InvalidFrame).contains("limit"));

        // A lighter frame is fine again, text of the rejected one included.
        paint.clear();
        paint.fill_rect(Rect::from_xywh(0., 0., 8., 8.), UiColor::WHITE);
        encoder.discard_frame();
        let mut next = RecordingExecutor::default();
        encoder
            .encode_frame(
                &mut next,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            )
            .unwrap();
        assert_eq!(next.draw_vertices, [6]);
        assert!(!reason(&encoder, Error::FrameTooComplex).contains("limit 196608"));
    }

    #[test]
    fn text_of_a_rejected_frame_is_uploaded_by_the_next_one() {
        let text = |paint: &mut PaintContext<'_>| {
            let origin = scarlet_ui_core::geometry::Point::new(2., 20.);
            paint.draw_text(origin, "Text", UiColor::BLACK, 14.);
        };
        let encode = |encoder: &mut SgfxPaintEncoder, paint: &PaintContext<'_>| {
            let mut executor = FailOnceExecutor {
                fail_next: false,
                texture_write_counts: Vec::new(),
            };
            let result = encoder.encode_frame(
                &mut executor,
                0,
                None,
                paint,
                UiColor::WHITE,
                1_000,
                &[(0, 0, 64, 32)],
            );
            (result.is_ok(), executor.texture_write_counts)
        };
        let mut encoder = SgfxPaintEncoder::new(64, 32, false).unwrap();
        let mut heavy = PaintContext::new();
        text(&mut heavy);
        for _ in 0..=MAX_FRAME_VERTICES / 6 {
            heavy.fill_rect(Rect::from_xywh(0., 0., 8., 8.), UiColor::WHITE);
        }
        assert!(!encode(&mut encoder, &heavy).0);
        encoder.discard_frame();

        let mut light = PaintContext::new();
        text(&mut light);
        let mut fresh = SgfxPaintEncoder::new(64, 32, false).unwrap();
        let expected = encode(&mut fresh, &light);
        assert!(expected.1.iter().sum::<usize>() > 0);
        assert_eq!(encode(&mut encoder, &light), expected);
    }

    #[test]
    fn presentation_target_count_is_configurable() {
        let encoder = SgfxPaintEncoder::with_target_count(64, 32, false, 3).unwrap();
        assert!(encoder.target_texture(0).is_some());
        assert!(encoder.target_texture(1).is_some());
        assert!(encoder.target_texture(2).is_some());
        assert!(encoder.target_texture(3).is_none());
        assert!(SgfxPaintEncoder::with_target_count(64, 32, false, 0).is_err());
    }

    #[test]
    fn vertical_gradient_lowers_to_banded_solid_draws() {
        let mut paint = PaintContext::new();
        paint.fill_vertical_gradient_rounded_rect(
            Rect::from_xywh(8.0, 8.0, 96.0, 32.0),
            6.0,
            UiColor::WHITE,
            UiColor::BLACK,
        );
        let mut encoder = SgfxPaintEncoder::new(128, 64, false).unwrap();
        let frame = encoder
            .lower_once(
                &paint,
                1_000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 128,
                    height: 64,
                },
            )
            .unwrap();

        assert_eq!(frame.draws.len(), 2);
        assert!(frame.draws[0].source == DrawSource::Solid);
        assert!(frame.draws[1].source == DrawSource::ClearOnly);
        let colors = encoded_paint_colors(&frame.vertex_bytes);
        let opaque_red = colors
            .iter()
            .filter(|color| color[3] > 0.99)
            .map(|color| color[0])
            .collect::<Vec<_>>();
        assert!(opaque_red.first().unwrap() > opaque_red.last().unwrap());
    }

    #[test]
    fn rounded_shadow_lowers_to_weighted_blur_layers() {
        let mut paint = PaintContext::new();
        paint.draw_rounded_rect_shadow(
            Rect::from_xywh(24.0, 20.0, 72.0, 32.0),
            8.0,
            Offset::new(0.0, 3.0),
            10.0,
            0.0,
            UiColor::rgba(0, 0, 0, 48),
        );
        let mut encoder = SgfxPaintEncoder::new(128, 80, false).unwrap();
        let frame = encoder
            .lower_once(
                &paint,
                1_000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 128,
                    height: 80,
                },
            )
            .unwrap();

        assert_eq!(frame.draws.len(), 2);
        assert!(frame.draws[0].source == DrawSource::Solid);
        assert!(frame.draws[1].source == DrawSource::ClearOnly);
        let alphas = encoded_paint_colors(&encoder.optical_cache.pending_bytes())
            .into_iter()
            .map(|color| color[3])
            .filter(|alpha| *alpha > 0.0)
            .collect::<Vec<_>>();
        let minimum = alphas.iter().copied().fold(f32::INFINITY, f32::min);
        let maximum = alphas.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(minimum < maximum);
    }

    #[test]
    fn differently_colored_masks_share_one_vertex_colored_draw() {
        let mut paint = PaintContext::new();
        paint.draw_icon(
            Rect::from_xywh(4.0, 4.0, 16.0, 16.0),
            ALL_ICONS[0],
            IconStyle::default(),
            UiColor::WHITE,
        );
        paint.draw_icon(
            Rect::from_xywh(24.0, 4.0, 16.0, 16.0),
            ALL_ICONS[0],
            IconStyle::default(),
            UiColor::BLACK,
        );
        let mut encoder = SgfxPaintEncoder::new(64, 32, false).unwrap();
        let frame = encoder
            .lower_once(
                &paint,
                1_000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 32,
                },
            )
            .unwrap();

        assert_eq!(
            frame
                .draws
                .iter()
                .filter(|draw| matches!(draw.source, DrawSource::Glyph(_)))
                .count(),
            1
        );
        let colors = encoded_paint_colors(&frame.vertex_bytes);
        assert!(colors.iter().any(|color| color == &[1.0, 1.0, 1.0, 1.0]));
        assert!(colors.iter().any(|color| color == &[0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn retained_bgra_pool_alternates_without_reimport_and_retires_after_owner_drop() {
        #[derive(Debug)]
        struct Image;
        let source_a = Arc::new(Image);
        let a = SgfxTexture::external_bgra8(16, 16, source_a.clone());
        let b = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();
        let mut slots = [None, None];
        for frame in 0..32 {
            let index = frame % 2;
            let texture = if index == 0 { &a } else { &b };
            let mut paint = PaintContext::new();
            texture.paint(&mut paint, Rect::from_xywh(0.0, 0.0, 16.0, 16.0));
            assert!(encoder.unused_external_textures(&paint).is_empty());
            let pending = encoder.prepare_external_textures(&paint).unwrap();
            if frame < 2 {
                assert_eq!(pending.len(), 1);
                slots[index] = Some(pending[0].texture());
                encoder
                    .mark_external_texture_bound(pending[0].texture())
                    .unwrap();
            } else {
                assert!(
                    pending.is_empty(),
                    "retained image must not be imported again"
                );
            }
            assert!(encoder.canvas_targets.is_empty());
        }
        assert_ne!(slots[0], slots[1]);
        assert_eq!(encoder.canvas_textures.len(), 2);
        let old_wrapper = Arc::downgrade(&a);
        assert_eq!(old_wrapper.strong_count(), 2); // Producer plus cache, with no hidden wrapper clone.
        drop(a);
        assert_eq!(old_wrapper.strong_count(), 1);
        // Keeping another platform payload owner must not pin a dead texture wrapper.
        assert!(Arc::strong_count(&source_a) > 1);
        let mut paint = PaintContext::new();
        b.paint(&mut paint, Rect::from_xywh(0.0, 0.0, 16.0, 16.0));
        let retired = encoder.unused_external_textures(&paint);
        assert_eq!(retired, alloc::vec![(slots[0].unwrap(), true)]);
        encoder.retire_external_texture(retired[0].0).unwrap();
        assert!(old_wrapper.upgrade().is_none());
        assert_eq!(Arc::strong_count(&source_a), 1);
        assert_eq!(encoder.canvas_textures.len(), 1);
    }

    #[test]
    fn inactive_nv12_retires_even_with_outside_texture_owner() {
        #[derive(Debug)]
        struct Image;
        let texture = SgfxTexture::external_nv12(16, 16, Arc::new(Image));
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();
        let slot = {
            let mut paint = PaintContext::new();
            texture.paint(&mut paint, Rect::from_xywh(0.0, 0.0, 16.0, 16.0));
            let pending = encoder.prepare_external_textures(&paint).unwrap();
            let slot = pending[0].texture();
            encoder.mark_external_texture_bound(slot).unwrap();
            slot
        };
        assert_eq!(Arc::strong_count(&texture), 2);
        assert_eq!(
            encoder.unused_external_textures(&PaintContext::new()),
            alloc::vec![(slot, true)]
        );
        encoder.retire_external_texture(slot).unwrap();
        assert_eq!(Arc::strong_count(&texture), 1);
    }

    #[test]
    fn streaming_nv12_recycles_external_slot_and_releases_old_source() {
        #[derive(Debug)]
        struct Image;
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();
        let mut first = None;
        let mut previous = None;
        for _ in 0..2048 {
            let source = Arc::new(Image);
            let texture = SgfxTexture::external_nv12(16, 16, source.clone());
            let mut paint = PaintContext::new();
            texture.paint(&mut paint, Rect::from_xywh(0.0, 0.0, 16.0, 16.0));
            for (slot, bound) in encoder.unused_external_textures(&paint) {
                assert!(bound);
                // Platform retirement is a precondition of this cache operation.
                encoder.retire_external_texture(slot).unwrap();
            }
            if let Some(old) = previous.take() {
                assert_eq!(Arc::strong_count(&old), 1);
            }
            let pending = encoder.prepare_external_textures(&paint).unwrap();
            assert_eq!(pending.len(), 1);
            let slot = pending[0].texture();
            if let Some(first) = first {
                assert_eq!(slot, first);
            } else {
                first = Some(slot);
            }
            encoder.mark_external_texture_bound(slot).unwrap();
            assert_eq!(encoder.canvas_textures.len(), 1);
            previous = Some(source);
        }
    }

    #[test]
    fn external_canvas_texture_requires_one_platform_import() {
        #[derive(Debug)]
        struct ExternalImage;

        let texture = SgfxTexture::external_bgra8(16, 16, Arc::new(ExternalImage));
        let mesh = SgfxMesh::new(alloc::vec![
            SgfxCanvasVertex::new([-1.0, -1.0, 0.0, 1.0], [1.0; 4]),
            SgfxCanvasVertex::new([1.0, -1.0, 0.0, 1.0], [1.0; 4]),
            SgfxCanvasVertex::new([0.0, 1.0, 0.0, 1.0], [1.0; 4]),
        ]);
        let frame = Arc::new(
            SgfxCanvasFrame::new(1, UiColor::BLACK)
                .draw(SgfxCanvasDraw::new(mesh, Transform::identity().columns()).texture(texture)),
        );
        let mut paint = PaintContext::new();
        paint.draw_extension(
            Rect::from_xywh(0.0, 0.0, 16.0, 16.0),
            Arc::new(SgfxCanvasPaint {
                handle: crate::canvas::SgfxCanvasHandle::new(),
                frame,
            }),
        );
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();

        let pending = encoder.prepare_external_textures(&paint).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].source().as_any().is::<ExternalImage>());
        encoder
            .mark_external_texture_bound(pending[0].texture())
            .unwrap();
        assert!(
            encoder
                .prepare_external_textures(&paint)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn unbound_images_leave_no_trace_in_the_cache() {
        #[derive(Debug)]
        struct Image;
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();
        let mut executor = RecordingExecutor::default();
        // A video that hands over a new image for every frame.
        for _ in 0..MAX_CANVAS_TEXTURES * 2 {
            let texture = SgfxTexture::external_nv12(16, 16, Arc::new(Image));
            let mut paint = PaintContext::new();
            texture.paint(&mut paint, Rect::from_xywh(0.0, 0.0, 16.0, 16.0));
            encoder
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    &paint,
                    UiColor::BLACK,
                    1_000,
                    &[(0, 0, 16, 16)],
                )
                .unwrap();
        }
        assert!(encoder.canvas_textures.is_empty());
        let mut commands = executor.command_kinds.iter().flatten();
        assert!(!commands.any(|kind| *kind == "set-texture"));
    }

    #[test]
    fn canvas_passes_do_not_count_draws_with_an_unbound_texture() {
        #[derive(Debug)]
        struct Image;
        let external = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let mesh = SgfxMesh::new(triangle(0.0));
        let kept = SgfxCanvasDraw::new(Arc::clone(&mesh), Transform::identity().columns());
        let left_out = kept.clone().texture(external);
        let render = |frame: &SgfxCanvasFrame| {
            let mut encoder = SgfxPaintEncoder::new(32, 32, true).unwrap();
            let target = encoder.canvas_target(1, 32, 32, true).unwrap();
            let mut executor = RecordingExecutor::default();
            encoder.render_canvas(&mut executor, target, frame).unwrap();
            (executor.command_kinds, executor.draw_vertices)
        };
        for count in [0, 1, MAX_CANVAS_DRAWS / 2] {
            let mut alone = SgfxCanvasFrame::new(1, UiColor::BLACK).depth_tested();
            let mut mixed = alone.clone().draw(left_out.clone());
            for _ in 0..count {
                alone = alone.draw(kept.clone());
                mixed = mixed.draw(kept.clone());
                if mixed.draw_count() < MAX_CANVAS_DRAWS {
                    mixed = mixed.draw(left_out.clone());
                }
            }
            assert!(render(&mixed) == render(&alone), "{count} draws");
        }
    }

    #[test]
    fn a_canvas_is_drawn_again_when_its_missing_texture_is_bound() {
        #[derive(Debug)]
        struct Image;
        let draw = |mesh| SgfxCanvasDraw::new(mesh, Transform::identity().columns());
        let frame = Arc::new(
            SgfxCanvasFrame::new(1, UiColor::BLACK)
                .draw(draw(SgfxMesh::new(triangle(0.0))))
                .draw(
                    draw(SgfxMesh::new(triangle(0.0).repeat(2)))
                        .texture(SgfxTexture::external_bgra8(16, 16, Arc::new(Image))),
                ),
        );
        let mut paint = PaintContext::new();
        paint.draw_extension(
            Rect::from_xywh(0.0, 0.0, 16.0, 16.0),
            Arc::new(SgfxCanvasPaint {
                handle: crate::canvas::SgfxCanvasHandle::new(),
                frame,
            }),
        );
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();
        let mut executor = RecordingExecutor::default();
        for _ in 0..2 {
            encoder
                .prepare_canvases(&mut executor, &paint, 1_000)
                .unwrap();
            assert_eq!(executor.draw_vertices, [3], "drawn once");
        }
        let pending = encoder.prepare_external_textures(&paint).unwrap();
        encoder
            .mark_external_texture_bound(pending[0].texture())
            .unwrap();
        for _ in 0..2 {
            encoder
                .prepare_canvases(&mut executor, &paint, 1_000)
                .unwrap();
            assert_eq!(executor.draw_vertices, [3, 3, 6], "drawn once more");
        }
    }

    #[test]
    fn canvas_raster_scale_expands_the_offscreen_target() {
        let frame = Arc::new(
            SgfxCanvasFrame::new(1, UiColor::BLACK)
                .raster_scale(2.0)
                .draw(SgfxCanvasDraw::new(
                    SgfxMesh::new(triangle(0.0)),
                    Transform::identity().columns(),
                )),
        );
        let mut paint = PaintContext::new();
        paint.draw_extension(
            Rect::from_xywh(0.0, 0.0, 16.0, 12.0),
            Arc::new(SgfxCanvasPaint {
                handle: crate::canvas::SgfxCanvasHandle::new(),
                frame,
            }),
        );
        let mut encoder = SgfxPaintEncoder::new(32, 24, false).unwrap();
        let mut executor = RecordingExecutor::default();

        encoder
            .prepare_canvases(&mut executor, &paint, 2_000)
            .unwrap();

        assert_eq!(encoder.canvas_targets.len(), 1);
        assert_eq!(encoder.canvas_targets[0].width, 64);
        assert_eq!(encoder.canvas_targets[0].height, 48);
    }

    #[test]
    fn external_gpu_surface_imports_once_and_skips_the_canvas_pass() {
        #[derive(Debug)]
        struct ExternalImage;

        let texture = SgfxTexture::external_bgra8(16, 16, Arc::new(ExternalImage));
        let mut paint = PaintContext::new();
        paint.draw_extension(
            Rect::from_xywh(2.0, 3.0, 12.0, 10.0),
            Arc::new(ExternalGpuSurfacePaint {
                texture,
                lease: None,
            }),
        );
        let mut encoder = SgfxPaintEncoder::new(16, 16, false).unwrap();

        let pending = encoder.prepare_external_textures(&paint).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].source().as_any().is::<ExternalImage>());
        encoder
            .mark_external_texture_bound(pending[0].texture())
            .unwrap();

        let mut executor = RecordingExecutor::default();
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 16, 16)],
            )
            .unwrap();

        assert!(encoder.canvas_targets.is_empty());
        assert_eq!(executor.command_kinds.len(), 1);
        assert_eq!(executor.draw_vertices, [6]);
        assert!(
            encoder
                .prepare_external_textures(&paint)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn mixed_paint_items_collapse_to_source_batches() {
        let image = Buffer::from_dimensions(2, 2);
        let mut paint = PaintContext::new();
        for index in 0..32 {
            let rect = Rect::from_xywh((index % 8) as f32 * 8.0, 0.0, 6.0, 6.0);
            let color = if index % 2 == 0 {
                UiColor::WHITE
            } else {
                UiColor::BLACK
            };
            paint.fill_rect(rect, color);
        }
        for index in 0..32 {
            let rect = Rect::from_xywh((index % 8) as f32 * 8.0, 8.0, 6.0, 6.0);
            let color = if index % 2 == 0 {
                UiColor::WHITE
            } else {
                UiColor::BLACK
            };
            paint.draw_icon(rect, ALL_ICONS[0], IconStyle::default(), color);
        }
        for index in 0..32 {
            let rect = Rect::from_xywh((index % 8) as f32 * 8.0, 16.0, 6.0, 6.0);
            paint.draw_buffer_ref(rect, &image);
        }

        let mut encoder = SgfxPaintEncoder::new(64, 32, false).unwrap();
        let frame = encoder
            .lower_once(
                &paint,
                1_000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 32,
                },
            )
            .unwrap();

        assert_eq!(frame.draws.len(), 4);
        assert!(frame.draws[0].source == DrawSource::Solid);
        assert!(matches!(frame.draws[1].source, DrawSource::Glyph(_)));
        assert!(matches!(frame.draws[2].source, DrawSource::Texture(_)));
        assert!(frame.draws[3].source == DrawSource::ClearOnly);
    }

    #[test]
    fn canvas_identity_churn_recycles_bounded_resources_and_preserves_live_recordings() {
        use crate::canvas::SgfxCanvasHandle;

        let mut encoder = SgfxPaintEncoder::new(128, 128, true).unwrap();
        let make_frame = |step: usize, depth| {
            Arc::new(
                SgfxCanvasFrame::new(1, UiColor::BLACK)
                    .with_depth(depth)
                    .draw(SgfxCanvasDraw::new(
                        SgfxMesh::with_handle(
                            SgfxMeshHandle::new(),
                            1,
                            triangle(step as f32).repeat(1 + step % 3),
                        ),
                        Transform::identity().columns(),
                    )),
            )
        };
        let mut recording = PaintContext::new();
        let live_handle = SgfxCanvasHandle::new();
        recording.draw_extension(
            Rect::from_xywh(0., 0., 32., 32.),
            Arc::new(SgfxCanvasPaint {
                handle: live_handle,
                frame: make_frame(0, true),
            }),
        );
        // Only the retained display list owns this otherwise offscreen canvas.
        let live = recording.into_display_list();
        let encode = |encoder: &mut SgfxPaintEncoder, paint: &PaintContext<'_>| {
            let mut executor = RecordingExecutor::default();
            encoder
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    paint,
                    UiColor::BLACK,
                    1000,
                    &[(0, 0, 128, 128)],
                )
                .unwrap();
            executor
        };
        let mut paint = PaintContext::new();
        paint.draw_display_list(Point::ZERO, live.clone());
        encode(&mut encoder, &paint);
        drop(paint);
        let live_texture = encoder.canvas_targets[0].texture;
        let live_depth = encoder.canvas_targets[0].depth;
        let live_buffer = encoder.canvas_meshes[0].buffer;
        let mut resources = None;
        for step in 0..600 {
            let mut recording = PaintContext::new();
            for row in 0..3 {
                recording.draw_extension(
                    Rect::from_xywh(0., row as f32 * 32., (32 + step % 3 * 16) as f32, 32.),
                    Arc::new(SgfxCanvasPaint {
                        handle: SgfxCanvasHandle::new(),
                        frame: make_frame(step, step % 2 == 0),
                    }),
                );
            }
            let mut nested = PaintContext::new();
            nested.draw_display_list(Point::ZERO, recording.into_display_list());
            let mut paint = PaintContext::new();
            paint.draw_display_list(Point::ZERO, nested.into_display_list());
            let executor = encode(&mut encoder, &paint);
            assert_eq!(
                executor.render_areas.len(),
                4,
                "all revision-1 replacements repaint"
            );
            assert_eq!(
                executor.buffer_write_sizes.len(),
                4,
                "all replacement meshes upload"
            );
            assert_eq!(encoder.canvas_targets[0].texture, live_texture);
            assert_eq!(encoder.canvas_targets[0].depth, live_depth);
            assert_eq!(encoder.canvas_meshes[0].buffer, live_buffer);
            assert_eq!(encoder.canvas_targets[0].handle_id, live_handle.id());
            assert!(encoder.canvas_targets.len() <= 7);
            assert!(encoder.canvas_meshes.len() <= 4);
            assert!(
                encoder.retained_meshes.is_empty(),
                "extensions must not cache stale texture IDs"
            );
            if step >= 8 {
                let current = (
                    encoder
                        .canvas_targets
                        .iter()
                        .map(|t| (t.texture, t.depth))
                        .collect::<Vec<_>>(),
                    encoder
                        .canvas_meshes
                        .iter()
                        .map(|m| m.buffer)
                        .collect::<Vec<_>>(),
                );
                if let Some(resources) = &resources {
                    assert_eq!(
                        &current, resources,
                        "resource IDs plateau after capacity warmup"
                    );
                } else {
                    resources = Some(current);
                }
            }
        }
        // Replaying the still-live recording needs no canvas pass or mesh upload.
        let mut paint = PaintContext::new();
        paint.draw_display_list(Point::ZERO, live);
        let executor = encode(&mut encoder, &paint);
        assert_eq!(executor.render_areas.len(), 1);
        assert_eq!(executor.buffer_write_sizes.len(), 1);
    }

    #[test]
    fn unchanged_canvas_refreshes_weak_source_before_recycling() {
        let handle = crate::canvas::SgfxCanvasHandle::new();
        let mut encoder = SgfxPaintEncoder::new(64, 64, false).unwrap();
        let prepare = |encoder: &mut SgfxPaintEncoder, handle, frame| {
            let mut paint = PaintContext::new();
            paint.draw_extension(
                Rect::from_xywh(0., 0., 32., 32.),
                Arc::new(SgfxCanvasPaint { handle, frame }),
            );
            let mut executor = RecordingExecutor::default();
            encoder
                .prepare_canvases(&mut executor, &paint, 1000)
                .unwrap();
            executor.render_areas.len()
        };
        let old = Arc::new(SgfxCanvasFrame::new(1, UiColor::BLACK));
        assert_eq!(prepare(&mut encoder, handle, old.clone()), 1);
        let replacement = Arc::new((*old).clone());
        drop(old);
        assert_eq!(prepare(&mut encoder, handle, replacement.clone()), 0);
        assert!(core::ptr::eq(
            encoder.canvas_targets[0].source.as_ptr(),
            Arc::as_ptr(&replacement)
        ));
        prepare(
            &mut encoder,
            crate::canvas::SgfxCanvasHandle::new(),
            Arc::new(SgfxCanvasFrame::new(1, UiColor::WHITE)),
        );
        assert_eq!(
            encoder.canvas_targets.len(),
            2,
            "live source cannot be recycled while offscreen"
        );
        assert_eq!(encoder.canvas_targets[0].handle_id, handle.id());
    }

    #[test]
    fn current_paint_protects_later_canvas_and_mesh_snapshots() {
        use crate::canvas::SgfxCanvasHandle;

        let mut encoder = SgfxPaintEncoder::new(64, 64, false).unwrap();
        let handle = SgfxCanvasHandle::new();
        let mesh_handle = SgfxMeshHandle::new();
        let frame = |revision| {
            Arc::new(
                SgfxCanvasFrame::new(revision, UiColor::BLACK).draw(SgfxCanvasDraw::new(
                    SgfxMesh::with_handle(mesh_handle, revision, triangle(0.)),
                    Transform::identity().columns(),
                )),
            )
        };
        let add = |paint: &mut PaintContext<'_>, handle, frame| {
            paint.draw_extension(
                Rect::from_xywh(0., 0., 32., 32.),
                Arc::new(SgfxCanvasPaint { handle, frame }),
            );
        };
        let mut old = PaintContext::new();
        add(&mut old, handle, frame(1));
        encoder
            .prepare_canvases(&mut RecordingExecutor::default(), &old, 1000)
            .unwrap();
        let texture = encoder.canvas_targets[0].texture;
        let buffer = encoder.canvas_meshes[0].buffer;
        drop(old);
        assert_eq!(encoder.canvas_targets[0].source.strong_count(), 0);
        assert_eq!(encoder.canvas_meshes[0].source.strong_count(), 0);
        let mut paint = PaintContext::new();
        add(
            &mut paint,
            SgfxCanvasHandle::new(),
            Arc::new(
                SgfxCanvasFrame::new(1, UiColor::WHITE).draw(SgfxCanvasDraw::new(
                    SgfxMesh::new(triangle(1.)),
                    Transform::identity().columns(),
                )),
            ),
        );
        add(&mut paint, handle, frame(2));
        encoder
            .prepare_canvases(&mut RecordingExecutor::default(), &paint, 1000)
            .unwrap();
        assert_eq!(encoder.canvas_targets.len(), 2);
        assert_eq!(encoder.canvas_meshes.len(), 2);
        assert_eq!(encoder.canvas_targets[0].handle_id, handle.id());
        assert_eq!(encoder.canvas_targets[0].texture, texture);
        assert_eq!(encoder.canvas_meshes[0].handle_id, mesh_handle.id());
        assert_eq!(encoder.canvas_meshes[0].buffer, buffer);
        assert_eq!(encoder.canvas_meshes[0].revision, 2);
    }

    #[test]
    fn canvas_recycling_preserves_depth_compatibility_and_current_frame_slots() {
        let mut encoder = SgfxPaintEncoder::new(64, 64, true).unwrap();
        let depth = encoder.canvas_target(1, 32, 32, true).unwrap();
        let color = encoder.canvas_target(2, 32, 32, false).unwrap();
        assert_ne!(depth, color);
        let texture = encoder.canvas_targets[depth].texture;
        let depth_texture = encoder.canvas_targets[depth].depth;
        assert_eq!(encoder.canvas_target(3, 16, 16, true).unwrap(), depth);
        assert_eq!(encoder.canvas_targets[depth].texture, texture);
        assert_eq!(encoder.canvas_targets[depth].depth, depth_texture);
        encoder.canvas_targets[depth].used_in_frame = true;
        assert_ne!(encoder.canvas_target(4, 16, 16, true).unwrap(), depth);

        let mesh = SgfxMesh::new(triangle(0.));
        let first = encoder.canvas_mesh(&mesh).unwrap();
        drop(mesh);
        let other = SgfxMesh::new(triangle(1.));
        assert_ne!(
            encoder.canvas_mesh(&other).unwrap(),
            first,
            "used slot stays protected even after its source expires"
        );
    }

    #[test]
    fn canvas_cache_limits_reject_live_overflow_without_eviction() {
        use crate::canvas::SgfxCanvasHandle;

        let mut encoder = SgfxPaintEncoder::new(64, 64, false).unwrap();
        let mut paint = PaintContext::new();
        for _ in 0..MAX_CANVASES {
            paint.draw_extension(
                Rect::from_xywh(0., 0., 32., 32.),
                Arc::new(SgfxCanvasPaint {
                    handle: SgfxCanvasHandle::new(),
                    frame: Arc::new(SgfxCanvasFrame::new(1, UiColor::BLACK)),
                }),
            );
        }
        encoder
            .prepare_canvases(&mut RecordingExecutor::default(), &paint, 1000)
            .unwrap();
        let textures: Vec<_> = encoder.canvas_targets.iter().map(|t| t.texture).collect();
        // Clear used flags; the retained paint's strong references still protect all slots.
        encoder
            .prepare_canvases(
                &mut RecordingExecutor::default(),
                &PaintContext::new(),
                1000,
            )
            .unwrap();
        assert!(matches!(
            encoder.canvas_target(SgfxCanvasHandle::new().id(), 32, 32, false),
            Err(Error::FrameTooComplex)
        ));
        assert_eq!(
            encoder
                .canvas_targets
                .iter()
                .map(|t| t.texture)
                .collect::<Vec<_>>(),
            textures
        );

        let meshes: Vec<_> = (0..MAX_CANVAS_MESHES)
            .map(|_| SgfxMesh::new(triangle(0.)))
            .collect();
        for mesh in &meshes {
            encoder.canvas_mesh(mesh).unwrap();
        }
        encoder
            .prepare_canvases(
                &mut RecordingExecutor::default(),
                &PaintContext::new(),
                1000,
            )
            .unwrap();
        assert!(matches!(
            encoder.canvas_mesh(&SgfxMesh::new(triangle(1.))),
            Err(Error::FrameTooComplex)
        ));
        assert_eq!(encoder.canvas_meshes.len(), MAX_CANVAS_MESHES);
    }

    #[test]
    fn recycled_canvas_capacity_preserves_oversampled_high_water_marks() {
        let mut encoder = SgfxPaintEncoder::new(64, 64, true).unwrap();
        let mut resources = None;
        for step in 0..500 {
            let (width, height) = if step % 2 == 0 { (96, 32) } else { (32, 96) };
            let index = encoder
                .canvas_target(step + 1, width, height, true)
                .unwrap();
            assert_eq!(index, 0);
            if step > 0 {
                let target = &encoder.canvas_targets[index];
                assert_eq!((target.capacity_width, target.capacity_height), (96, 96));
                let current = (target.texture, target.depth);
                if let Some(resources) = resources {
                    assert_eq!(current, resources);
                } else {
                    resources = Some(current);
                }
            }
        }
    }

    #[test]
    fn earlier_canvas_resize_preserves_later_current_paint_size() {
        let handle = crate::canvas::SgfxCanvasHandle::new();
        let frame = Arc::new(SgfxCanvasFrame::new(1, UiColor::BLACK));
        let mut encoder = SgfxPaintEncoder::new(128, 64, false).unwrap();
        let make_paint = |widths: &[f32]| {
            let mut paint = PaintContext::new();
            for &width in widths {
                paint.draw_extension(
                    Rect::from_xywh(0., 0., width, 32.),
                    Arc::new(SgfxCanvasPaint {
                        handle,
                        frame: frame.clone(),
                    }),
                );
            }
            paint
        };
        encoder
            .prepare_canvases(
                &mut RecordingExecutor::default(),
                &make_paint(&[32., 96.]),
                1000,
            )
            .unwrap();
        let original = encoder.canvas_targets[0].texture;
        let mut executor = RecordingExecutor::default();
        encoder
            .prepare_canvases(&mut executor, &make_paint(&[64., 32.]), 1000)
            .unwrap();
        assert_eq!(encoder.canvas_targets.len(), 2);
        assert_eq!(encoder.canvas_targets[0].texture, original);
        assert_eq!(encoder.canvas_targets[0].width, 32);
        assert_eq!(
            executor.render_areas.len(),
            1,
            "the later unchanged canvas must not need repainting"
        );
    }

    #[test]
    fn repeated_canvas_resizes_do_not_exhaust_target_slots() {
        let handles = [
            crate::canvas::SgfxCanvasHandle::new(),
            crate::canvas::SgfxCanvasHandle::new(),
            crate::canvas::SgfxCanvasHandle::new(),
        ];
        let frame = Arc::new(SgfxCanvasFrame::new(1, UiColor::BLACK));
        let mut encoder = SgfxPaintEncoder::new(1024, 256, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let mut textures = Vec::new();
        for step in 0..500 {
            let mut paint = PaintContext::new();
            for (row, handle) in handles.iter().copied().enumerate() {
                paint.draw_extension(
                    Rect::from_xywh(0.0, row as f32 * 84.0, 1000.0 - step as f32, 84.0),
                    Arc::new(SgfxCanvasPaint {
                        handle,
                        frame: Arc::clone(&frame),
                    }),
                );
            }
            encoder
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    &paint,
                    UiColor::BLACK,
                    1_000,
                    &[(0, 0, 1024, 256)],
                )
                .unwrap();
            assert_eq!(encoder.canvas_targets.len(), 3);
            let current: Vec<_> = encoder.canvas_targets.iter().map(|t| t.texture).collect();
            if step == 0 {
                textures = current;
            } else {
                assert_eq!(current, textures);
            }
            assert!(
                encoder
                    .canvas_targets
                    .iter()
                    .all(|t| t.width == 1000 - step)
            );
        }
    }

    #[test]
    fn canvas_capacity_is_bounded_by_the_presentation_extent() {
        let mut encoder = SgfxPaintEncoder::new(2244, 1564, true).unwrap();
        let index = encoder.canvas_target(1, 2196, 1358, true).unwrap();
        let target = &encoder.canvas_targets[index];
        assert_eq!(
            (target.capacity_width, target.capacity_height),
            (2244, 1564)
        );
        let texture = target.texture;
        assert_eq!(encoder.canvas_target(1, 2244, 1564, true).unwrap(), index);
        assert_eq!(encoder.canvas_targets[index].texture, texture);
        let index = encoder.canvas_target(2, 4488, 3128, true).unwrap();
        let target = &encoder.canvas_targets[index];
        assert_eq!(
            (target.capacity_width, target.capacity_height),
            (4488, 3128)
        );
    }

    #[test]
    fn canvas_capacity_grows_without_changing_existing_resource_definitions() {
        let mut encoder = SgfxPaintEncoder::new(128, 128, true).unwrap();
        let index = encoder.canvas_target(1, 33, 17, true).unwrap();
        let texture = encoder.canvas_targets[index].texture;
        let depth = encoder.canvas_targets[index].depth;
        assert_eq!(
            (
                encoder.canvas_targets[index].capacity_width,
                encoder.canvas_targets[index].capacity_height
            ),
            (64, 32)
        );
        let grown = encoder.canvas_target(1, 65, 10, true).unwrap();
        assert_eq!(grown, index);
        assert_eq!(encoder.canvas_targets.len(), 1);
        let target = &encoder.canvas_targets[grown];
        assert_eq!((target.capacity_width, target.capacity_height), (128, 32));
        assert_ne!(target.texture, texture);
        assert_ne!(target.depth, depth);
        // Prior submissions may still reference the immutable old definitions.
        assert!(encoder.table.texture_ref(texture).is_ok());
        assert!(encoder.table.texture_ref(depth.unwrap()).is_ok());
        assert!(matches!(
            encoder.canvas_target(1, 0, 10, true),
            Err(Error::InvalidFrame)
        ));
    }

    #[test]
    fn canvas_resize_invalidates_same_revision_and_crops_capacity_padding() {
        let handle = crate::canvas::SgfxCanvasHandle::new();
        let frame = Arc::new(SgfxCanvasFrame::new(1, UiColor::BLACK));
        let make_paint = |width, height| {
            let mut paint = PaintContext::new();
            paint.draw_extension(
                Rect::from_xywh(0.0, 0.0, width, height),
                Arc::new(SgfxCanvasPaint {
                    handle,
                    frame: Arc::clone(&frame),
                }),
            );
            paint
        };
        let mut encoder = SgfxPaintEncoder::new(64, 32, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let first = make_paint(60.0, 30.0);
        encoder
            .prepare_canvases(&mut executor, &first, 1_000)
            .unwrap();
        let texture = encoder.canvas_targets[0].texture;
        assert_eq!(executor.command_kinds.len(), 1);
        encoder
            .prepare_canvases(&mut executor, &first, 1_000)
            .unwrap();
        assert_eq!(executor.command_kinds.len(), 1);
        let resized = make_paint(50.0, 25.0);
        encoder
            .prepare_canvases(&mut executor, &resized, 1_000)
            .unwrap();
        assert_eq!(executor.command_kinds.len(), 2);
        assert_eq!(encoder.canvas_targets[0].texture, texture);
        let lowered = encoder
            .lower_once(
                &resized,
                1_000,
                PixelBounds {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 32,
                },
            )
            .unwrap();
        let maximum_uv = |offset| {
            lowered
                .vertex_bytes
                .chunks_exact(40)
                .map(|vertex| f32::from_le_bytes(vertex[offset..offset + 4].try_into().unwrap()))
                .fold(0.0, f32::max)
        };
        assert_eq!(maximum_uv(32), 50.0 / 64.0);
        assert_eq!(maximum_uv(36), 25.0 / 32.0);
    }

    #[test]
    fn shared_canvas_handle_preserves_multiple_sizes_in_the_same_frame() {
        let handle = crate::canvas::SgfxCanvasHandle::new();
        let frame = Arc::new(SgfxCanvasFrame::new(1, UiColor::BLACK));
        let mut encoder = SgfxPaintEncoder::new(256, 64, false).unwrap();
        let mut executor = RecordingExecutor::default();
        for step in 0..100 {
            let mut paint = PaintContext::new();
            for width in [100.0 - (step % 50) as f32, 150.0 - (step % 50) as f32] {
                paint.draw_extension(
                    Rect::from_xywh(0.0, 0.0, width, 32.0),
                    Arc::new(SgfxCanvasPaint {
                        handle,
                        frame: Arc::clone(&frame),
                    }),
                );
            }
            encoder
                .prepare_canvases(&mut executor, &paint, 1_000)
                .unwrap();
            assert_eq!(encoder.canvas_targets.len(), 2);
            let lowered = encoder
                .lower_once(
                    &paint,
                    1_000,
                    PixelBounds {
                        x: 0,
                        y: 0,
                        width: 256,
                        height: 64,
                    },
                )
                .unwrap();
            assert_eq!(
                lowered
                    .draws
                    .iter()
                    .filter(|draw| matches!(draw.source, DrawSource::Texture(_)))
                    .count(),
                2
            );
        }
    }

    #[test]
    fn canvas_capacity_padding_does_not_expand_the_draw_viewport() {
        for scale in [1_000, 2_000] {
            for depth in [false, true] {
                for has_draws in [false, true] {
                    let handle = crate::canvas::SgfxCanvasHandle::new();
                    let mut encoder = SgfxPaintEncoder::new(1024, 256, depth).unwrap();
                    for width in [300., 250., 340.] {
                        let mut frame = SgfxCanvasFrame::new(1, UiColor::BLACK);
                        if depth {
                            frame = frame.depth_tested();
                        }
                        if has_draws {
                            frame = frame.draw(SgfxCanvasDraw::new(
                                SgfxMesh::new(triangle(0.0)),
                                Transform::identity().columns(),
                            ));
                        }
                        let mut paint = PaintContext::new();
                        paint.draw_extension(
                            Rect::from_xywh(0., 0., width, 84.),
                            Arc::new(SgfxCanvasPaint {
                                handle,
                                frame: Arc::new(frame),
                            }),
                        );
                        let mut executor = RecordingExecutor::default();
                        encoder
                            .prepare_canvases(&mut executor, &paint, scale)
                            .unwrap();
                        let target = &encoder.canvas_targets[0];
                        let factor = scale as f32 / 1_000.;
                        assert_eq!(
                            executor.viewports,
                            [[0., 0., width * factor, 84. * factor, 0., 1.]]
                        );
                        assert_eq!(
                            executor.scissors,
                            [Some(
                                PixelRect::new(0, 0, target.width, target.height).unwrap()
                            )]
                        );
                        // Full-attachment clear permits depth-tested canvases on WGPU.
                        assert_eq!(
                            executor.render_areas,
                            [
                                PixelRect::new(0, 0, target.capacity_width, target.capacity_height)
                                    .unwrap()
                            ]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn damage_passes_share_one_submission_and_vertex_upload() {
        let mut encoder = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(Rect::from_xywh(0., 0., 200., 120.), 0., UiColor::RED);
        let areas = [
            (0, 0, 20, 120),
            (180, 0, 20, 120),
            (20, 0, 160, 2),
            (20, 118, 160, 2),
        ];
        encoder
            .encode_frame(&mut executor, 0, None, &paint, UiColor::WHITE, 1000, &areas)
            .unwrap();
        assert_eq!(executor.command_kinds.len(), 1);
        assert_eq!(executor.buffer_write_sizes.len(), 1);
        assert_eq!(
            executor
                .render_areas
                .iter()
                .map(|rect| [rect.x(), rect.y(), rect.width(), rect.height()])
                .collect::<Vec<_>>(),
            areas
                .iter()
                .map(|&(x, y, w, h)| [x, y, w, h])
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn batched_damage_splits_at_ir_capacity_without_reuploading_vertices() {
        let mut encoder = SgfxPaintEncoder::new(200, 120, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(Rect::from_xywh(0., 0., 200., 120.), 0., UiColor::RED);
        let full = PixelBounds {
            x: 0,
            y: 0,
            width: 200,
            height: 120,
        };
        let mut frame = encoder.lower(&paint, 1000, full).unwrap();
        frame.draws = alloc::vec![frame.draws[0]; MAX_COMMANDS / MAX_PAINT_DRAW_COMMANDS + 10];
        let target = encoder.target_texture(0).unwrap();
        let areas = [
            PixelBounds { width: 100, ..full },
            PixelBounds {
                x: 100,
                width: 100,
                ..full
            },
        ];
        encoder
            .submit(&mut executor, target, UiColor::WHITE, &areas, &frame)
            .unwrap();
        assert!(executor.command_kinds.len() > 1);
        assert_eq!(executor.buffer_write_sizes.len(), 1);
        assert_eq!(
            executor.draw_vertices.len(),
            frame.draws.len() * areas.len()
        );
        assert!(
            executor
                .command_kinds
                .iter()
                .all(|commands| commands.len() <= MAX_COMMANDS)
        );
    }

    #[test]
    fn canvas_draw_limit_keeps_the_requested_viewport_and_scissor() {
        let mut encoder = SgfxPaintEncoder::new(512, 128, true).unwrap();
        let target = encoder.canvas_target(1, 300, 84, true).unwrap();
        let mesh = SgfxMesh::new(triangle(0.0));
        let mut frame = SgfxCanvasFrame::new(1, UiColor::BLACK).depth_tested();
        for _ in 0..MAX_CANVAS_DRAWS {
            frame = frame.draw(SgfxCanvasDraw::new(
                Arc::clone(&mesh),
                Transform::identity().columns(),
            ));
        }
        let mut executor = RecordingExecutor::default();
        encoder
            .render_canvas(&mut executor, target, &frame)
            .unwrap();
        assert!(!executor.render_areas.is_empty());
        assert_eq!(executor.viewports.len(), executor.render_areas.len());
        assert_eq!(executor.scissors.len(), executor.render_areas.len());
        assert!(
            executor
                .viewports
                .iter()
                .all(|v| *v == [0., 0., 300., 84., 0., 1.])
        );
        assert!(
            executor
                .scissors
                .iter()
                .all(|s| *s == Some(PixelRect::new(0, 0, 300, 84).unwrap()))
        );
        assert_eq!(
            executor.draw_vertices.iter().sum::<u32>(),
            (MAX_CANVAS_DRAWS * 3) as u32
        );
    }

    #[test]
    fn retained_canvas_pass_is_limited_only_by_ir_commands() {
        let max_draws = (MAX_COMMANDS - CANVAS_PASS_COMMANDS) / MAX_CANVAS_DRAW_COMMANDS;
        let meshes = vec![0; max_draws];
        assert!(canvas_pass_reaches_frame_end(&meshes, 0, 0));

        let too_many_meshes = vec![0; max_draws + 1];
        assert!(!canvas_pass_reaches_frame_end(&too_many_meshes, 0, 0));
    }

    #[test]
    fn large_canvas_mesh_remains_one_persistent_buffer_and_one_logical_draw() {
        let mut encoder = SgfxPaintEncoder::new(32, 32, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let mesh = SgfxMesh::with_handle(SgfxMeshHandle::new(), 1, triangle(0.0).repeat(20_000));
        let frame = SgfxCanvasFrame::new(1, UiColor::BLACK)
            .draw(SgfxCanvasDraw::new(mesh, Transform::identity().columns()));
        let target = encoder.canvas_target(1, 32, 32, false).unwrap();
        encoder
            .render_canvas(&mut executor, target, &frame)
            .unwrap();
        assert_eq!(executor.command_kinds.len(), 1);
        assert_eq!(executor.buffer_write_sizes, [2_400_000]);
        assert_eq!(executor.draw_vertices, [60_000]);
        encoder
            .render_canvas(&mut executor, target, &frame)
            .unwrap();
        assert_eq!(executor.command_kinds.len(), 2);
        assert_eq!(executor.buffer_write_sizes, [2_400_000]);
        assert_eq!(executor.draw_vertices, [60_000, 60_000]);
    }

    #[test]
    fn dynamic_canvas_texture_reuploads_one_retained_gpu_texture() {
        let mut encoder = SgfxPaintEncoder::new(32, 32, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let handle = SgfxTextureHandle::new();
        let mesh = SgfxMesh::new(triangle(0.0));
        let make_frame = |revision, value| {
            SgfxCanvasFrame::new(revision, UiColor::BLACK).draw(
                SgfxCanvasDraw::new(Arc::clone(&mesh), Transform::identity().columns()).texture(
                    SgfxTexture::rgba8_with_handle(handle, revision, 2, 2, vec![value; 16]),
                ),
            )
        };
        let target = encoder.canvas_target(1, 32, 32, false).unwrap();
        let first = make_frame(1, 0);
        encoder
            .render_canvas(&mut executor, target, &first)
            .unwrap();
        encoder
            .render_canvas(&mut executor, target, &first)
            .unwrap();
        let second = make_frame(2, 255);
        encoder
            .render_canvas(&mut executor, target, &second)
            .unwrap();

        assert_eq!(encoder.canvas_textures.len(), 1);
        assert_eq!(encoder.canvas_textures[0].revision, 2);
        assert_eq!(
            executor
                .command_kinds
                .iter()
                .flatten()
                .filter(|kind| **kind == "write-texture")
                .count(),
            2
        );
    }

    #[test]
    fn discarded_canvas_contents_are_invalidated_without_reuploading_retired_meshes() {
        let mut encoder = SgfxPaintEncoder::new(32, 32, false).unwrap();
        let mut executor = RecordingExecutor::default();
        let mesh = SgfxMesh::with_handle(SgfxMeshHandle::new(), 1, triangle(0.0));
        let frame = SgfxCanvasFrame::new(1, UiColor::BLACK)
            .draw(SgfxCanvasDraw::new(mesh, Transform::identity().columns()));
        let target = encoder.canvas_target(1, 32, 32, false).unwrap();
        encoder
            .render_canvas(&mut executor, target, &frame)
            .unwrap();
        encoder.canvas_targets[target].initialized = true;
        encoder.canvas_targets[target].revision = 1;
        encoder.discard_frame();
        assert!(!encoder.canvas_targets[target].initialized);
        assert!(encoder.canvas_meshes[0].uploaded);
        encoder
            .render_canvas(&mut executor, target, &frame)
            .unwrap();
        assert_eq!(executor.buffer_write_sizes, [120]);
        assert_eq!(executor.draw_vertices, [3, 3]);
    }

    #[test]
    fn executor_receives_copy_then_unchunked_large_draw() {
        let mut paint = PaintContext::new();
        let mut polygon = Vec::new();
        for index in 0..600 {
            let angle = core::f32::consts::TAU * index as f32 / 600.0;
            // Teeth, because points along a smooth curve can be left out.
            let radius = if index % 2 == 0 { 60.0 } else { 50.0 };
            polygon.push(Point::new(
                64.0 + libm::cosf(angle) * radius,
                64.0 + libm::sinf(angle) * radius,
            ));
        }
        paint.fill_path(polygon, UiColor::WHITE);

        let mut encoder = SgfxPaintEncoder::new(128, 128, false).unwrap();
        let mut executor = RecordingExecutor::default();
        encoder
            .encode_frame(
                &mut executor,
                1,
                Some(0),
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 128, 128)],
            )
            .unwrap();

        assert_eq!(executor.command_kinds.len(), 2);
        assert_eq!(executor.command_kinds[0], ["copy"]);
        assert_eq!(executor.command_kinds[1][0], "write-buffer");
        assert!(executor.command_kinds[1].contains(&"begin-pass"));
        assert_eq!(executor.command_kinds[1].last(), Some(&"end-pass"));
        assert!(executor.draw_vertices.iter().any(|count| *count > 1_440));
    }

    #[test]
    fn failed_buffer_upload_is_retried_then_committed() {
        let buffer = Buffer::from_dimensions(2, 2);
        let mut paint = PaintContext::new();
        paint.draw_buffer_ref(
            Rect::new(Point::new(0.0, 0.0), Size::new(2.0, 2.0)),
            &buffer,
        );
        let mut encoder = SgfxPaintEncoder::new(8, 8, false).unwrap();
        let mut executor = FailOnceExecutor {
            fail_next: true,
            texture_write_counts: Vec::new(),
        };

        assert!(matches!(
            encoder.encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            ),
            Err(FrameError::Execution("injected upload failure"))
        ));
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            )
            .unwrap();
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 8, 8)],
            )
            .unwrap();

        assert_eq!(executor.texture_write_counts, [1, 1, 0, 0]);
    }

    #[test]
    fn independent_pictures_submit_separately_without_splitting_their_uploads() {
        struct LimitedExecutor {
            writes: Vec<(u32, u32, usize)>,
            drew: bool,
            reject_second: bool,
            batches: usize,
        }
        impl CommandExecutor for LimitedExecutor {
            type Error = ();
            fn execute<'r, 'data>(
                &mut self,
                commands: &CommandBuffer<'r, 'data>,
            ) -> core::result::Result<(), ()> {
                let mut bytes = 0;
                for command in commands.commands() {
                    match command {
                        Command::WriteTexture { write, .. } => {
                            assert!(!self.drew);
                            let bounds = write.destination();
                            self.writes
                                .push((bounds.width(), bounds.height(), write.data().len()));
                            bytes += write.data().len();
                        }
                        Command::BeginRenderPass(_) => {
                            assert_eq!(self.writes.len(), 4);
                            self.drew = true;
                        }
                        _ => {}
                    }
                }
                assert!(
                    bytes <= 16 * 1024 * 1024,
                    "independent pictures must not be aggregated into an oversized stream"
                );
                if bytes > 0 {
                    self.batches += 1;
                }
                if self.reject_second && self.batches == 2 {
                    return Err(());
                }
                Ok(())
            }
        }
        let first = Buffer::from_dimensions(2048, 1100);
        let second = Buffer::from_dimensions(2048, 1100);
        let mut paint = PaintContext::new();
        paint.draw_buffer_ref(Rect::from_xywh(0.0, 0.0, 2048.0, 1100.0), &first);
        paint.draw_buffer_ref(Rect::from_xywh(32.0, 0.0, 2048.0, 1100.0), &second);
        let mut encoder = SgfxPaintEncoder::new(64, 32, false).unwrap();
        let mut rejected = LimitedExecutor {
            writes: Vec::new(),
            drew: false,
            reject_second: true,
            batches: 0,
        };
        assert!(matches!(
            encoder.encode_frame(
                &mut rejected,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1000,
                &[(0, 0, 64, 32)]
            ),
            Err(FrameError::Execution(()))
        ));
        assert!(!rejected.drew);
        assert!(
            encoder
                .buffer_textures
                .iter()
                .all(|texture| texture.upload_state == TextureUploadState::Pending)
        );
        let mut executor = LimitedExecutor {
            writes: Vec::new(),
            drew: false,
            reject_second: false,
            batches: 0,
        };
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                &paint,
                UiColor::BLACK,
                1000,
                &[(0, 0, 64, 32)],
            )
            .unwrap();
        assert_eq!(
            executor.writes,
            [
                (2048, 1100, first.data().len()),
                (2048, 1, 2048 * 4),
                (2048, 1100, second.data().len()),
                (2048, 1, 2048 * 4),
            ]
        );
        assert!(executor.drew);
    }

    fn assert_encode_frame_texture_upload_retry(paint: &PaintContext<'_>) {
        let mut encoder = SgfxPaintEncoder::new(64, 64, false).unwrap();
        let mut executor = FailOnceExecutor {
            fail_next: true,
            texture_write_counts: Vec::new(),
        };
        assert!(matches!(
            encoder.encode_frame(
                &mut executor,
                0,
                None,
                paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 64, 64)],
            ),
            Err(FrameError::Execution("injected upload failure"))
        ));
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 64, 64)],
            )
            .unwrap();
        encoder
            .encode_frame(
                &mut executor,
                0,
                None,
                paint,
                UiColor::BLACK,
                1_000,
                &[(0, 0, 64, 64)],
            )
            .unwrap();

        let first_upload_count = executor.texture_write_counts[0];
        assert!(first_upload_count > 0);
        assert_eq!(
            executor.texture_write_counts,
            [first_upload_count, first_upload_count, 0, 0]
        );
    }

    #[test]
    fn failed_text_upload_is_retried_through_encode_frame() {
        ensure_test_font();
        let mut paint = PaintContext::new();
        paint.draw_text(Point::new(4.0, 24.0), "A", UiColor::WHITE, 16.0);
        assert_encode_frame_texture_upload_retry(&paint);
    }

    #[test]
    fn failed_icon_upload_is_retried_through_encode_frame() {
        let mut paint = PaintContext::new();
        paint.draw_icon(
            Rect::new(Point::new(4.0, 4.0), Size::new(20.0, 20.0)),
            ALL_ICONS[0],
            IconStyle::default(),
            UiColor::WHITE,
        );
        assert_encode_frame_texture_upload_retry(&paint);
    }

    #[test]
    fn glyph_and_icon_uploads_remain_pending_until_committed() {
        let mut encoder = SgfxPaintEncoder::new(32, 32, false).unwrap();
        let glyph_key = GlyphRasterKey {
            glyph_id: 'A' as u16,
            subpixel_x: 0,
            scale_bits: 16.0_f32.to_bits(),
            font_stack_id: 1,
            font_slot: 0,
        };
        let (glyph_texture, glyph_bounds, glyph_upload) =
            encoder.glyph_texture(glyph_key, 4, 5).unwrap();
        assert!(glyph_upload);
        assert!(encoder.glyph_texture(glyph_key, 4, 5).unwrap().2);

        let icon_key = IconMaskKey {
            icon: ALL_ICONS[0],
            pixel_size: 16,
            style: IconStyle::default(),
        };
        let (icon_texture, icon_bounds, icon_upload) =
            encoder.icon_texture(icon_key, 6, 7).unwrap();
        assert!(icon_upload);
        assert!(encoder.icon_texture(icon_key, 6, 7).unwrap().2);

        let glyph_bytes = Arc::<[u8]>::from(alloc::vec![0; 20]);
        let icon_bytes = Arc::<[u8]>::from(alloc::vec![0; 42]);
        let frame = LoweredFrame {
            transformed_meshes: Vec::new(),
            vertex_bytes: Vec::new(),
            draws: Vec::new(),
            uploads: alloc::vec![
                TextureUpload {
                    texture: glyph_texture,
                    x: glyph_bounds.x,
                    y: glyph_bounds.y,
                    width: glyph_bounds.width,
                    height: glyph_bounds.height,
                    bytes_per_row: glyph_bounds.width,
                    bytes: UploadBytes::Shared(glyph_bytes),
                },
                TextureUpload {
                    texture: icon_texture,
                    x: icon_bounds.x,
                    y: icon_bounds.y,
                    width: icon_bounds.width,
                    height: icon_bounds.height,
                    bytes_per_row: icon_bounds.width,
                    bytes: UploadBytes::Shared(icon_bytes),
                },
            ],
        };
        let mut executor = FailOnceExecutor {
            fail_next: true,
            texture_write_counts: Vec::new(),
        };
        assert!(matches!(
            encoder.submit_texture_uploads(&mut executor, &frame),
            Err(FrameError::Execution("injected upload failure"))
        ));
        assert!(encoder.glyph_texture(glyph_key, 4, 5).unwrap().2);
        assert!(encoder.icon_texture(icon_key, 6, 7).unwrap().2);
        encoder
            .submit_texture_uploads(&mut executor, &frame)
            .unwrap();

        assert!(!encoder.glyph_texture(glyph_key, 4, 5).unwrap().2);
        assert!(!encoder.icon_texture(icon_key, 6, 7).unwrap().2);
        // With the white texel of the atlas.
        assert_eq!(executor.texture_write_counts, [3, 3]);
    }

    #[test]
    fn one_canvas_frame_rejects_mixed_revisions_of_a_handle() {
        let handle = SgfxMeshHandle::new();
        let transform = Transform::identity().columns();
        let valid = SgfxCanvasFrame::new(1, UiColor::BLACK)
            .draw(SgfxCanvasDraw::new(
                SgfxMesh::with_handle(handle, 4, triangle(0.0)),
                transform,
            ))
            .draw(SgfxCanvasDraw::new(
                SgfxMesh::with_handle(handle, 4, triangle(0.5)),
                transform,
            ));
        assert!(!canvas_frame_has_revision_conflict(&valid));

        let invalid = valid.draw(SgfxCanvasDraw::new(
            SgfxMesh::with_handle(handle, 5, triangle(1.0)),
            transform,
        ));
        assert!(canvas_frame_has_revision_conflict(&invalid));
    }

    #[test]
    fn one_canvas_frame_rejects_mixed_texture_revisions_of_a_handle() {
        let handle = SgfxTextureHandle::new();
        let transform = Transform::identity().columns();
        let mesh = SgfxMesh::new(triangle(0.0));
        let texture =
            |revision| SgfxTexture::rgba8_with_handle(handle, revision, 1, 1, vec![255; 4]);
        let valid = SgfxCanvasFrame::new(1, UiColor::BLACK)
            .draw(SgfxCanvasDraw::new(Arc::clone(&mesh), transform).texture(texture(4)))
            .draw(SgfxCanvasDraw::new(Arc::clone(&mesh), transform).texture(texture(4)));
        assert!(!canvas_frame_has_revision_conflict(&valid));

        let invalid = valid.draw(SgfxCanvasDraw::new(mesh, transform).texture(texture(5)));
        assert!(canvas_frame_has_revision_conflict(&invalid));
    }

    #[test]
    fn retained_mesh_validation_tracks_snapshot_identity_and_revision() {
        let mut encoder = SgfxPaintEncoder::new(64, 48, true).unwrap();
        let handle = SgfxMeshHandle::new();
        let mesh = SgfxMesh::with_handle(handle, 1, triangle(0.0));
        let index = encoder.canvas_mesh(&mesh).unwrap();
        let buffer = encoder.canvas_meshes[index].buffer;
        encoder.canvas_meshes[index].uploaded = true;
        assert_eq!(encoder.canvas_mesh(&mesh).unwrap(), index);
        assert!(encoder.canvas_meshes[index].uploaded);

        // A new snapshot cannot bypass validation by reusing the revision.
        let invalid = SgfxMesh::with_handle(handle, 1, triangle(f32::NAN));
        assert!(matches!(
            encoder.canvas_mesh(&invalid),
            Err(Error::InvalidFrame)
        ));
        assert!(core::ptr::eq(
            encoder.canvas_meshes[index].source.as_ptr(),
            Arc::as_ptr(&mesh)
        ));

        let updated = SgfxMesh::with_handle(handle, 2, triangle(1.0));
        assert_eq!(encoder.canvas_mesh(&updated).unwrap(), index);
        assert_eq!(encoder.canvas_meshes[index].buffer, buffer);
        assert!(!encoder.canvas_meshes[index].uploaded);
        assert_eq!(encoder.canvas_meshes[index].revision, 2);
        let weak = Arc::downgrade(&updated);
        drop(updated);
        assert!(
            weak.upgrade().is_none(),
            "GPU cache must release CPU mesh storage"
        );
    }

    #[test]
    fn depth_target_pipeline_and_pass_descriptor_are_valid() {
        let table = ResourceTable::new();
        let extent = Extent2D::new(64, 48).unwrap();
        let color = table
            .define_texture(
                TextureDesc::new(
                    TextureFormat::Bgra8Unorm,
                    extent,
                    TextureUsage::RENDER_ATTACHMENT,
                )
                .unwrap(),
            )
            .unwrap();
        let depth = table
            .define_texture(
                TextureDesc::new(
                    TextureFormat::Depth32Float,
                    extent,
                    TextureUsage::RENDER_ATTACHMENT,
                )
                .unwrap(),
            )
            .unwrap();
        let area = PixelRect::new(0, 0, 64, 48).unwrap();
        let pass = RenderPassDesc::new(&table, color, area, LoadOp::DontCare, StoreOp::Store)
            .unwrap()
            .with_depth_attachment(&table, depth, DepthLoadOp::Clear(1.0), StoreOp::DontCare)
            .unwrap();
        let attachment = pass.depth_attachment().unwrap();
        assert_eq!(attachment.load(), DepthLoadOp::Clear(1.0));
        assert_eq!(attachment.store(), StoreOp::DontCare);
        assert!(define_canvas_pipeline(&table, true).is_ok());
        assert!(define_canvas_texture_pipeline(&table, true).is_ok());
    }
}
