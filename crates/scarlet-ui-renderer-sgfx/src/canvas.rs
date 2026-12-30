//! Retained SGFX content embedded in the ScarletUI paint order.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use scarlet_ui_core::__private::IdAllocator;

use scarlet_ui_core::color::Color;
use scarlet_ui_core::element::{Element, ElementRenderObject, LayoutConstraints, UpdateResult};
use scarlet_ui_core::geometry::{Point, Rect, Size};
use scarlet_ui_core::renderer::{PaintContext, PaintDependencies, PaintExtension, PaintRegion};
use scarlet_ui_core::state::{InvalidationKind, Listenable, State, SubscriptionId};
use scarlet_ui_core::view::View;

// Both canvas targets and imported images are composited as textured_rect
// quads. The lowerer truncates their physical destination; outward rounding of
// this logical rectangle covers those pixels, and textured_rect adds no AA
// fringe. Texture filtering reads the source image, never preceding UI pixels.
pub(crate) fn image_dependencies(rect: Rect) -> PaintDependencies {
    PaintDependencies::new(PaintRegion::Rect(rect), PaintRegion::Empty)
}

static NEXT_CANVAS_ID: IdAllocator = IdAllocator::new();
static NEXT_MESH_ID: IdAllocator = IdAllocator::new();
static NEXT_TEXTURE_ID: IdAllocator = IdAllocator::new();

/// Stable identity for retained resources owned by one SGFX canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SgfxCanvasHandle(u64);

impl SgfxCanvasHandle {
    /// Allocate a stable canvas identity.
    ///
    /// # Returns
    ///
    /// A handle suitable for reuse across ScarletUI view rebuilds.
    pub fn new() -> Self {
        Self(NEXT_CANVAS_ID.allocate())
    }

    pub(crate) const fn id(self) -> u64 {
        self.0
    }
}

impl Default for SgfxCanvasHandle {
    fn default() -> Self {
        Self::new()
    }
}

/// Stable identity for a dynamically updated SGFX canvas mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SgfxMeshHandle(u64);

impl SgfxMeshHandle {
    /// Allocate a stable mesh identity.
    ///
    /// # Returns
    ///
    /// A handle suitable for reuse by successive revisions of one mesh.
    pub fn new() -> Self {
        Self(NEXT_MESH_ID.allocate())
    }

    pub(crate) const fn id(self) -> u64 {
        self.0
    }
}

impl Default for SgfxMeshHandle {
    fn default() -> Self {
        Self::new()
    }
}

/// Stable identity for a dynamically updated SGFX texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SgfxTextureHandle(u64);

impl SgfxTextureHandle {
    /// Allocate a stable texture identity.
    ///
    /// Reuse this handle with increasing revisions to update one retained GPU
    /// texture without allocating a new resource for every snapshot.
    pub fn new() -> Self {
        Self(NEXT_TEXTURE_ID.allocate())
    }

    pub(crate) const fn id(self) -> u64 {
        self.0
    }
}

impl Default for SgfxTextureHandle {
    fn default() -> Self {
        Self::new()
    }
}

/// One vertex consumed by the SGFX canvas vertex-color pipeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SgfxCanvasVertex {
    pub(crate) position: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) tex_coord: [f32; 2],
}

impl SgfxCanvasVertex {
    /// Construct a homogeneous-position, RGBA vertex.
    ///
    /// # Arguments
    ///
    /// * `position` - Homogeneous object-space position `[x, y, z, w]`.
    /// * `color` - Straight-alpha RGBA vertex color.
    ///
    /// # Returns
    ///
    /// A canvas vertex. Invalid non-finite values are rejected when rendered.
    pub const fn new(position: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            position,
            color,
            tex_coord: [0.0, 0.0],
        }
    }

    /// Set the normalized texture coordinate.
    ///
    /// # Arguments
    ///
    /// * `tex_coord` - Normalized `[u, v]` coordinate.
    ///
    /// # Returns
    ///
    /// This vertex with the requested texture coordinate.
    pub const fn with_tex_coord(mut self, tex_coord: [f32; 2]) -> Self {
        self.tex_coord = tex_coord;
        self
    }
}

