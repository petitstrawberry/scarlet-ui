//! What renderers are made of.
//!
//! This module may change in any 2.x release, unlike the rest of the library.
//! Use it to write a renderer, to test what a view paints, or to read how a text
//! was laid out, and pin the minor version if you do. See `docs/2.0-contract.md`.

use crate::buffer::Buffer;
use crate::geometry::{Affine, Point, Rect};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;

#[doc(inline)]
pub use crate::element::parts::{DirtyFlags, ScrollAnchor};
#[doc(inline)]
pub use crate::element::tree::ElementTree;
#[doc(inline)]
pub use crate::event::dispatcher::{EventDispatcher, HitResult};
#[doc(inline)]
pub use crate::event::touch::TouchArena;
#[doc(inline)]
pub use crate::graphics::glyphs::{
    GlyphRasterKey, RasterizedGlyph, rasterize_text, rasterize_text_cached,
    rasterize_text_cached_with_font_stack, rasterize_text_with_font_stack,
};
#[doc(inline)]
pub use crate::icon::raster::{IconMaskKey, RasterizedIcon, rasterize_icon};
#[doc(inline)]
pub use crate::pipeline::parts::{
    DirtyPhase, MountContext, PipelineId, PipelineOwner, StateRegistry,
};
#[doc(inline)]
pub use crate::renderer::{
    BackendFrame, BufferHandle, CpuPaintBackend, CpuPaintRenderer, DisplayList, PaintBackend,
    PaintBuffer, PaintCommand, PaintDependencies, PaintExtension, PaintRegion,
};

// For the renderers of this project.
#[doc(hidden)]
pub use crate::graphics::{text_origin_physical, text_origin_y_physical};
#[doc(hidden)]
pub use crate::renderer::open_line_points;

use crate::drawing::PaintContext;

/// How a text view laid out its document.
pub mod text {
    #[doc(inline)]
    pub use crate::views::text_view::layout::{TextViewLayout, VisualLine};
}

/// What the views of this library are in the tree: their render objects and
/// elements, for tests that look for one with
/// [`Element::render_object`](crate::Element::render_object) and `as_any`.
pub mod objects {
    #[doc(inline)]
    pub use crate::element::objects::*;
    #[doc(inline)]
    pub use crate::views::objects::*;
}

/// The optics of glass that the renderers of this project share.
#[doc(hidden)]
pub mod glass {
    pub use crate::glass::{
        decoded_lens, glass_bezel, glass_contour_edge, glass_contour_width, glass_edge,
        glass_highlight_edge, glass_reflection, glass_sample, glass_surface_layers_at_scale,
        glass_surface_reflection, glass_surface_reflection_at_scale, plain_refraction,
    };
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::drawing::PaintContext<'_> {}
}