/// One retained SGFX texture snapshot.
#[derive(Debug)]
pub struct SgfxTexture {
    pub(crate) handle: SgfxTextureHandle,
    pub(crate) revision: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) source: SgfxTextureSource,
}

#[derive(Debug)]
pub(crate) enum SgfxTextureSource {
    Rgba8(Arc<[u8]>),
    ExternalBgra8(Arc<dyn PaintExtension>),
    ExternalNv12(Arc<dyn PaintExtension>),
}

impl SgfxTexture {
    /// Create an immutable RGBA8 texture.
    ///
    /// # Arguments
    ///
    /// * `width` - Texture width in pixels.
    /// * `height` - Texture height in pixels.
    /// * `pixels` - Tightly packed RGBA8 texels.
    ///
    /// # Returns
    ///
    /// A retained texture. Dimensions and byte length are validated when used.
    pub fn rgba8(width: u32, height: u32, pixels: Vec<u8>) -> Arc<Self> {
        Self::rgba8_with_handle(SgfxTextureHandle::new(), 0, width, height, pixels)
    }

    /// Create one revision of a dynamically updated RGBA8 texture.
    ///
    /// Dimensions must remain stable for every revision of `handle`. A frame
    /// must not contain different revisions of the same handle.
    /// Shared pixel storage can be prepared on a worker and passed as an
    /// `Arc<[u8]>` without copying the pixels on the presentation thread.
    pub fn rgba8_with_handle(
        handle: SgfxTextureHandle,
        revision: u64,
        width: u32,
        height: u32,
        pixels: impl Into<Arc<[u8]>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            handle,
            revision,
            width,
            height,
            source: SgfxTextureSource::Rgba8(pixels.into()),
        })
    }

    /// Create a BGRA8 texture whose physical image is supplied by the active
    /// platform SGFX backend.
    ///
    /// The payload identifies and owns the platform image capability. A backend
    /// that recognizes it imports the image without a pixel readback or upload;
    /// other backends leave the image out and draw the rest of the frame.
    pub fn external_bgra8(width: u32, height: u32, source: Arc<dyn PaintExtension>) -> Arc<Self> {
        Arc::new(Self {
            handle: SgfxTextureHandle::new(),
            revision: 0,
            width,
            height,
            source: SgfxTextureSource::ExternalBgra8(source),
        })
    }

    /// An immutable two-plane image sampled directly by a compatible platform.
    pub fn external_nv12(width: u32, height: u32, source: Arc<dyn PaintExtension>) -> Arc<Self> {
        let mut texture = Self::external_bgra8(width, height, source.clone());
        Arc::get_mut(&mut texture).unwrap().source = SgfxTextureSource::ExternalNv12(source);
        texture
    }

    /// Return the stable identity used by the renderer texture cache.
    pub const fn handle(&self) -> SgfxTextureHandle {
        self.handle
    }

    /// Return the application-controlled content revision.
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    /// Append this external image directly to the paint order, without an
    /// intermediate canvas target or CPU pixel upload.
    pub fn paint(
        self: &Arc<Self>,
        ctx: &mut scarlet_ui_core::renderer::PaintContext<'_>,
        rect: scarlet_ui_core::geometry::Rect,
    ) {
        ctx.draw_extension_with_dependencies(
            rect,
            Arc::new(crate::external_surface::ExternalGpuSurfacePaint {
                texture: Arc::clone(self),
                lease: None,
            }),
            image_dependencies(rect),
        );
    }
    pub(crate) fn is_nv12(&self) -> bool {
        matches!(self.source, SgfxTextureSource::ExternalNv12(_))
    }

    /// Return the texture width.
    ///
    /// # Returns
    ///
    /// Width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Return the texture height.
    ///
    /// # Returns
    ///
    /// Height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    pub(crate) fn rgba8_pixels(&self) -> Option<&[u8]> {
        match &self.source {
            SgfxTextureSource::Rgba8(pixels) => Some(pixels),
            SgfxTextureSource::ExternalBgra8(_) | SgfxTextureSource::ExternalNv12(_) => None,
        }
    }

    pub(crate) fn external_source(&self) -> Option<&Arc<dyn PaintExtension>> {
        match &self.source {
            SgfxTextureSource::Rgba8(_) => None,
            SgfxTextureSource::ExternalBgra8(source) | SgfxTextureSource::ExternalNv12(source) => {
                Some(source)
            }
        }
    }
}

/// Immutable triangle-list mesh retained by the SGFX renderer.
#[derive(Debug)]
pub struct SgfxMesh {
    pub(crate) handle: SgfxMeshHandle,
    pub(crate) revision: u64,
    pub(crate) vertices: Arc<[SgfxCanvasVertex]>,
}

impl SgfxMesh {
    /// Create an immutable triangle-list mesh.
    ///
    /// # Arguments
    ///
    /// * `vertices` - Vertices whose length must be a multiple of three.
    ///
    /// # Returns
    ///
    /// A retained mesh with a unique handle and revision zero. Structural and
    /// numeric validation occurs when rendered. A rendered mesh must contain a
    /// non-empty multiple of three vertices; omit the draw for an empty world.
    pub fn new(vertices: Vec<SgfxCanvasVertex>) -> Arc<Self> {
        Self::with_handle(SgfxMeshHandle::new(), 0, vertices)
    }

    /// Create one revision of a dynamically updated triangle-list mesh.
    ///
    /// Reusing `handle` lets the renderer update an existing GPU buffer. The
    /// buffer grows to the next power-of-two capacity only when required and
    /// is retained when later revisions shrink. A frame must not contain two
    /// different revisions of the same handle.
    ///
    /// # Arguments
    ///
    /// * `handle` - Stable identity shared by successive mesh revisions.
    /// * `revision` - Application-controlled content revision.
    /// * `vertices` - Vertices whose length must be a non-empty multiple of three when drawn.
    ///
    /// # Returns
    ///
    /// A retained revision of the dynamic mesh.
    pub fn with_handle(
        handle: SgfxMeshHandle,
        revision: u64,
        vertices: Vec<SgfxCanvasVertex>,
    ) -> Arc<Self> {
        Arc::new(Self {
            handle,
            revision,
            vertices: vertices.into(),
        })
    }

    /// Return the stable identity used by the renderer mesh cache.
    ///
    /// # Returns
    ///
    /// This mesh's stable handle.
    pub const fn handle(&self) -> SgfxMeshHandle {
        self.handle
    }

    /// Return the application-controlled content revision.
    ///
    /// # Returns
    ///
    /// This mesh's revision.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Return the triangle count.
    ///
    /// # Returns
    ///
    /// The number of complete triangles in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.vertices.len() / 3
    }
}

/// One retained mesh draw in an SGFX canvas frame.
#[derive(Clone, Debug)]
pub struct SgfxCanvasDraw {
    pub(crate) mesh: Arc<SgfxMesh>,
    pub(crate) transform: [f32; 16],
    pub(crate) tint: Color,
    pub(crate) texture: Option<Arc<SgfxTexture>>,
}

impl SgfxCanvasDraw {
    /// Draw a mesh with a column-major transform.
    ///
    /// # Arguments
    ///
    /// * `mesh` - Immutable mesh to draw.
    /// * `transform` - Column-major 4×4 object-to-clip transform.
    ///
    /// # Returns
    ///
    /// A white-tinted mesh draw.
    pub fn new(mesh: Arc<SgfxMesh>, transform: [f32; 16]) -> Self {
        Self {
            mesh,
            transform,
            tint: Color::WHITE,
            texture: None,
        }
    }