/// What a [`PaintContext`] recorded, for renderers and tests.
///
/// Only `PaintContext` implements this.
///
/// ```
/// use scarlet_ui_core::backend::{PaintCommand, RecordedPaint};
/// use scarlet_ui_core::drawing::PaintContext;
/// use scarlet_ui_core::{Color, Rect};
///
/// let mut paint = PaintContext::new();
/// paint.fill_rounded_rect(Rect::from_xywh(0.0, 0.0, 20.0, 10.0), 4.0, Color::RED);
/// assert!(matches!(
///     paint.commands(),
///     [PaintCommand::FillRoundedRect { color: Color::RED, .. }]
/// ));
/// ```
pub trait RecordedPaint<'a>: sealed::Sealed {
    /// The commands in paint order.
    fn commands(&self) -> &[PaintCommand];

    /// The buffers that [`PaintCommand::DrawBuffer`] and
    /// [`PaintCommand::DrawBufferRect`] refer to by index.
    fn buffers(&self) -> &[PaintBuffer<'a>];

    /// The buffer behind a handle.
    fn buffer(&self, handle: BufferHandle) -> Option<&Buffer>;

    /// Visit the commands, also those in display lists, without cloning them.
    /// The point is where their display list is drawn. A list that is drawn
    /// [transformed](Self::draw_transformed) is visited as one command.
    fn visit_commands(&self, visit: &mut impl FnMut(&PaintCommand, Point));

    /// One command with its buffer, or nothing if there is none at `index`.
    fn command_context(&self, index: usize) -> PaintContext<'_>;

    /// Some of the commands on their own, with the clips and the opacity that
    /// are in effect where they start. Clips and opacity that an earlier display
    /// list leaves behind are not known here, see
    /// [`DisplayList::is_self_contained`].
    ///
    /// # Panics
    ///
    /// If the range is not within the commands.
    fn part(&self, range: Range<usize>) -> PaintContext<'_>;

    /// The same paint with its display lists expanded, except for those drawn
    /// [transformed](Self::draw_transformed).
    fn flattened(&self) -> PaintContext<'_>;

    #[doc(hidden)]
    fn raster_tile_context(
        &self,
        scene_origin: Point,
        offset: Point,
        scale_milli: u32,
    ) -> PaintContext<'_>;

    #[doc(hidden)]
    fn raster_tile_composite_context(
        &self,
        scene_origin: Point,
        offset: Point,
        scale_milli: u32,
    ) -> PaintContext<'_>;

    /// Append another recording, with its display lists expanded.
    fn append(&mut self, other: &'a PaintContext<'_>);

    /// Append another recording at `origin`, with its display lists expanded.
    fn append_at(&mut self, other: &'a PaintContext<'_>, origin: Point);

    /// Append another recording at `origin` and keep its display lists.
    fn append_retained_at(&mut self, other: &'a PaintContext<'_>, origin: Point);

    /// Turn the recording into a list that can be replayed.
    fn into_display_list(self) -> Arc<DisplayList>
    where
        Self: Sized;

    /// As [`into_display_list`](Self::into_display_list), for a list whose
    /// pixels a renderer may keep. `bounds` must include all painting, also
    /// shadows and what children paint outside of their bounds.
    ///
    /// A recording that shows pixels from behind itself, as glass does, becomes
    /// an ordinary list.
    fn into_cached_layer(self, bounds: Rect) -> Arc<DisplayList>
    where
        Self: Sized;

    /// As [`into_cached_layer`](Self::into_cached_layer), for a new version of
    /// `previous`. A renderer then draws only what differs.
    fn into_cached_layer_revision(self, bounds: Rect, previous: &DisplayList) -> Arc<DisplayList>
    where
        Self: Sized;

    /// Whether this has the same commands and buffers as `previous`. Never true
    /// if one of its own commands is an extension, whose content can change by
    /// itself.
    fn same_recording(&self, previous: &DisplayList) -> bool;

    /// Replay a list at `origin`.
    fn draw_display_list(&mut self, origin: Point, list: Arc<DisplayList>);

    /// Replay a list scaled, rotated or mapped in another way. A map without an
    /// inverse paints nothing. Filters of the backdrop are recorded apart from
    /// the list, so this can add several commands.
    fn draw_transformed(&mut self, transform: Affine, list: Arc<DisplayList>);

    /// Paint something that only one renderer knows. Others leave it out.
    fn draw_extension(&mut self, rect: Rect, payload: Arc<dyn PaintExtension>);

    /// As [`draw_extension`](Self::draw_extension), for a payload that says what
    /// it covers and which pixels below it reads. Without that, everything is
    /// drawn again when something changes.
    fn draw_extension_with_dependencies(
        &mut self,
        rect: Rect,
        payload: Arc<dyn PaintExtension>,
        dependencies: PaintDependencies,
    );

    /// What each command covers and reads, at most, in paint order.
    fn paint_dependencies(&self, scale_milli: u32) -> Vec<PaintDependencies>;

    /// `damage`, and what changes with it because it shows pixels from there.
    fn dependent_damage(&self, damage: &[Rect], viewport: Rect, scale: u32) -> Vec<Rect>;

    /// The region to clear and replay for the pixels of `damage` to come out
    /// right. The other pixels of the region may not.
    ///
    /// `None` if something in `damage` may read pixels from anywhere, or if
    /// `damage` is outside of the viewport.
    fn local_reconstruction_region(&self, damage: Rect, viewport: Rect, scale: u32)
    -> Option<Rect>;

    /// The regions to clear and replay for all pixels in them to come out right.
    fn reconstruction_regions(&self, damage: &[Rect], viewport: Rect, scale: u32) -> Vec<Rect>;
}

// `PaintContext::name` is the private method of the type, so nothing here calls
// itself.
impl<'a> RecordedPaint<'a> for PaintContext<'a> {
    fn commands(&self) -> &[PaintCommand] {
        PaintContext::commands(self)
    }

    fn buffers(&self) -> &[PaintBuffer<'a>] {
        PaintContext::buffers(self)
    }

    fn buffer(&self, handle: BufferHandle) -> Option<&Buffer> {
        PaintContext::buffer(self, handle)
    }

    fn visit_commands(&self, visit: &mut impl FnMut(&PaintCommand, Point)) {
        PaintContext::visit_commands(self, visit);
    }

    fn command_context(&self, index: usize) -> PaintContext<'_> {
        PaintContext::command_context(self, index)
    }

    fn part(&self, range: Range<usize>) -> PaintContext<'_> {
        PaintContext::part(self, range)
    }

    fn flattened(&self) -> PaintContext<'_> {
        PaintContext::flattened(self)
    }

    fn raster_tile_context(
        &self,
        scene_origin: Point,
        offset: Point,
        scale_milli: u32,
    ) -> PaintContext<'_> {
        PaintContext::raster_tile_context(self, scene_origin, offset, scale_milli)
    }

    fn raster_tile_composite_context(
        &self,
        scene_origin: Point,
        offset: Point,
        scale_milli: u32,
    ) -> PaintContext<'_> {
        PaintContext::raster_tile_composite_context(self, scene_origin, offset, scale_milli)
    }

    fn append(&mut self, other: &'a PaintContext<'_>) {
        PaintContext::append(self, other);
    }

    fn append_at(&mut self, other: &'a PaintContext<'_>, origin: Point) {
        PaintContext::append_at(self, other, origin);
    }

    fn append_retained_at(&mut self, other: &'a PaintContext<'_>, origin: Point) {
        PaintContext::append_retained_at(self, other, origin);
    }

    fn into_display_list(self) -> Arc<DisplayList> {
        PaintContext::into_display_list(self)
    }

    fn into_cached_layer(self, bounds: Rect) -> Arc<DisplayList> {
        PaintContext::into_cached_layer(self, bounds)
    }

    fn into_cached_layer_revision(self, bounds: Rect, previous: &DisplayList) -> Arc<DisplayList> {
        PaintContext::into_cached_layer_revision(self, bounds, previous)
    }

    fn same_recording(&self, previous: &DisplayList) -> bool {
        PaintContext::same_recording(self, previous)
    }

    fn draw_display_list(&mut self, origin: Point, list: Arc<DisplayList>) {
        PaintContext::draw_display_list(self, origin, list);
    }

    fn draw_transformed(&mut self, transform: Affine, list: Arc<DisplayList>) {
        PaintContext::draw_transformed(self, transform, list);
    }

    fn draw_extension(&mut self, rect: Rect, payload: Arc<dyn PaintExtension>) {
        PaintContext::draw_extension(self, rect, payload);
    }

    fn draw_extension_with_dependencies(
        &mut self,
        rect: Rect,
        payload: Arc<dyn PaintExtension>,
        dependencies: PaintDependencies,
    ) {
        PaintContext::draw_extension_with_dependencies(self, rect, payload, dependencies);
    }

    fn paint_dependencies(&self, scale_milli: u32) -> Vec<PaintDependencies> {
        PaintContext::paint_dependencies(self, scale_milli)
    }

    fn dependent_damage(&self, damage: &[Rect], viewport: Rect, scale: u32) -> Vec<Rect> {
        PaintContext::dependent_damage(self, damage, viewport, scale)
    }

    fn local_reconstruction_region(
        &self,
        damage: Rect,
        viewport: Rect,
        scale: u32,
    ) -> Option<Rect> {
        PaintContext::local_reconstruction_region(self, damage, viewport, scale)
    }

    fn reconstruction_regions(&self, damage: &[Rect], viewport: Rect, scale: u32) -> Vec<Rect> {
        PaintContext::reconstruction_regions(self, damage, viewport, scale)
    }
}