    /// Multiply the mesh colors by a tint.
    ///
    /// # Arguments
    ///
    /// * `tint` - Straight-alpha RGBA multiplier.
    ///
    /// # Returns
    ///
    /// This draw with the requested tint.
    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = tint;
        self
    }

    /// Sample an RGBA texture using the mesh texture coordinates.
    ///
    /// # Arguments
    ///
    /// * `texture` - Immutable retained RGBA8 texture.
    ///
    /// # Returns
    ///
    /// This draw configured for textured rendering.
    pub fn texture(mut self, texture: Arc<SgfxTexture>) -> Self {
        self.texture = Some(texture);
        self
    }
}

/// Immutable snapshot of one SGFX canvas frame.
#[derive(Clone, Debug)]
pub struct SgfxCanvasFrame {
    pub(crate) revision: u64,
    pub(crate) clear_color: Color,
    pub(crate) reference_aspect: f32,
    pub(crate) raster_scale: f32,
    pub(crate) depth_test: bool,
    pub(crate) draws: Vec<SgfxCanvasDraw>,
}

impl SgfxCanvasFrame {
    /// Create an empty frame snapshot.
    ///
    /// # Arguments
    ///
    /// * `revision` - Application-controlled revision that changes when content changes.
    /// * `clear_color` - Color used to clear the offscreen target.
    ///
    /// # Returns
    ///
    /// An empty frame ready to receive retained draws.
    pub fn new(revision: u64, clear_color: Color) -> Self {
        Self {
            revision,
            clear_color,
            reference_aspect: 1.0,
            raster_scale: 1.0,
            depth_test: false,
            draws: Vec::new(),
        }
    }

    /// Enable depth testing and depth writes for canvas draws.
    ///
    /// The renderer clears depth to `1.0` and compares fragments with `Less`.
    /// Rendering returns an explicit error if the graphics device does not
    /// support depth attachments.
    ///
    /// # Returns
    ///
    /// This frame with depth testing enabled.
    pub fn depth_tested(self) -> Self {
        self.with_depth(true)
    }

    /// Configure depth testing and depth writes for canvas draws.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether the canvas uses a cleared `Depth32Float` attachment.
    ///
    /// # Returns
    ///
    /// This frame with the requested depth behavior.
    pub fn with_depth(mut self, enabled: bool) -> Self {
        self.depth_test = enabled;
        self
    }

    /// Return whether depth testing is requested.
    ///
    /// # Returns
    ///
    /// `true` when canvas draws use depth testing and depth writes.
    pub const fn uses_depth(&self) -> bool {
        self.depth_test
    }

    /// Set the aspect ratio used when the frame transforms were constructed.
    ///
    /// The renderer corrects the horizontal clip-space scale when the canvas
    /// is laid out at a different aspect ratio. This keeps perspective content
    /// proportional while its containing window is resized.
    ///
    /// # Arguments
    ///
    /// * `aspect` - Positive finite reference width divided by height.
    ///
    /// # Returns
    ///
    /// This frame with the requested reference aspect ratio.
    pub fn reference_aspect(mut self, aspect: f32) -> Self {
        self.reference_aspect = aspect;
        self
    }

    /// Set an additional scale for the offscreen canvas target.
    ///
    /// Values above `1.0` render the canvas at a higher resolution before it
    /// is linearly sampled into the view. This provides supersampling for
    /// vector content without changing its logical size.
    ///
    /// # Arguments
    ///
    /// * `scale` - Finite multiplier of at least `1.0`, applied after the display scale.
    ///
    /// # Returns
    ///
    /// This frame with the requested raster scale. Invalid values are rejected
    /// when the frame is rendered.
    pub fn raster_scale(mut self, scale: f32) -> Self {
        self.raster_scale = scale;
        self
    }

    /// Return the additional offscreen raster scale.
    ///
    /// # Returns
    ///
    /// The multiplier applied after the display scale.
    pub const fn raster_scale_factor(&self) -> f32 {
        self.raster_scale
    }

    /// Append a retained mesh draw.
    ///
    /// # Arguments
    ///
    /// * `draw` - Mesh draw to append in paint order.
    ///
    /// # Returns
    ///
    /// This frame with the draw appended.
    pub fn draw(mut self, draw: SgfxCanvasDraw) -> Self {
        self.draws.push(draw);
        self
    }

    /// Return the number of mesh draws.
    ///
    /// # Returns
    ///
    /// The draw count encoded by this snapshot.
    pub fn draw_count(&self) -> usize {
        self.draws.len()
    }
}

/// ScarletUI view that embeds a retained SGFX frame.
#[derive(Clone, Debug)]
pub struct SgfxCanvas {
    handle: SgfxCanvasHandle,
    size: Size,
    source: SgfxCanvasSource,
    placeholder: Color,
}

#[derive(Clone, Debug)]
enum SgfxCanvasSource {
    Snapshot(Arc<SgfxCanvasFrame>),
    State(CanvasFrameState),
}

/// Frame content is read at paint time; changing it does not change the view's
/// geometry or require rebuilding its element tree.
#[derive(Clone, Debug)]
struct CanvasFrameState(State<Arc<SgfxCanvasFrame>>);

impl Listenable for CanvasFrameState {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.0.subscribe_any(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.0.unsubscribe(id)
    }

    fn invalidation_kind(&self) -> InvalidationKind {
        InvalidationKind::Paint
    }
}

impl SgfxCanvasSource {
    fn frame(&self) -> Arc<SgfxCanvasFrame> {
        match self {
            Self::Snapshot(frame) => Arc::clone(frame),
            Self::State(frame) => frame.0.get(),
        }
    }
}

impl SgfxCanvas {
    /// Create an SGFX canvas view.
    ///
    /// # Arguments
    ///
    /// * `handle` - Stable identity reused across view rebuilds.
    /// * `width` - Preferred logical width.
    /// * `height` - Preferred logical height.
    /// * `frame` - Immutable retained frame snapshot.
    ///
    /// # Returns
    ///
    /// A canvas view embedded in normal ScarletUI layout and paint order.
    pub fn new(
        handle: SgfxCanvasHandle,
        width: f32,
        height: f32,
        frame: Arc<SgfxCanvasFrame>,
    ) -> Self {
        Self {
            handle,
            size: Size::new(width, height),
            source: SgfxCanvasSource::Snapshot(frame),
            placeholder: Color::rgb(0.025, 0.035, 0.055),
        }
    }

    /// Create a state-driven SGFX canvas view.
    ///
    /// Changes to the state invalidate this canvas while preserving its handle
    /// and retained mesh resources.
    ///
    /// # Arguments
    ///
    /// * `handle` - Stable identity reused across view rebuilds.
    /// * `width` - Preferred logical width.
    /// * `height` - Preferred logical height.
    /// * `frame` - Reactive immutable frame snapshot.
    ///
    /// # Returns
    ///
    /// A reactive canvas view embedded in normal ScarletUI paint order.
    pub fn from_state(
        handle: SgfxCanvasHandle,
        width: f32,
        height: f32,
        frame: State<Arc<SgfxCanvasFrame>>,
    ) -> Self {
        Self {
            handle,
            size: Size::new(width, height),
            source: SgfxCanvasSource::State(CanvasFrameState(frame)),
            placeholder: Color::rgb(0.025, 0.035, 0.055),
        }
    }

    /// Set the color visible when the active paint backend is not SGFX.
    ///
    /// # Arguments
    ///
    /// * `color` - Placeholder fill color.
    ///
    /// # Returns
    ///
    /// This canvas with the requested placeholder.
    pub fn placeholder(mut self, color: Color) -> Self {
        self.placeholder = color;
        self
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SgfxCanvasPaint {
    pub(crate) handle: SgfxCanvasHandle,
    pub(crate) frame: Arc<SgfxCanvasFrame>,
}

impl View for SgfxCanvas {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui_core::element::RenderElement::new(
            self.clone(),
            SgfxCanvasRenderObject {
                handle: self.handle,
                size: self.size,
                source: self.source.clone(),
                placeholder: self.placeholder,
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        match &self.source {
            SgfxCanvasSource::Snapshot(_) => Vec::new(),
            SgfxCanvasSource::State(frame) => alloc::vec![frame as &dyn Listenable],
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Render object used by [`SgfxCanvas`].
pub struct SgfxCanvasRenderObject {
    handle: SgfxCanvasHandle,
    size: Size,
    source: SgfxCanvasSource,
    placeholder: Color,
}

impl ElementRenderObject for SgfxCanvasRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let width = self
            .size
            .width
            .clamp(constraints.min_width, constraints.max_width);
        let height = self
            .size
            .height
            .clamp(constraints.min_height, constraints.max_height);
        self.size = Size::new(width, height);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let rect = Rect::new(origin, self.size);
        ctx.fill_rect(rect, self.placeholder);
        ctx.draw_extension_with_dependencies(
            rect,
            Arc::new(SgfxCanvasPaint {
                handle: self.handle,
                frame: self.source.frame(),
            }),
            image_dependencies(rect),
        );
        true
    }

    fn emits_paint_extension(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(canvas) = new_view.as_any().downcast_ref::<SgfxCanvas>() else {
            return UpdateResult::Replaced;
        };
        if canvas.handle != self.handle {
            return UpdateResult::Replaced;
        }
        self.size = canvas.size;
        self.source = canvas.source.clone();
        self.placeholder = canvas.placeholder;
        UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_updates_repaint_existing_canvas_without_resetting_layout() {
        use scarlet_ui_core::renderer::PaintCommand;
        use scarlet_ui_core::state::generate_state_id;

        let frames = State::new(
            generate_state_id(),
            Arc::new(SgfxCanvasFrame::new(1, Color::BLACK)),
        );
        let view = SgfxCanvas::from_state(SgfxCanvasHandle::new(), 800.0, 600.0, frames.clone());
        assert_eq!(
            view.listenables()[0].invalidation_kind(),
            InvalidationKind::Paint
        );
        let mut element = view.create_element();
        element.layout(LayoutConstraints::tight(320.0, 240.0));

        frames.set(Arc::new(SgfxCanvasFrame::new(2, Color::WHITE)));
        let render = element.render_object().unwrap();
        assert_eq!(render.size(), Size::new(320.0, 240.0));
        let mut paint = PaintContext::default();
        assert!(render.paint(&mut paint, Point::ZERO));
        let frame = paint
            .commands()
            .iter()
            .find_map(|command| {
                let PaintCommand::Extension { payload, .. } = command else {
                    return None;
                };
                payload.as_ref().as_any().downcast_ref::<SgfxCanvasPaint>()
            })
            .unwrap();
        assert_eq!(frame.frame.revision, 2);
    }

    #[test]
    fn canvas_and_direct_image_revisions_have_local_damage() {
        use scarlet_ui_core::state::generate_state_id;
        let rect = Rect::from_xywh(7.25, 11.75, 80.5, 40.25);
        let frames = State::new(
            generate_state_id(),
            Arc::new(SgfxCanvasFrame::new(1, Color::BLACK)),
        );
        let mut element = SgfxCanvas::from_state(
            SgfxCanvasHandle::new(),
            rect.size.width,
            rect.size.height,
            frames.clone(),
        )
        .create_element();
        element.layout(LayoutConstraints::tight(rect.size.width, rect.size.height));
        let record = || {
            let mut paint = PaintContext::new();
            element
                .render_object()
                .unwrap()
                .paint(&mut paint, rect.origin);
            paint.into_display_list()
        };
        let old = record();
        frames.set(Arc::new(SgfxCanvasFrame::new(2, Color::WHITE)));
        let new = record();
        for scale in [500, 1000, 1500, 2000] {
            let damage = new
                .damage_since(&old, scale)
                .expect("canvas writes are bounded");
            assert!(!damage.is_empty());
            assert!(damage.iter().all(|r| *r == rect));
        }

        #[derive(Debug)]
        struct Image;
        let first = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let next = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let record = |texture: &Arc<SgfxTexture>| {
            let mut paint = PaintContext::new();
            texture.paint(&mut paint, rect);
            paint.into_display_list()
        };
        let (old, new) = (record(&first), record(&next));
        assert_eq!(new.damage_since(&old, 1500).unwrap(), vec![rect, rect]);
        assert!(
            new.paint_dependencies(1500)
                .iter()
                .all(|dep| dep.reads == PaintRegion::Empty)
        );
    }

    fn triangle() -> Vec<SgfxCanvasVertex> {
        alloc::vec![
            SgfxCanvasVertex::new([0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]),
            SgfxCanvasVertex::new([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]),
            SgfxCanvasVertex::new([0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]),
        ]
    }

    #[test]
    fn canvas_depth_is_opt_in_and_configurable() {
        let color_only = SgfxCanvasFrame::new(1, Color::BLACK);
        assert!(!color_only.uses_depth());
        assert!(
            SgfxCanvasFrame::new(1, Color::BLACK)
                .depth_tested()
                .uses_depth()
        );
        assert!(
            SgfxCanvasFrame::new(1, Color::BLACK)
                .with_depth(true)
                .uses_depth()
        );
        assert!(
            !SgfxCanvasFrame::new(1, Color::BLACK)
                .depth_tested()
                .with_depth(false)
                .uses_depth()
        );
    }

    #[test]
    fn canvas_raster_scale_defaults_to_one_and_is_configurable() {
        assert_eq!(
            SgfxCanvasFrame::new(1, Color::BLACK).raster_scale_factor(),
            1.0
        );
        assert_eq!(
            SgfxCanvasFrame::new(1, Color::BLACK)
                .raster_scale(2.0)
                .raster_scale_factor(),
            2.0
        );
    }

    #[test]
    fn dynamic_mesh_preserves_handle_and_revision() {
        let handle = SgfxMeshHandle::new();
        let first = SgfxMesh::with_handle(handle, 7, triangle());
        let second = SgfxMesh::with_handle(handle, 8, triangle());
        assert_eq!(first.handle(), handle);
        assert_eq!(second.handle(), handle);
        assert_eq!(first.revision(), 7);
        assert_eq!(second.revision(), 8);
        assert_eq!(first.triangle_count(), 1);
    }

    #[test]
    fn dynamic_texture_preserves_handle_and_revision() {
        let handle = SgfxTextureHandle::new();
        let first = SgfxTexture::rgba8_with_handle(handle, 7, 1, 1, vec![0, 0, 0, 0]);
        let second = SgfxTexture::rgba8_with_handle(handle, 8, 1, 1, vec![255, 255, 255, 255]);
        assert_eq!(first.handle(), handle);
        assert_eq!(second.handle(), handle);
        assert_eq!(first.revision(), 7);
        assert_eq!(second.revision(), 8);
    }

    #[test]
    fn shared_texture_pixels_are_not_copied() {
        let pixels: Arc<[u8]> = vec![255; 16].into();
        let texture =
            SgfxTexture::rgba8_with_handle(SgfxTextureHandle::new(), 1, 2, 2, Arc::clone(&pixels));
        let SgfxTextureSource::Rgba8(stored) = &texture.source else {
            panic!("expected RGBA pixels");
        };
        assert!(Arc::ptr_eq(stored, &pixels));
    }

    #[test]
    fn legacy_mesh_constructor_allocates_distinct_handles() {
        let first = SgfxMesh::new(triangle());
        let second = SgfxMesh::new(triangle());
        assert_ne!(first.handle(), second.handle());
        assert_eq!(first.revision(), 0);
        assert_eq!(second.revision(), 0);
    }
}
