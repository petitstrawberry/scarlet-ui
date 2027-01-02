//! RenderingPipeline - Integration of PipelineOwner, ElementTree, and Compositor
//!
//! RenderingPipeline is the main entry point for the rendering system.
//! It orchestrates all phases of the rendering pipeline.

use crate::buffer::Buffer;
use crate::platform::DamageRect;
use crate::element::{
    Element, ElementId, ElementTree, LayoutConstraints, Space, subtree_transform,
};
use crate::event::EventDispatcher;
use crate::geometry::{Point, Rect, Size};
use crate::pipeline::backing::Ground;
use crate::pipeline::layers::{
    LayerChild, LayerClip, LayerId, LayerPrimitive, LayerPrimitiveKind, LayerStore, PictureChunk,
};
use crate::pipeline::retained_paint::touched_pixels;
use crate::pipeline::{PipelineId, PipelineOwner, damage};
use crate::renderer::{
    BackendFrame, CpuPaintBackend, CpuPaintRenderer, PaintBackend, PaintContext,
    PresentedFrame,
};
use crate::views::{WindowBackdrop, WindowInfo, WindowRenderObject};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

// Bound partial-damage bookkeeping when many elements change in one frame.
const MAX_PARTIAL_PAINT_IDS: usize = 64;

#[path = "accessibility.rs"]
mod accessibility;
#[path = "context_menu.rs"]
mod context_menu;
#[path = "input_panel.rs"]
mod input_panel;
#[path = "keyboard.rs"]
mod keyboard;
#[path = "text_editing.rs"]
mod text_editing;
const MAX_REPAINT_BOUNDARY_CACHE_PIXELS: u64 = 16_000_000;

struct WindowBackdropCache {
    backdrop: WindowBackdrop,
    origin: Point,
    scale_milli: u32,
    buffer: Arc<Buffer>,
}

struct RetainedWindowBackdrop {
    backdrop: WindowBackdrop,
    origin: Point,
    shadows: Vec<Arc<crate::renderer::DisplayList>>,
    body: Arc<crate::renderer::DisplayList>,
}

#[derive(Default)]
struct DirtyScratch {
    ids: Vec<ElementId>,
    path: Vec<ElementId>,
    rects: Vec<Rect>,
    damage: Vec<DamageRect>,
}

impl DirtyScratch {
    fn clear_for_frame(&mut self) {
        self.ids.clear();
        self.path.clear();
        self.rects.clear();
        self.damage.clear();
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaintTestCounters {
    pub(crate) paint_context_news: usize,
    pub(crate) walk_and_paint_calls: usize,
    pub(crate) boundary_rebuilds: usize,
    pub(crate) retained_composites: usize,
    pub(crate) retained_sync_visits: usize,
    pub(crate) localized_retained_syncs: usize,
    pub(crate) retained_sync_fallbacks: usize,
    pub(crate) retained_primitive_slot_syncs: usize,
    pub(crate) retained_primitive_scan_syncs: usize,
    pub(crate) window_backdrop_rebuilds: usize,
    pub(crate) dense_damage_updates: usize,
    pub(crate) popup_viewport_syncs: usize,
    pub(crate) focus_reconciliations: usize,
}

/// RenderingPipeline integrates all components of the rendering system
pub struct RenderingPipeline {
    element_tree: ElementTree,
    pipeline_owner: PipelineOwner,
    window_size: Size,
    scale_milli: u32,
    event_dispatcher: EventDispatcher,
    visual_animations: crate::animation::VisualAnimations,
    text_editing: text_editing::TextEditing,
    overlays: input_panel::OverlayState,
    context_menu: Option<context_menu::ContextMenuPopup>,
    /// The menu that was closed last, while it fades.
    leaving_context_menu: Option<context_menu::ContextMenuPopup>,
    /// Where nothing but a menu moved since the last frame.
    context_menu_damage: Vec<Rect>,
    context_menu_swallow_release: bool,
    /// The key that is held down, which repeats.
    held_key: Option<crate::event::KeyCode>,
    paint_renderer: Option<CpuPaintRenderer>,
    paint_backend: Box<dyn PaintBackend>,
    last_paint_bounds: BTreeMap<ElementId, Rect>,
    /// Elements whose content was moved without noting where it all is now.
    moved_ids: Vec<ElementId>,
    paint_damage: Option<Vec<DamageRect>>,
    paint_needs_full: bool,
    /// Whether that is only for another window size. What was recorded then
    /// remains, except where the layout changes.
    only_resized: bool,
    // An unaccepted direct frame must be retried even without another dirty event.
    direct_paint_deferred: bool,
    paint_background_color: Option<crate::color::Color>,
    // Backdrop filters depend on preceding scene pixels, not just their own
    // retained picture. Use ordered dependency-aware replay for those scenes,
    // rather than the isolated CPU picture compositor.
    scene_metadata: super::tree_metadata::TreeMetadata,
    metadata_changes: super::owner::PrepaintChanges,
    scene_reads_backdrop: bool,
    scene_has_extensions: bool,
    scene_has_opacity: bool,
    select_overlay_active: bool,
    select_popup_input_synced: bool,
    window_backdrop_cache: Option<WindowBackdropCache>,
    layer_store: LayerStore,
    retained_ctx: PaintContext<'static>,
    dirty_scratch: DirtyScratch,
    retained_paint: super::retained_paint::RetainedPaint,
    retained_backdrop: Option<RetainedWindowBackdrop>,
    direct_backdrop_absent: bool,
    last_direct_scene: Option<alloc::sync::Arc<crate::renderer::DisplayList>>,
    #[cfg(test)]
    paint_test_counters: PaintTestCounters,
}

impl RenderingPipeline {
    /// Create a new RenderingPipeline
    pub fn new() -> Self {
        Self::with_pipeline_id(PipelineId::generate())
    }

    /// Create a new RenderingPipeline with a stable owner ID.
    #[doc(hidden)]
    pub fn with_pipeline_id(pipeline_id: PipelineId) -> Self {
        Self {
            element_tree: ElementTree::with_pipeline_id(pipeline_id),
            pipeline_owner: PipelineOwner::with_pipeline_id(pipeline_id),
            window_size: Size::new(800.0, 600.0),
            scale_milli: 1000,
            event_dispatcher: EventDispatcher::new(),
            visual_animations: Default::default(),
            text_editing: Default::default(),
            overlays: Default::default(),
            context_menu: None,
            leaving_context_menu: None,
            context_menu_damage: Vec::new(),
            context_menu_swallow_release: false,
            held_key: None,
            paint_renderer: None,
            paint_backend: Box::new(CpuPaintBackend::new(
                Size::new(800.0, 600.0),
                1000,
                crate::color::Color::TRANSPARENT,
            )),
            last_paint_bounds: BTreeMap::new(),
            moved_ids: Vec::new(),
            paint_damage: None,
            paint_needs_full: true,
            only_resized: false,
            direct_paint_deferred: false,
            paint_background_color: None,
            scene_metadata: Default::default(),
            metadata_changes: Default::default(),
            scene_reads_backdrop: false,
            scene_has_extensions: false,
            scene_has_opacity: false,
            select_overlay_active: false,
            select_popup_input_synced: false,
            window_backdrop_cache: None,
            layer_store: LayerStore::new(),
            retained_ctx: PaintContext::new(),
            dirty_scratch: DirtyScratch::default(),
            retained_paint: Default::default(),
            retained_backdrop: None,
            direct_backdrop_absent: false,
            last_direct_scene: None,
            #[cfg(test)]
            paint_test_counters: PaintTestCounters::default(),
        }
    }

    /// Install a paint backend.
    ///
    /// The backend is resized to the pipeline's current target before its first
    /// frame. Installing a backend invalidates retained output state so the
    /// first frame redraws the complete window.
    ///
    /// # Arguments
    ///
    /// * `paint_backend` - Backend used to execute paint commands.
    ///
    /// # Returns
    ///
    /// Nothing.
    pub fn set_paint_backend(&mut self, mut paint_backend: Box<dyn PaintBackend>) {
        paint_backend.resize(self.window_size, self.scale_milli);
        self.paint_backend = paint_backend;
        self.last_paint_bounds.clear();
        self.paint_damage = None;
        self.paint_needs_full = true;
        self.only_resized = false;
        self.paint_background_color = None;
        self.window_backdrop_cache = None;
        self.layer_store.clear();
        self.retained_ctx.clear();
        self.retained_paint.clear();
        self.retained_backdrop = None;
        self.last_direct_scene = None;
    }

    /// Return this pipeline's owner ID.
    #[doc(hidden)]
    pub const fn pipeline_id(&self) -> PipelineId {
        self.element_tree.pipeline_id()
    }

    #[cfg(test)]
    pub(crate) fn reset_paint_test_counters(&mut self) {
        self.paint_test_counters = PaintTestCounters::default();
        self.scene_metadata.visits = 0;
    }

    #[cfg(test)]
    pub(crate) fn paint_test_counters(&self) -> PaintTestCounters {
        self.paint_test_counters
    }

    #[cfg(test)]
    pub(crate) fn retained_boundary_scratch_capacity_for_test(
        &self,
    ) -> Option<crate::renderer::RasterScratchCapacity> {
        self.paint_renderer
            .as_ref()
            .map(CpuPaintRenderer::retained_boundary_scratch_capacity_for_test)
    }

    /// Unmount the element tree and discard pending global dirty work.
    pub fn teardown(&mut self) {
        self.set_text_clipboard(None);
        self.drop_context_menus();
        self.context_menu_swallow_release = false;
        self.cancel_animations();
        self.visual_animations.clear(self.pipeline_id());
        self.element_tree.clear_root();
        self.scene_metadata.clear();
        self.event_dispatcher.forget_focus_settled();
        crate::pipeline::clear_global_dirty(self.pipeline_id());
        self.paint_renderer = None;
        self.last_paint_bounds.clear();
        self.paint_damage = None;
        self.paint_needs_full = true;
        self.only_resized = false;
        self.paint_background_color = None;
        self.window_backdrop_cache = None;
        self.layer_store.clear();
        self.retained_ctx.clear();
        self.retained_paint.clear();
        self.retained_backdrop = None;
        self.last_direct_scene = None;
    }

    /// Set the output scale in milli-units.
    pub fn set_scale_milli(&mut self, scale_milli: u32) {
        self.pipeline_owner.forget_layouts();
        self.scale_milli = scale_milli.max(1);
        crate::graphics::set_current_scale_milli(self.scale_milli);
        if let Some(ref mut paint_renderer) = self.paint_renderer {
            paint_renderer.resize(self.window_size, self.scale_milli);
        }
        self.paint_backend
            .resize(self.window_size, self.scale_milli);
        self.last_paint_bounds.clear();
        self.paint_damage = None;
        self.paint_needs_full = true;
        self.only_resized = false;
        self.window_backdrop_cache = None;
        self.layer_store.clear();
        self.retained_ctx.clear();
        self.retained_paint.clear();
        self.retained_backdrop = None;
        self.last_direct_scene = None;
        if let Some(root) = self.element_tree.root() {
            self.pipeline_owner.mark_needs_layout(root.id());
        }
    }

    /// Return the current output scale in milli-units.
    pub fn scale_milli(&self) -> u32 {
        self.scale_milli
    }

    /// Read this window's system-reserved edges, in logical pixels.
    pub fn safe_area_insets(&self) -> crate::geometry::EdgeInsets {
        self.element_tree.safe_area_insets()
    }

    /// Apply a platform safe-area change without resizing the backing surface.
    /// Returns whether layout changed. Each pipeline keeps its own snapshot.
    pub fn set_safe_area_insets(&mut self, insets: crate::geometry::EdgeInsets) -> bool {
        let insets = crate::geometry::normalized_safe_area_insets(insets);
        if insets == self.safe_area_insets() {
            return false;
        }
        self.select_popup_input_synced = false;
        self.element_tree.set_safe_area_insets(insets);
        self.paint_needs_full = true;
        self.only_resized = false;
        if let Some(root) = self.element_tree.root() {
            self.pipeline_owner.mark_needs_layout(root.id());
        }
        true
    }

    /// Set the root Element
    pub fn set_root(&mut self, root_element: Box<dyn Element>) {
        self.select_popup_input_synced = false;
        self.drop_context_menus();
        self.context_menu_swallow_release = false;
        self.scene_metadata.clear();
        self.element_tree.set_root(root_element);
        self.retained_paint.clear();
        self.retained_backdrop = None;
        self.last_direct_scene = None;
        self.paint_needs_full = true;
        self.only_resized = false;
        self.window_backdrop_cache = None;
        self.layer_store.clear();
        if let Some(root) = self.element_tree.root() {
            self.event_dispatcher.set_root(root.id());
        }
    }

    /// Get the ElementTree
    pub fn element_tree(&self) -> &ElementTree {
        &self.element_tree
    }

    /// Get mutable reference to the ElementTree
    #[doc(hidden)]
    pub fn element_tree_mut(&mut self) -> &mut ElementTree {
        self.select_popup_input_synced = false;
        self.scene_metadata.clear();
        self.event_dispatcher.forget_focus_settled();
        &mut self.element_tree
    }

    /// Get the PipelineOwner
    #[doc(hidden)]
    pub fn pipeline_owner(&self) -> &PipelineOwner {
        &self.pipeline_owner
    }

    /// Get mutable reference to the PipelineOwner
    #[doc(hidden)]
    pub fn pipeline_owner_mut(&mut self) -> &mut PipelineOwner {
        &mut self.pipeline_owner
    }

    /// Get the StateRegistry
    #[doc(hidden)]
    pub fn state_registry(&self) -> &crate::pipeline::StateRegistry {
        self.pipeline_owner.state_registry()
    }

    /// Get mutable reference to the StateRegistry
    #[doc(hidden)]
    pub fn state_registry_mut(&mut self) -> &mut crate::pipeline::StateRegistry {
        self.pipeline_owner.state_registry_mut()
    }

    /// Has any dirty elements?
    pub fn has_dirty(&self) -> bool {
        self.pipeline_owner.has_dirty() || !self.context_menu_damage.is_empty()
    }

    /// Present the retained scene again after its platform surface is exposed.
    /// Cached images and layout remain valid; the next frame repairs the full
    /// output, including a compositor that withheld the old hidden contents.
    pub fn request_redraw(&mut self) {
        self.paint_needs_full = true;
        self.only_resized = false;
        if let Some(root) = self.element_tree.root() {
            self.pipeline_owner.mark_needs_composite(root.id());
        }
    }

    /// Invalidate the complete pipeline after a runtime input-environment change.
    ///
    /// This schedules build, layout, and paint so device-dependent metrics are
    /// reflected by both geometry and rendering on the next frame.
    pub fn invalidate_input_environment(&mut self) {
        self.pipeline_owner.forget_layouts();
        self.last_paint_bounds.clear();
        self.paint_damage = None;
        self.paint_needs_full = true;
        self.only_resized = false;
        self.window_backdrop_cache = None;
        self.layer_store.clear();
        self.retained_ctx.clear();
        self.retained_paint.clear();
        self.retained_backdrop = None;
        self.last_direct_scene = None;
        if let Some(root) = self.element_tree.root() {
            let id = root.id();
            self.pipeline_owner.mark_needs_build(id);
            self.pipeline_owner.mark_needs_layout(id);
            self.pipeline_owner.mark_needs_paint(id);
        }
    }

    /// Describe everything anew after a change that no view can tell.
    pub(crate) fn invalidate_descriptions(&mut self) {
        if let Some(root) = self.element_tree.root() {
            let id = root.id();
            self.pipeline_owner.mark_needs_full_build(id);
        }
    }

    /// Extract window information from the element tree
    ///
    /// This searches the element tree for a Window View and extracts
    /// the app_id, title, size, window type, background, placement, and
    /// policies from it.
    ///
    /// Returns window information or defaults if no Window is found.
    fn extract_window_info(&self) -> WindowInfo {
        // Try to find a Window View in the element tree
        if let Some(root) = self.element_tree.root() {
            if let Some(window_info) = self.find_window_view(root) {
                return window_info;
            }
        }

        // Default values
        WindowInfo::new(
            alloc::string::String::from("com.example.scarletui"),
            alloc::string::String::from("ScarletUI Application"),
            Size::new(800.0, 600.0),
            0,
            None,
            true,
            true,
            crate::color::ColorPalette::light().window_background(),
            true,
            crate::platform::WindowPlacement::Default,
        )
    }

    /// Recursively search for a Window View in the element tree
    fn find_window_view(&self, element: &dyn Element) -> Option<WindowInfo> {
        // Check if this element provides window info
        if let Some(info) = element.get_window_info() {
            return Some(info);
        }

        // Check children recursively
        for child in element.children() {
            if let Some(info) = self.find_window_view(child.as_ref()) {
                return Some(info);
            }
        }

        None
    }

    fn find_deferred_window_backdrop(
        element: &dyn Element,
        origin: Point,
        // How many windows there are left to look at.
        windows: &mut usize,
    ) -> Option<(WindowBackdrop, Point)> {
        if *windows == 0 {
            return None;
        }
        let absolute_origin = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );
        let window = element
            .render_object()
            .and_then(|render_object| render_object.as_any().downcast_ref::<WindowRenderObject>());
        if let Some(window) = window {
            *windows -= 1;
            let _scope = element.environment().map(|environment| environment.enter());
            if let Some(backdrop) = window.deferred_backdrop() {
                return Some((backdrop, absolute_origin));
            }
        }
        element.children().iter().find_map(|child| {
            Self::find_deferred_window_backdrop(child.as_ref(), absolute_origin, windows)
        })
    }

    fn deferred_window_backdrop(&self) -> Option<(WindowBackdrop, Point)> {
        let known = self.scene_metadata.selects_and_windows(&self.element_tree);
        let mut windows = known.map_or(usize::MAX, |(_, windows)| windows);
        let root = self.element_tree.root()?;
        Self::find_deferred_window_backdrop(root, Point::ZERO, &mut windows)
    }

    fn paint_deferred_window_backdrop<'a>(
        ctx: &mut PaintContext<'a>,
        deferred_backdrop: Option<(WindowBackdrop, Point)>,
        damage_clip: Option<&[Rect]>,
        cache: &mut Option<WindowBackdropCache>,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) {
        let Some((backdrop, origin)) = deferred_backdrop else {
            *cache = None;
            return;
        };
        let size = backdrop.size();
        // A size-only backdrop cache cannot hold exterior shadow pixels when
        // custom geometry insets are smaller than the elevation outsets.
        let cacheable = backdrop.shadow_fits_cache_bounds()
            && Self::repaint_boundary_physical_size(size, scale_milli)
                .is_some_and(|(_, _, pixels)| pixels <= MAX_REPAINT_BOUNDARY_CACHE_PIXELS);
        if !cacheable {
            *cache = None;
            backdrop.paint(ctx, origin);
            return;
        }

        let needs_rebuild = cache.as_ref().is_none_or(|cached| {
            cached.backdrop != backdrop
                || cached.origin != origin
                || cached.scale_milli != scale_milli
        });
        if needs_rebuild {
            let mut buffer = Buffer::from_logical_dimensions_with_scale(
                libm::ceilf(size.width.max(1.0)) as u32,
                libm::ceilf(size.height.max(1.0)) as u32,
                scale_milli,
            );
            let mut backdrop_ctx = PaintContext::new();
            backdrop.paint_cached_shadow(&mut backdrop_ctx, Point::ZERO);
            let shadow_regions = backdrop.shadow_visible_regions();
            // Clip by pixel centers instead of damage rects: at fractional
            // scales neighbouring damage rects overlap and blend twice
            // along the seams.
            let mut clipped_ctx = PaintContext::new();
            for region in shadow_regions
                .iter()
                .copied()
                .filter(|rect| !Self::paint_bounds_is_empty(*rect))
            {
                clipped_ctx.push_clip(region);
                clipped_ctx.append(&backdrop_ctx);
                clipped_ctx.pop_clip();
            }
            paint_renderer.execute_into_external_buffer(
                &mut buffer,
                crate::color::Color::TRANSPARENT,
                &clipped_ctx,
                None,
            );
            *cache = Some(WindowBackdropCache {
                backdrop,
                origin,
                scale_milli,
                buffer: Arc::new(buffer),
            });
            #[cfg(test)]
            {
                paint_test_counters.window_backdrop_rebuilds += 1;
            }
        }

        let Some(cached) = cache.as_ref() else {
            return;
        };
        Self::paint_cached_window_backdrop(ctx, cached, damage_clip);
    }

    fn paint_cached_window_backdrop<'a>(
        ctx: &mut PaintContext<'a>,
        cached: &WindowBackdropCache,
        damage_clip: Option<&[Rect]>,
    ) {
        let backdrop = cached.backdrop;
        let origin = cached.origin;
        for source in backdrop.shadow_visible_regions() {
            if Self::paint_bounds_is_empty(source) {
                continue;
            }
            let destination = Rect::new(
                Point::new(origin.x + source.origin.x, origin.y + source.origin.y),
                source.size,
            );
            if damage_clip.is_some_and(|damage| !Self::overlaps_any(destination, damage)) {
                continue;
            }
            ctx.draw_buffer_rect_shared(destination, source, cached.buffer.clone(), 1.0);
        }
        backdrop.paint_body(ctx, origin);
    }

    fn extract_background_color(&self) -> crate::color::Color {
        if let Some(root) = self.element_tree.root()
            && let Some(window_info) = self.find_window_view(root)
        {
            return window_info.surface_clear_color();
        }
        crate::color::ColorPalette::light().window_background()
    }

    /// Perform initial layout
    ///
    /// This should be called once after setting the root element
    /// to determine the window size and create the compositor.
    ///
    /// Returns window information extracted from the Window View.
    pub fn layout_initial(&mut self) -> WindowInfo {
        // Extract window info first
        let window_info = self.extract_window_info();

        // Use the preferred size from Window as the actual window size
        let window_size = window_info.size;

        // Perform initial layout with tight constraints matching the window size
        let constraints = LayoutConstraints::tight(window_size.width, window_size.height);
        // There may be no window yet, so what waits for the end of the layout
        // runs in the first frame.
        let pass = crate::element::layout_state::begin_pass();
        self.element_tree.layout_reusing(constraints, false, pass);

        // Create renderer with the window size
        crate::graphics::set_current_scale_milli(self.scale_milli);
        self.window_size = window_size;
        self.paint_backend.resize(window_size, self.scale_milli);
        self.paint_needs_full = true;
        self.only_resized = false;

        // Mark root as dirty for initial paint
        if let Some(root) = self.element_tree.root() {
            self.pipeline_owner.mark_needs_paint(root.id());
        }

        window_info
    }

    /// Set window size and resize compositor
    pub fn resize(&mut self, new_size: Size) {
        self.select_popup_input_synced = false;
        if new_size != self.window_size {
            self.drop_context_menus();
        }
        self.window_size = new_size;
        crate::graphics::set_current_scale_milli(self.scale_milli);
        if let Some(ref mut paint_renderer) = self.paint_renderer {
            paint_renderer.resize(new_size, self.scale_milli);
        }
        self.paint_backend.resize(new_size, self.scale_milli);
        self.last_paint_bounds.clear();
        self.paint_damage = None;
        self.only_resized |= !self.paint_needs_full;
        self.paint_needs_full = true;
        self.window_backdrop_cache = None;
        self.layer_store.clear();
        self.retained_ctx.clear();
        self.retained_backdrop = None;
        self.last_direct_scene = None;


        // Mark entire tree for relayout
        // Note: In a full implementation, we would mark specific elements
        if let Some(root) = self.element_tree.root() {
            self.pipeline_owner.mark_needs_layout(root.id());
        }
    }

    fn sync_select_popup_viewports(&mut self) -> bool {
        #[cfg(test)]
        {
            self.paint_test_counters.popup_viewport_syncs += 1;
        }
        fn visit(
            element: &mut dyn Element,
            around: Space,
            viewport: Rect,
            active: &mut bool,
        ) -> bool {
            *active |= RenderingPipeline::shows_select_popup(element);
            let space = around.enter(element);
            let mut changed = false;
            if let Some(select) = element.render_object_mut().and_then(|ro| {
                ro.as_any_mut()
                    .downcast_mut::<crate::views::SelectRenderObject>()
            }) {
                if select.set_popup_viewport(space.local_rect(viewport)) {
                    changed = true;
                }
            }
            let around = space.children_of(element);
            for child in element.visit_children_mut() {
                changed |= visit(child.as_mut(), around, viewport, active);
            }
            changed
        }
        self.select_overlay_active = false;
        if self
            .scene_metadata
            .selects_and_windows(&self.element_tree)
            .is_some_and(|(selects, _)| selects == 0)
        {
            self.select_popup_input_synced = true;
            return false;
        }
        let viewport = crate::geometry::safe_area_rect(self.window_size, self.safe_area_insets());
        let changed = self.element_tree.root_mut().is_some_and(|root| {
            visit(
                root.as_mut(),
                Space::WINDOW,
                viewport,
                &mut self.select_overlay_active,
            )
        });
        self.select_popup_input_synced = true;
        self.paint_needs_full |= changed;
        changed
    }

    /// Render a frame like [`Self::render_for_present`] and return its picture.
    ///
    /// Returns `None` if nothing changed, and for a backend that presents its
    /// frames by itself.
    pub fn render(&mut self) -> Option<&Buffer> {
        self.render_with_damage().map(|(buffer, _)| buffer)
    }

    fn render_paint_path(
        &mut self,
        background_color: crate::color::Color,
    ) -> crate::error::Result<PresentedFrame<'_>> {
        self.refresh_backdrop_dependency();
        if self.scene_reads_backdrop
            || self.scene_has_opacity
            || !self.paint_backend.uses_cpu_picture_cache()
        {
            return self.render_direct_paint_path(background_color);
        }
        let size = self.window_size;
        let scale = self.scale_milli;
        let window = Space::of_pictures(scale);
        let creating_renderer = self.paint_renderer.is_none();
        let has_paint_extensions = self.scene_has_extensions;
        let deferred_window_backdrop = self.deferred_window_backdrop();
        let window_backdrop_retained =
            deferred_window_backdrop.is_some_and(|(backdrop, origin)| {
                self.window_backdrop_cache.as_ref().is_some_and(|cached| {
                    cached.backdrop == backdrop
                        && cached.origin == origin
                        && cached.scale_milli == self.scale_milli
                })
            });

        if self.paint_renderer.is_none() {
            self.paint_renderer = Some(CpuPaintRenderer::new(size, scale, background_color));
        }

        let has_select_overlay = self
            .element_tree
            .root()
            .is_some_and(Self::subtree_has_select_overlay);
        #[cfg(test)]
        let dense_update = self.pipeline_owner.last_paint_ids().len() > MAX_PARTIAL_PAINT_IDS;
        let menu_damage = core::mem::take(&mut self.context_menu_damage);
        // Nothing but a menu moved, so only its place needs painting.
        let only_menu = !menu_damage.is_empty()
            && self.pipeline_owner.last_paint_ids().is_empty()
            && self.pipeline_owner.last_composite_ids().is_empty();
        let mut force_full = self.paint_needs_full
            || (self.shows_context_menu() && !only_menu)
            || (has_select_overlay && !self.pipeline_owner.last_composite_ids().is_empty())
            || creating_renderer
            || self.paint_background_color != Some(background_color)
            || self.last_paint_ids_require_full_refresh();

        // A menu that just went away leaves a place that did not scroll.
        if !has_paint_extensions
            && !force_full
            && menu_damage.is_empty()
            && self.pipeline_owner.last_paint_ids().is_empty()
            && !self.pipeline_owner.last_composite_ids().is_empty()
            && self.only_pictures_moved()
        {
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RetainedComposite] candidate composite_ids={} root_valid={} paint_needs_full={}",
                    self.pipeline_owner.last_composite_ids().len(),
                    self.layer_store.root_graph_valid_for(size, scale),
                    self.paint_needs_full,
                );
            }
            if self.layer_store.root_graph_valid_for(size, scale) {
                if self.prepare_retained_composite_path(background_color, window_backdrop_retained)
                {
                    return self.render_prepared_retained_composite(background_color);
                }
                if crate::debug::repaint_boundary_log_enabled() {
                    crate::logln!(
                        "[RetainedComposite] fallback reason=retained-path-failed composite_ids={}",
                        self.pipeline_owner.last_composite_ids().len(),
                    );
                }
            } else if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RetainedComposite] fallback reason=root-invalid composite_ids={}",
                    self.pipeline_owner.last_composite_ids().len(),
                );
            }
            force_full = true;
            self.paint_needs_full = true;
            self.only_resized = false;
        }

        self.dirty_scratch.clear_for_frame();
        self.dirty_scratch
            .ids
            .extend_from_slice(self.pipeline_owner.last_paint_ids());
        // What scrolled moved its pixels, whatever else is painted as well.
        self.dirty_scratch
            .ids
            .extend_from_slice(self.pipeline_owner.last_composite_ids());
        self.dirty_scratch.ids.sort_unstable();
        self.dirty_scratch.ids.dedup();

        #[cfg(test)]
        if dense_update {
            self.paint_test_counters.dense_damage_updates += 1;
        }

        let mut has_dirty_rects = !force_full;
        if has_dirty_rects {
            self.widen_moved_paint_bounds();
            Self::paint_dirty_rects_into(
                window,
                &self.element_tree,
                &self.last_paint_bounds,
                &self.dirty_scratch.ids,
                self.pipeline_owner.last_self_paint_ids(),
                &mut self.dirty_scratch.path,
                &mut self.dirty_scratch.rects,
            );
            self.dirty_scratch.rects.extend_from_slice(&menu_damage);
            if window_backdrop_retained && let Some((backdrop, origin)) = deferred_window_backdrop {
                let body = backdrop.window_geometry_rect(origin);
                self.dirty_scratch.rects.retain_mut(|rect| {
                    let Some(intersection) = Self::intersect_paint_bounds(*rect, body) else {
                        return false;
                    };
                    *rect = intersection;
                    true
                });
            }
            if !self.dirty_scratch.rects.is_empty() {
                Self::merge_overlapping_rects(&mut self.dirty_scratch.rects);
                let partial = Self::present_damage_rects_into(
                    &self.dirty_scratch.rects,
                    size,
                    scale,
                    &mut self.dirty_scratch.damage,
                );
                self.store_paint_damage(partial);
            } else {
                self.dirty_scratch.damage.clear();
                self.store_paint_damage(true);
            }
        } else {
            self.paint_damage = None;
        }

        // Presentation may expand/coalesce damage or choose a full redraw.
        // Paint everything the backend will clear, including unchanged pixels
        // in the gaps between dirty rectangles.
        has_dirty_rects = has_dirty_rects && self.paint_damage.is_some();

        self.invalidate_repaint_boundary_caches();
        let layer_generation = self.layer_store.begin_rebuild();

        #[cfg(test)]
        {
            self.paint_test_counters.paint_context_news += 1;
        }
        let mut ctx = PaintContext::new();
        let damage_clip = has_dirty_rects.then_some(self.dirty_scratch.rects.as_slice());
        // Transparent pixels need every ancestor and overlapping sibling in
        // paint order. Reuse the complete retained scene, while the backend
        // clears and composites only the damaged output rectangles.
        let walk_damage = if background_color.a < 1.0 && !window_backdrop_retained {
            None
        } else {
            damage_clip
        };
        if let Some(root) = self.element_tree.root() {
            let Some(paint_renderer) = self.paint_renderer.as_mut() else {
                return Err(crate::error::Error::RenderError);
            };
            Self::paint_deferred_window_backdrop(
                &mut ctx,
                deferred_window_backdrop,
                damage_clip,
                &mut self.window_backdrop_cache,
                paint_renderer,
                self.scale_milli,
                #[cfg(test)]
                &mut self.paint_test_counters,
            );
            Self::walk_and_paint(
                &mut ctx,
                root,
                Point::ZERO,
                walk_damage,
                &mut self.layer_store,
                paint_renderer,
                self.scale_milli,
                layer_generation,
                #[cfg(test)]
                &mut self.paint_test_counters,
            );
            Self::paint_select_overlays(&mut ctx, root, Space::WINDOW, damage_clip);
            let menus = [&self.leaving_context_menu, &self.context_menu];
            for popup in menus.into_iter().flatten() {
                popup.paint(&mut ctx);
            }
        }
        if walk_damage.is_none() {
            if let Some(root) = self.element_tree.root() {
                if has_paint_extensions {
                    Self::rebuild_root_layer_refs(
                        root,
                        self.window_size,
                        self.scale_milli,
                        layer_generation,
                        &mut self.layer_store,
                    );
                } else if let Some(paint_renderer) = self.paint_renderer.as_mut() {
                    Self::rebuild_root_layer_graph(
                        root,
                        self.window_size,
                        self.scale_milli,
                        layer_generation,
                        &mut self.layer_store,
                        paint_renderer,
                        #[cfg(test)]
                        &mut self.paint_test_counters,
                    );
                }
            }
            self.layer_store.prune_unmarked(layer_generation);
        }

        self.paint_needs_full = false;
        self.only_resized = false;
        self.paint_background_color = Some(background_color);
        self.last_paint_bounds.clear();
        self.moved_ids.clear();
        if let Some(root) = self.element_tree.root() {
            Self::collect_paint_bounds(root, window, None, &mut self.last_paint_bounds);
        }

        // A view can be painted again without a visible pixel to change.
        if self.paint_damage.as_ref().is_some_and(Vec::is_empty) {
            return Ok(PresentedFrame::Idle);
        }

        let physical_damage = self.paint_damage.as_deref();
        let backend_frame =
            match self
                .paint_backend
                .render(&ctx, background_color, damage_clip, physical_damage)
            {
                Ok(frame) => frame,
                Err(error) => {
                    self.paint_needs_full = true;
                    self.only_resized = false;
                    return Err(error);
                }
            };
        match backend_frame {
            BackendFrame::Cpu { buffer } => Ok(PresentedFrame::Cpu {
                buffer,
                damage: physical_damage,
            }),
            BackendFrame::External => Ok(PresentedFrame::External),
        }
    }

    fn refresh_painted_metadata(&mut self) {
        // Focus/keyboard avoidance and the preparation for painting can produce
        // more work during prepaint. Read the final facts on those painted branches;
        // do not assume that paint-command metadata stayed unchanged.
        let self_ids = self.pipeline_owner.last_self_paint_ids();
        let mut scope = core::mem::take(&mut self.metadata_changes);
        scope.branches.clear();
        scope.branches.extend(
            self.pipeline_owner
                .last_paint_ids()
                .iter()
                .copied()
                .filter(|id| !self_ids.contains(id))
                // Nothing was laid out since these were looked at.
                .filter(|id| {
                    let laid_out = self.pipeline_owner.last_layout_ids();
                    laid_out.binary_search(id).is_err()
                }),
        );
        scope.laid_out.clear();
        scope
            .branches
            .extend_from_slice(self.pipeline_owner.last_children_ids());
        scope.branches.sort_unstable();
        scope.branches.dedup();
        scope.self_paint.clear();
        scope.self_paint.extend_from_slice(self_ids);
        scope
            .self_paint
            .extend_from_slice(self.pipeline_owner.last_composite_ids());
        scope.geometry = false;
        let changes = self.scene_metadata.sync(&self.element_tree, &scope);
        self.metadata_changes = scope;
        changes.note();
        if changes.topology || changes.popup {
            self.select_popup_input_synced = false;
        }
    }

    fn refresh_backdrop_dependency(&mut self) {
        let (reads_backdrop, has_extensions, has_opacity) = self.scene_metadata.dependencies();
        self.scene_has_extensions = has_extensions;
        // The first backdrop reader that comes, or the last one that goes, damages
        // only its own place. But a backend with kept pictures draws without them
        // meanwhile. Pictures are on whole pixels and cut off what reaches beyond
        // them, so the rest of the window does not look quite the same.
        let changes_route = reads_backdrop != self.scene_reads_backdrop
            && self.paint_backend.uses_cpu_picture_cache();
        if changes_route || has_opacity != self.scene_has_opacity {
            self.layer_store.clear();
            self.paint_needs_full = true;
            self.only_resized = false;
        }
        self.scene_reads_backdrop = reads_backdrop;
        self.scene_has_opacity = has_opacity;
    }

    /// GPU backends and backdrop-dependent CPU scenes encode commands directly. Repaint
    /// boundaries remain useful for the CPU fallback but must not turn native
    /// GPU rendering into a rasterize/upload loop on each scroll frame.
    fn render_direct_paint_path(
        &mut self,
        background_color: crate::color::Color,
    ) -> crate::error::Result<PresentedFrame<'_>> {
        let started = crate::debug::frame_log_enabled().then(crate::clock::Instant::now);
        let force_recording_rebuild =
            self.paint_needs_full || self.paint_background_color != Some(background_color);
        self.dirty_scratch.clear_for_frame();
        self.dirty_scratch
            .ids
            .extend_from_slice(self.pipeline_owner.last_paint_ids());
        self.dirty_scratch
            .ids
            .extend_from_slice(self.pipeline_owner.last_composite_ids());
        self.dirty_scratch.ids.sort_unstable();
        self.dirty_scratch.ids.dedup();
        if self.paint_backend.supports_retained_display_lists() {
            for id in &self.dirty_scratch.ids {
                // Popup bounds saved after the previous frame take precedence.
                if !self.last_paint_bounds.contains_key(id)
                    && let Some(bounds) = self.retained_paint.bounds(*id)
                {
                    self.last_paint_bounds.insert(*id, bounds);
                }
            }
        }
        let force_full = force_recording_rebuild;
        let rebuild_recordings = force_full
            && !(self.only_resized && self.paint_background_color == Some(background_color));
        let menu_damage = core::mem::take(&mut self.context_menu_damage);
        if !force_full
            && !self.direct_paint_deferred
            && self.dirty_scratch.ids.is_empty()
            && menu_damage.is_empty()
        {
            return Ok(PresentedFrame::Idle);
        }
        if force_full {
            self.paint_damage = None;
        } else {
            Self::paint_dirty_rects_into(
                Space::WINDOW,
                &self.element_tree,
                &self.last_paint_bounds,
                &self.dirty_scratch.ids,
                self.pipeline_owner.last_self_paint_ids(),
                &mut self.dirty_scratch.path,
                &mut self.dirty_scratch.rects,
            );
            self.dirty_scratch.rects.extend_from_slice(&menu_damage);
            Self::merge_overlapping_rects(&mut self.dirty_scratch.rects);
            let partial = Self::present_damage_rects_into(
                &self.dirty_scratch.rects,
                self.window_size,
                self.scale_milli,
                &mut self.dirty_scratch.damage,
            );
            self.store_paint_damage(partial);
        }
        let mut window_may_have_changed = !self.pipeline_owner.last_paint_ids().is_empty();
        if self.paint_backend.supports_retained_display_lists() {
            if let Some(root) = self.element_tree.root() {
                if force_recording_rebuild
                    || !self.pipeline_owner.last_paint_ids().is_empty()
                    || self.retained_paint.has_deferred_paint()
                {
                    // Self-only updates cannot move geometry or introduce children.
                    // Flush all pending offscreen paint on any other kind of frame.
                    let defer = !force_recording_rebuild
                        && !self.pipeline_owner.last_paint_ids().is_empty()
                        && self.pipeline_owner.last_paint_ids().len()
                            == self.pipeline_owner.last_self_paint_ids().len()
                        && self.pipeline_owner.last_composite_ids().is_empty()
                        && self.pipeline_owner.last_children_ids().is_empty()
                        && !self.scene_reads_backdrop
                        && !self.scene_has_extensions
                        && self
                            .last_direct_scene
                            .as_ref()
                            .is_some_and(|s| s.is_self_contained() && !s.has_extensions());
                    let branches_synced = !force_recording_rebuild
                        && !self.pipeline_owner.last_geometry_changed()
                        && self.pipeline_owner.last_children_ids().is_empty()
                        && self.pipeline_owner.last_composite_ids().is_empty()
                        && self.retained_paint.try_sync_branches(
                            &self.element_tree,
                            &self.dirty_scratch.ids,
                            self.pipeline_owner.last_self_paint_ids(),
                        );
                    window_may_have_changed =
                        !branches_synced || self.retained_paint.recorded_window();
                    if !branches_synced {
                        self.retained_paint.sync_tree(
                            root,
                            self.pipeline_owner.last_paint_ids(),
                            self.pipeline_owner.last_self_paint_ids(),
                            self.pipeline_owner.last_children_ids(),
                            self.pipeline_owner.last_layout_ids(),
                            rebuild_recordings,
                            defer.then_some(Rect::from_xywh(
                                0.,
                                0.,
                                self.window_size.width,
                                self.window_size.height,
                            )),
                            // While a window is dragged to another size, only
                            // what shows has to keep up. The rest follows with
                            // the next frame of any other kind.
                            (force_full && !rebuild_recordings && !self.scene_has_extensions)
                                .then_some(Rect::new(Point::ZERO, self.window_size)),
                        );
                    }
                }
                let retained_paint = &mut self.retained_paint;
                self.element_tree
                    .visit_elements(self.pipeline_owner.last_composite_ids(), &mut |element| {
                        retained_paint.sync_composite(element)
                    });
            }
        }
        if !self.direct_paint_deferred && self.paint_damage.as_ref().is_some_and(Vec::is_empty) {
            return Ok(PresentedFrame::Idle);
        }
        if force_recording_rebuild || window_may_have_changed {
            self.direct_backdrop_absent = false;
        }
        let deferred_backdrop = if self.direct_backdrop_absent {
            None
        } else {
            let backdrop = self.deferred_window_backdrop();
            self.direct_backdrop_absent = backdrop.is_none();
            backdrop
        };
        let mut ctx = PaintContext::new();
        // Record the complete ordered scene. Damage limits raster work, not
        // which earlier paint is available to a destination-reading operation.
        let damage = None;
        if let Some(root) = self.element_tree.root() {
            if let Some((backdrop, origin)) = deferred_backdrop {
                if self.paint_backend.supports_retained_display_lists() {
                    if self
                        .retained_backdrop
                        .as_ref()
                        .is_none_or(|old| old.backdrop != backdrop || old.origin != origin)
                    {
                        let shadows = backdrop.retained_shadow_lists();
                        let mut body = PaintContext::new();
                        backdrop.paint_body(&mut body, Point::ZERO);
                        self.retained_backdrop = Some(RetainedWindowBackdrop {
                            backdrop,
                            origin,
                            shadows,
                            body: body.into_display_list(),
                        });
                    }
                    let cached = self.retained_backdrop.as_ref().unwrap();
                    backdrop.paint_retained(
                        &mut ctx,
                        origin,
                        damage,
                        &cached.shadows,
                        &cached.body,
                    );
                } else {
                    backdrop.paint(&mut ctx, origin);
                }
            }
            if self.paint_backend.supports_retained_display_lists() {
                let ground = match deferred_backdrop {
                    Some((backdrop, origin)) => Some(backdrop.ground(origin)),
                    None => Some(Ground::everywhere(background_color)),
                };
                self.retained_paint.update_grounds(ground);
                self.retained_paint.replay(&mut ctx, damage);
            } else {
                Self::walk_direct_paint(&mut ctx, root, Point::ZERO, damage);
            }
            if self.select_overlay_active {
                Self::paint_select_overlays(&mut ctx, root, Space::WINDOW, damage);
            }
        }
        let menus = [&self.leaving_context_menu, &self.context_menu];
        for popup in menus.into_iter().flatten() {
            popup.paint(&mut ctx);
        }
        let scene = ctx.into_display_list();
        let ctx = scene.context();
        if !force_full {
            let viewport = Rect::new(Point::ZERO, self.window_size);
            let changes = if self.paint_backend.supports_retained_display_lists() {
                self.last_direct_scene
                    .as_ref()
                    .and_then(|old| scene.damage_since_within(old, self.scale_milli, viewport))
            } else {
                Some(self.dirty_scratch.rects.clone())
            };
            if let Some(changes) = changes {
                self.paint_damage = Self::dependency_damage_rects(
                    ctx,
                    &changes,
                    viewport,
                    self.scale_milli,
                    self.paint_backend.repairs_backdrops_locally(),
                );
                self.dirty_scratch.rects =
                    self.paint_damage.as_ref().map_or_else(Vec::new, |damage| {
                        let scale = self.scale_milli.max(1) as f32 / 1000.;
                        damage
                            .iter()
                            .map(|&(x, y, w, h)| {
                                Rect::from_xywh(
                                    x as f32 / scale,
                                    y as f32 / scale,
                                    w as f32 / scale,
                                    h as f32 / scale,
                                )
                            })
                            .collect()
                    });
            } else {
                self.paint_damage = None;
            }
        }
        self.last_paint_bounds.clear();
        if self.paint_backend.supports_retained_display_lists() {
            if self.select_overlay_active
                && let Some(root) = self.element_tree.root()
            {
                Self::collect_select_overlay_bounds(
                    root,
                    Space::WINDOW,
                    &mut self.last_paint_bounds,
                );
            }
        } else if let Some(root) = self.element_tree.root() {
            Self::collect_paint_bounds(root, Space::WINDOW, None, &mut self.last_paint_bounds);
        }
        if self.paint_damage.as_ref().is_some_and(Vec::is_empty) {
            self.last_direct_scene = Some(alloc::sync::Arc::clone(&scene));
            self.direct_paint_deferred = false;
            self.paint_needs_full = false;
            self.only_resized = false;
            self.paint_background_color = Some(background_color);
            return Ok(PresentedFrame::Idle);
        }
        let damage = self
            .paint_damage
            .as_ref()
            .map(|_| self.dirty_scratch.rects.as_slice());
        let physical_damage = self.paint_damage.as_deref();
        let prepare_us = started.map(|start| start.elapsed().as_micros());
        let backend_started = started.map(|_| crate::clock::Instant::now());
        let supports_retained = self.paint_backend.supports_retained_display_lists();
        let result = self
            .paint_backend
            .render(&ctx, background_color, damage, physical_damage);
        if let Some(start) = backend_started {
            crate::logln!(
                "[ScrollTiming] prepare_us={} backend_us={}",
                prepare_us.unwrap_or_default(),
                start.elapsed().as_micros()
            );
        }
        match result {
            Ok(frame) => {
                // Damage is relative to the last accepted picture, never a
                // merely encoded revision whose target was still occupied.
                self.last_direct_scene = Some(alloc::sync::Arc::clone(&scene));
                self.direct_paint_deferred = false;
                self.paint_needs_full = false;
                self.only_resized = false;
                self.paint_background_color = Some(background_color);
                match frame {
                    BackendFrame::External => Ok(PresentedFrame::External),
                    BackendFrame::Cpu { buffer } => Ok(PresentedFrame::Cpu {
                        buffer,
                        damage: physical_damage,
                    }),
                }
            }
            Err(error) => {
                let deferred =
                    matches!(error, crate::error::Error::RenderDeferred) && supports_retained;
                self.direct_paint_deferred = deferred;
                // Rejected accepted-prefix work still requires full recovery.
                // Clean deferral preserves a genuine pre-existing full repair.
                self.paint_needs_full = !deferred || force_recording_rebuild;
                self.only_resized &= deferred;
                Err(error)
            }
        }
    }

    fn walk_direct_paint<'a>(
        ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        origin: Point,
        damage: Option<&[Rect]>,
    ) {
        let opacity = element.render_object().map_or(1.0, |r| r.subtree_opacity());
        let previous_opacity = ctx.push_subtree_opacity(opacity);
        let abs = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );
        if damage
            .is_none_or(|rects| Self::overlaps_any(Self::element_paint_bounds(element, abs), rects))
        {
            Self::paint_element_self(ctx, element, abs);
        }
        let clip = Self::clip_for_element(element, abs);
        if let Some((rect, radius)) = clip {
            ctx.push_rounded_clip(rect, radius);
        }
        if let Some(transform) = subtree_transform(element) {
            let mut inner = PaintContext::new();
            for child in element.children() {
                Self::walk_direct_paint(&mut inner, child.as_ref(), Point::ZERO, None);
            }
            if !inner.is_empty() {
                ctx.draw_transformed(transform.placed_at(abs), inner.into_display_list());
            }
        } else {
            for child in element.children() {
                Self::walk_direct_paint(ctx, child.as_ref(), abs, damage);
            }
        }
        Self::paint_element_overlay(ctx, element, abs);
        if clip.is_some() {
            ctx.pop_clip();
        }
        ctx.restore_subtree_opacity(previous_opacity);
    }

    fn prepare_retained_composite_path(
        &mut self,
        background_color: crate::color::Color,
        include_window_backdrop: bool,
    ) -> bool {
        self.dirty_scratch.clear_for_frame();
        self.dirty_scratch
            .ids
            .extend_from_slice(self.pipeline_owner.last_composite_ids());
        self.dirty_scratch.ids.sort_unstable();
        self.dirty_scratch.ids.dedup();

        let Some(root) = self.element_tree.root() else {
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!("[RetainedComposite] fail reason=no-root");
            }
            return false;
        };
        let window = Space::of_pictures(self.scale_milli);
        self.dirty_scratch.rects.clear();
        for index in 0..self.dirty_scratch.ids.len() {
            self.dirty_scratch.path.clear();
            let dirty_id = self.dirty_scratch.ids[index];
            if !self
                .element_tree
                .find_path_ids_into(dirty_id, &mut self.dirty_scratch.path)
            {
                if crate::debug::repaint_boundary_log_enabled() {
                    crate::logln!(
                        "[RetainedComposite] fail reason=path-not-found dirty_id={}",
                        dirty_id.get(),
                    );
                }
                return false;
            }
            if self
                .element_tree
                .element_and_absolute_origin_for_path(&self.dirty_scratch.path)
                .is_none()
            {
                if crate::debug::repaint_boundary_log_enabled() {
                    crate::logln!(
                        "[RetainedComposite] fail reason=origin-resolution dirty_id={}",
                        dirty_id.get(),
                    );
                }
                return false;
            }
            if let Some(current_bounds) = Self::element_paint_bounds_for_path(
                window,
                &self.element_tree,
                &self.dirty_scratch.path,
            ) {
                self.dirty_scratch.rects.push(current_bounds);
            }
            if let Some(old_bounds) = self.last_paint_bounds.get(&dirty_id)
                && !Self::paint_bounds_is_empty(*old_bounds)
            {
                self.dirty_scratch.rects.push(*old_bounds);
            }
            if Self::sync_retained_layer_offsets_for_path_target(
                root,
                &self.dirty_scratch.path,
                &mut self.layer_store,
                #[cfg(test)]
                &mut self.paint_test_counters,
            ) {
                continue;
            }
            #[cfg(test)]
            {
                self.paint_test_counters.retained_sync_fallbacks += 1;
            }
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RetainedComposite] fallback reason=localized-sync-failed dirty_id={}",
                    dirty_id.get(),
                );
            }
            if !Self::sync_retained_layer_offsets_along_path(
                root,
                Point::ZERO,
                None,
                LayerId::Root,
                &self.dirty_scratch.path,
                0,
                &mut self.layer_store,
                #[cfg(test)]
                &mut self.paint_test_counters,
            ) {
                if crate::debug::repaint_boundary_log_enabled() {
                    crate::logln!(
                        "[RetainedComposite] fail reason=recursive-sync dirty_id={}",
                        dirty_id.get(),
                    );
                }
                return false;
            }
        }
        if self.dirty_scratch.rects.is_empty() {
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!("[RetainedComposite] fail reason=empty-dirty-rects");
            }
            return false;
        }
        Self::merge_overlapping_rects(&mut self.dirty_scratch.rects);
        let partial = Self::present_damage_rects_into(
            &self.dirty_scratch.rects,
            self.window_size,
            self.scale_milli,
            &mut self.dirty_scratch.damage,
        );
        self.store_paint_damage(partial);

        self.retained_ctx.clear();
        if include_window_backdrop {
            let Some(cached_backdrop) = self.window_backdrop_cache.as_ref() else {
                return false;
            };
            Self::paint_cached_window_backdrop(
                &mut self.retained_ctx,
                cached_backdrop,
                Some(self.dirty_scratch.rects.as_slice()),
            );
        }
        if !Self::composite_layer_container(
            &mut self.retained_ctx,
            &self.layer_store,
            LayerId::Root,
            Point::ZERO,
        ) {
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!("[RetainedComposite] fail reason=command-composite");
            }
            return false;
        }

        #[cfg(test)]
        {
            self.paint_test_counters.retained_composites += 1;
        }

        if crate::debug::repaint_boundary_log_enabled() {
            crate::logln!(
                "[RetainedComposite] success composite_ids={} dirty_rects={} partial_damage={}",
                self.dirty_scratch.ids.len(),
                self.dirty_scratch.rects.len(),
                partial,
            );
        }

        self.paint_needs_full = false;
        self.only_resized = false;
        self.paint_background_color = Some(background_color);
        Self::update_paint_bounds_for_ids(
            window,
            &self.element_tree,
            &self.dirty_scratch.ids,
            &mut self.dirty_scratch.path,
            &mut self.last_paint_bounds,
        );
        for id in &self.dirty_scratch.ids {
            if !self.moved_ids.contains(id) {
                self.moved_ids.push(*id);
            }
        }

        true
    }

    /// Where a dirty element was is not known if what it is in was moved since.
    /// It can only have been where that shows its content.
    fn widen_moved_paint_bounds(&mut self) {
        if self.moved_ids.is_empty() {
            return;
        }
        for id in &self.dirty_scratch.ids {
            let path = &mut self.dirty_scratch.path;
            if self.element_tree.find_path_ids_into(*id, path)
                && let Some(around) = (path.iter()).find(|id| self.moved_ids.contains(id))
                && let Some(bounds) = self.last_paint_bounds.get(around)
            {
                self.last_paint_bounds.insert(*id, *bounds);
            }
        }
        self.moved_ids.clear();
    }

    fn render_prepared_retained_composite(
        &mut self,
        background_color: crate::color::Color,
    ) -> crate::error::Result<PresentedFrame<'_>> {
        if self.paint_damage.as_ref().is_some_and(Vec::is_empty) {
            self.retained_ctx.clear();
            return Ok(PresentedFrame::Idle);
        }
        let partial = self.paint_damage.is_some();
        let damage_clip = partial.then_some(self.dirty_scratch.rects.as_slice());
        let physical_damage = self.paint_damage.as_deref();
        let backend_frame = match self.paint_backend.render(
            &self.retained_ctx,
            background_color,
            damage_clip,
            physical_damage,
        ) {
            Ok(frame) => frame,
            Err(error) => {
                self.retained_ctx.clear();
                self.paint_needs_full = true;
                self.only_resized = false;
                return Err(error);
            }
        };
        self.retained_ctx.clear();
        let frame = match backend_frame {
            BackendFrame::Cpu { buffer } => PresentedFrame::Cpu {
                buffer,
                damage: physical_damage,
            },
            BackendFrame::External => PresentedFrame::External,
        };
        Ok(frame)
    }

    /// Whether what moved is drawn from pictures of its own. Otherwise it is part
    /// of the picture around it, which shows it at its old place.
    fn only_pictures_moved(&self) -> bool {
        fn is_picture(element: &dyn Element) -> bool {
            match element.render_object() {
                Some(object) => object.repaint_boundary_size().is_some(),
                None => element.children().iter().all(|child| is_picture(&**child)),
            }
        }
        let mut only_pictures = true;
        self.element_tree.visit_elements(
            self.pipeline_owner.last_composite_ids(),
            &mut |element| {
                only_pictures &= element.children().iter().all(|child| is_picture(&**child));
            },
        );
        only_pictures
    }

    fn last_paint_ids_require_full_refresh(&self) -> bool {
        let ids = self.pipeline_owner.last_paint_ids();
        let mut found = 0;
        let mut untracked = false;
        self.element_tree.visit_elements(ids, &mut |element| {
            found += 1;
            untracked = untracked
                || !self.last_paint_bounds.contains_key(&element.id())
                || Self::subtree_has_untracked_retained_boundary(element, &self.last_paint_bounds);
        });
        untracked || found != ids.len()
    }

    fn subtree_has_untracked_retained_boundary(
        element: &dyn Element,
        last_paint_bounds: &BTreeMap<ElementId, Rect>,
    ) -> bool {
        element.children().iter().any(|child| {
            let child = child.as_ref();
            let is_retained_boundary = child
                .render_object()
                .and_then(|render_object| render_object.repaint_boundary_size())
                .is_some();
            (is_retained_boundary && !last_paint_bounds.contains_key(&child.id()))
                || Self::subtree_has_untracked_retained_boundary(child, last_paint_bounds)
        })
    }

    fn walk_and_paint<'a>(
        ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        origin: Point,
        damage_rects: Option<&[Rect]>,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) {
        #[cfg(test)]
        {
            paint_test_counters.walk_and_paint_calls += 1;
        }
        let abs = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );
        let paint_bounds = Self::element_paint_bounds(element, abs);
        let should_paint_self = damage_rects
            .map(|rects| Self::overlaps_any(paint_bounds, rects))
            .unwrap_or(true);
        if should_paint_self {
            Self::paint_element_self(ctx, element, abs);
        }
        let clip = Self::clip_for_element(element, abs);
        let mut painted_boundary = false;

        if let Some((rect, radius)) = clip {
            ctx.push_rounded_clip(rect, radius);
        }

        if should_paint_self {
            painted_boundary = Self::paint_repaint_boundary(
                ctx,
                element,
                abs,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                #[cfg(test)]
                paint_test_counters,
            );
        }

        if !painted_boundary {
            for child in element.children() {
                Self::walk_and_paint(
                    ctx,
                    child.as_ref(),
                    abs,
                    damage_rects,
                    layer_store,
                    paint_renderer,
                    scale_milli,
                    layer_generation,
                    #[cfg(test)]
                    paint_test_counters,
                );
            }
        }

        Self::paint_element_overlay(ctx, element, abs);

        if clip.is_some() {
            ctx.pop_clip();
        }
    }

    fn paint_repaint_boundary<'a>(
        ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        abs: Point,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        if Self::subtree_emits_paint_extension(element) {
            return false;
        }
        let Some(render_object) = element.render_object() else {
            return false;
        };
        let Some(size) = render_object.repaint_boundary_size() else {
            return false;
        };
        let max_cache_pixels = render_object
            .repaint_boundary_max_cache_pixels()
            .unwrap_or(MAX_REPAINT_BOUNDARY_CACHE_PIXELS);

        let Some((physical_width, physical_height, physical_pixels)) =
            Self::repaint_boundary_physical_size(size, scale_milli)
        else {
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RepaintBoundary] skip id={} reason=invalid-size logical={}x{}",
                    element.id().get(),
                    size.width,
                    size.height
                );
            }
            return false;
        };

        if physical_pixels > max_cache_pixels {
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RepaintBoundary] skip id={} reason=too-large logical={}x{} physical={}x{} pixels={} max={}",
                    element.id().get(),
                    size.width,
                    size.height,
                    physical_width,
                    physical_height,
                    physical_pixels,
                    max_cache_pixels
                );
            }
            return false;
        }

        let layer_id = LayerId::Boundary(element.id());
        let rebuild_reason = if !layer_store.is_valid_for(layer_id, size, scale_milli) {
            match layer_store.container(layer_id) {
                None => Some("miss"),
                Some(container) if container.logical_size != size => Some("size-changed"),
                Some(container) if container.scale_milli != scale_milli => Some("scale-changed"),
                Some(container) if !container.valid => Some("dirty"),
                Some(_) => Some("chunk-dirty"),
            }
        } else {
            None
        };

        if let Some(reason) = rebuild_reason {
            #[cfg(test)]
            {
                paint_test_counters.boundary_rebuilds += 1;
            }
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RepaintBoundary] rebuild id={} reason={} logical={}x{} physical={}x{} pixels={}",
                    element.id().get(),
                    reason,
                    size.width,
                    size.height,
                    physical_width,
                    physical_height,
                    physical_pixels
                );
            }
            if !Self::rebuild_boundary_layer(
                element,
                size,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                #[cfg(test)]
                paint_test_counters,
            ) {
                if crate::debug::repaint_boundary_log_enabled() {
                    crate::logln!(
                        "[RepaintBoundary] skip id={} reason=empty",
                        element.id().get()
                    );
                }
                return false;
            }
        } else {
            // Keep composite_layer_container as the single z-order compositor for
            // this retained subtree. On a parent cache hit, child boundary layers
            // still need an independent cache-check/rebuild pass, but they must
            // not emit their own draw commands here or they would be composited
            // twice. Non-boundary descendants remain part of this boundary's
            // retained picture chunks and are intentionally skipped.
            Self::ensure_descendant_boundary_layers(
                element,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                #[cfg(test)]
                paint_test_counters,
            );
            layer_store.mark_container_subtree(layer_id, layer_generation);
            if crate::debug::repaint_boundary_log_enabled() {
                crate::logln!(
                    "[RepaintBoundary] hit id={} logical={}x{} physical={}x{} pixels={}",
                    element.id().get(),
                    size.width,
                    size.height,
                    physical_width,
                    physical_height,
                    physical_pixels
                );
            }
        }

        Self::composite_layer_container(ctx, layer_store, layer_id, abs)
    }

    fn repaint_boundary_physical_size(size: Size, scale_milli: u32) -> Option<(u32, u32, u64)> {
        if size.width <= 0.0
            || size.height <= 0.0
            || !size.width.is_finite()
            || !size.height.is_finite()
        {
            return None;
        }

        let width = Self::scale_len(libm::ceilf(size.width) as u32, scale_milli);
        let height = Self::scale_len(libm::ceilf(size.height) as u32, scale_milli);
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        Some((width, height, pixels))
    }

    fn rebuild_boundary_layer<'a>(
        element: &'a dyn Element,
        size: Size,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        let owner = element.id();
        let container_id = LayerId::Boundary(owner);
        layer_store.begin_container_rebuild(
            container_id,
            Some(owner),
            size,
            scale_milli,
            layer_generation,
        );
        let mut chunk_ctx = PaintContext::new();
        #[cfg(test)]
        {
            paint_test_counters.paint_context_news += 1;
        }
        let mut next_ordinal = 0u16;
        let mut painted = false;

        for child in element.children() {
            if Self::build_boundary_walk(
                &mut chunk_ctx,
                child.as_ref(),
                Point::ZERO,
                None,
                owner,
                container_id,
                size,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                &mut next_ordinal,
                #[cfg(test)]
                paint_test_counters,
            ) {
                painted = true;
            }
        }

        if Self::flush_picture_chunk(
            &mut chunk_ctx,
            owner,
            container_id,
            size,
            layer_store,
            paint_renderer,
            scale_milli,
            layer_generation,
            &mut next_ordinal,
        ) {
            painted = true;
        }

        if painted {
            layer_store.finish_container_rebuild(container_id);
            layer_store.mark_container_subtree(container_id, layer_generation);
        }
        painted
    }

    fn build_boundary_walk<'a>(
        chunk_ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        origin: Point,
        active_clip: Option<LayerClip>,
        owner: ElementId,
        container_id: LayerId,
        container_size: Size,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        next_ordinal: &mut u16,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        let abs = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );

        if element
            .render_object()
            .and_then(|render_object| render_object.repaint_boundary_size())
            .is_some()
        {
            let flushed = Self::flush_picture_chunk(
                chunk_ctx,
                owner,
                container_id,
                container_size,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                next_ordinal,
            );
            let nested_painted = Self::ensure_boundary_layer(
                element,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                #[cfg(test)]
                paint_test_counters,
            );
            if nested_painted {
                let nested_id = LayerId::Boundary(element.id());
                layer_store.append_child(
                    container_id,
                    LayerChild::Boundary {
                        id: nested_id,
                        offset: abs,
                        clip: active_clip,
                    },
                );
            }
            return flushed || nested_painted;
        }

        let mut painted = Self::paint_element_self(chunk_ctx, element, abs);
        let clip = Self::clip_for_element(element, abs);
        let mut child_clip = active_clip;
        if let Some((rect, radius)) = clip {
            chunk_ctx.push_rounded_clip(rect, radius);
            child_clip = Some(LayerClip::inside(active_clip, rect, radius));
        }

        for child in element.children() {
            if Self::build_boundary_walk(
                chunk_ctx,
                child.as_ref(),
                abs,
                child_clip,
                owner,
                container_id,
                container_size,
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                next_ordinal,
                #[cfg(test)]
                paint_test_counters,
            ) {
                painted = true;
            }
        }

        if Self::append_retained_overlay_primitives(
            element,
            abs,
            child_clip,
            container_id,
            layer_store,
        ) {
            painted = true;
        } else if Self::paint_element_overlay(chunk_ctx, element, abs) {
            painted = true;
        }
        if clip.is_some() {
            chunk_ctx.pop_clip();
        }
        painted
    }

    fn ensure_boundary_layer<'a>(
        element: &'a dyn Element,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        let Some(render_object) = element.render_object() else {
            return false;
        };
        let Some(size) = render_object.repaint_boundary_size() else {
            return false;
        };
        let layer_id = LayerId::Boundary(element.id());
        if layer_store.is_valid_for(layer_id, size, scale_milli) {
            layer_store.mark_container_subtree(layer_id, layer_generation);
            return true;
        }
        #[cfg(test)]
        {
            paint_test_counters.boundary_rebuilds += 1;
        }
        Self::rebuild_boundary_layer(
            element,
            size,
            layer_store,
            paint_renderer,
            scale_milli,
            layer_generation,
            #[cfg(test)]
            paint_test_counters,
        )
    }

    fn ensure_descendant_boundary_layers<'a>(
        element: &'a dyn Element,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        let mut rebuilt = false;
        for child in element.children() {
            let is_boundary = child
                .render_object()
                .and_then(|render_object| render_object.repaint_boundary_size())
                .is_some();
            if is_boundary {
                if Self::ensure_boundary_layer(
                    child.as_ref(),
                    layer_store,
                    paint_renderer,
                    scale_milli,
                    layer_generation,
                    #[cfg(test)]
                    paint_test_counters,
                ) {
                    rebuilt = true;
                }
            }
            if Self::ensure_descendant_boundary_layers(
                child.as_ref(),
                layer_store,
                paint_renderer,
                scale_milli,
                layer_generation,
                #[cfg(test)]
                paint_test_counters,
            ) {
                rebuilt = true;
            }
        }
        rebuilt
    }

    fn flush_picture_chunk(
        chunk_ctx: &mut PaintContext<'_>,
        owner: ElementId,
        container_id: LayerId,
        container_size: Size,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        scale_milli: u32,
        layer_generation: u64,
        next_ordinal: &mut u16,
    ) -> bool {
        if chunk_ctx.is_empty() || (*next_ordinal > 0 && chunk_ctx.only_opens_clips()) {
            return false;
        }
        // What follows in the next picture is still inside of these clips.
        let open_clips = chunk_ctx.open_clips();
        for _ in &open_clips {
            chunk_ctx.pop_clip();
        }
        let bounds = chunk_ctx.raster_bounds(container_size, scale_milli);
        // Align translation to integer logical AND physical pixels. This keeps
        // Canvas text truncation and fractional-DPI rasterization unchanged.
        let mut divisor = scale_milli;
        let mut remainder = 1000;
        while remainder != 0 {
            (divisor, remainder) = (remainder, divisor % remainder);
        }
        let step = (1000 / divisor) as f32;
        let origin = Point::new(
            libm::floorf(bounds.origin.x / step) * step,
            libm::floorf(bounds.origin.y / step) * step,
        );
        let raster_size = Size::new(
            libm::ceilf((bounds.origin.x + bounds.size.width - origin.x) / step) * step,
            libm::ceilf((bounds.origin.y + bounds.size.height - origin.y) / step) * step,
        );
        chunk_ctx.translate(Point::new(-origin.x, -origin.y));
        let ordinal = *next_ordinal;
        *next_ordinal = (*next_ordinal).saturating_add(1);
        let chunk_id = LayerId::Chunk { owner, ordinal };
        if let Some(chunk) = layer_store.chunk_mut(chunk_id)
            && let Some(buffer) = Arc::get_mut(&mut chunk.buffer)
        {
            if buffer.logical_width() != raster_size.width as u32
                || buffer.logical_height() != raster_size.height as u32
                || buffer.scale_milli() != scale_milli
            {
                buffer.resize_logical_dimensions_with_scale(
                    raster_size.width as u32,
                    raster_size.height as u32,
                    scale_milli,
                );
            }
            paint_renderer.execute_into_external_buffer(
                buffer,
                crate::color::Color::TRANSPARENT,
                chunk_ctx,
                None,
            );
            chunk.logical_bounds = Self::compact_picture_chunk(buffer);
            chunk.logical_bounds.origin.x += origin.x;
            chunk.logical_bounds.origin.y += origin.y;
            chunk.generation = layer_generation;
            layer_store.mark_chunk(chunk_id, layer_generation);
            layer_store.finish_chunk_rebuild(chunk_id);
            layer_store.append_child(
                container_id,
                LayerChild::Chunk {
                    id: chunk_id,
                    offset: Point::ZERO,
                    clip: None,
                },
            );
            chunk_ctx.clear();
            for (rect, radius) in open_clips {
                chunk_ctx.push_rounded_clip(rect, radius);
            }
            return true;
        }

        let mut buffer = Buffer::from_logical_dimensions_with_scale(
            raster_size.width as u32,
            raster_size.height as u32,
            scale_milli,
        );
        paint_renderer.execute_into_external_buffer(
            &mut buffer,
            crate::color::Color::TRANSPARENT,
            chunk_ctx,
            None,
        );
        let mut logical_bounds = Self::compact_picture_chunk(&mut buffer);
        logical_bounds.origin.x += origin.x;
        logical_bounds.origin.y += origin.y;
        if let Some(chunk) = layer_store.chunk_mut(chunk_id) {
            chunk.buffer = Arc::new(buffer);
            chunk.logical_bounds = logical_bounds;
            chunk.generation = layer_generation;
            layer_store.finish_chunk_rebuild(chunk_id);
        } else {
            layer_store.insert_chunk(PictureChunk::new(
                owner,
                ordinal,
                logical_bounds,
                buffer,
                layer_generation,
            ));
        }
        layer_store.mark_chunk(chunk_id, layer_generation);
        layer_store.append_child(
            container_id,
            LayerChild::Chunk {
                id: chunk_id,
                offset: Point::ZERO,
                clip: None,
            },
        );
        chunk_ctx.clear();
        for (rect, radius) in open_clips {
            chunk_ctx.push_rounded_clip(rect, radius);
        }
        true
    }

    // CPU buffers now consistently store straight-alpha pixels, including
    // antialiased shapes and text. Cached chunks can be sampled directly.

    // A picture chunk covers only the paint before/between/after nested layers.
    // Storing the entire parent viewport for every chunk multiplies transparent
    // pixels (and GPU uploads) with nesting, especially after a HiDPI resize.
    // Keep the exact raster pixels and ordered child layers; trim only padding.
    fn compact_picture_chunk(buffer: &mut Buffer) -> Rect {
        let (width, height) = (buffer.width(), buffer.height());
        let mut left = width;
        let mut top = height;
        let mut right = 0;
        let mut bottom = 0;
        for (y, row) in buffer.as_slice().chunks(width.max(1) as usize).enumerate() {
            if let Some(first) = row.iter().position(|pixel| pixel >> 24 != 0) {
                left = left.min(first as u32);
                right =
                    right.max(row.iter().rposition(|pixel| pixel >> 24 != 0).unwrap() as u32 + 1);
                top = top.min(y as u32);
                bottom = y as u32 + 1;
            }
        }
        if right == 0 {
            *buffer = Buffer::empty();
            return Rect::new(Point::ZERO, Size::ZERO);
        }
        let scale = buffer.scale_milli();
        let mut divisor = scale;
        let mut remainder = 1000;
        while remainder != 0 {
            (divisor, remainder) = (remainder, divisor % remainder);
        }
        // Align the origin to whole physical AND logical pixels. This preserves
        // truncation at arbitrary ancestor offsets, including fractional DPI.
        let physical_step = scale / divisor;
        let logical_step = 1000 / divisor;
        left = left / physical_step * physical_step;
        top = top / physical_step * physical_step;
        let logical_width = (right - left).div_ceil(physical_step) * logical_step;
        let logical_height = (bottom - top).div_ceil(physical_step) * logical_step;
        if left == 0
            && top == 0
            && logical_width >= buffer.logical_width()
            && logical_height >= buffer.logical_height()
        {
            return Rect::new(
                Point::ZERO,
                Size::new(
                    buffer.logical_width() as f32,
                    buffer.logical_height() as f32,
                ),
            );
        }
        let mut compact =
            Buffer::from_logical_dimensions_with_scale(logical_width, logical_height, scale);
        let stride = compact.width() as usize;
        let copy_width = compact.width().min(width - left) as usize;
        let copy_height = compact.height().min(height - top) as usize;
        let destination = compact.as_mut_slice();
        for y in 0..copy_height {
            let start = (top as usize + y) * width as usize + left as usize;
            destination[y * stride..y * stride + copy_width]
                .copy_from_slice(&buffer.as_slice()[start..start + copy_width]);
        }
        *buffer = compact;
        Rect::from_xywh(
            (left / physical_step * logical_step) as f32,
            (top / physical_step * logical_step) as f32,
            logical_width as f32,
            logical_height as f32,
        )
    }

    fn composite_layer_container<'a>(
        ctx: &mut PaintContext<'a>,
        layer_store: &LayerStore,
        container_id: LayerId,
        origin: Point,
    ) -> bool {
        let Some(container) = layer_store.container(container_id) else {
            return false;
        };
        let mut painted = false;
        // Neighbours in the same clip share it, or each of them would blend
        // with the edge of a round corner once more.
        let mut open_clip = None;
        let mut clips = 0;
        for child in &container.children {
            if let LayerChild::Chunk { id, .. } = *child
                && let Some(chunk) = layer_store.chunk(id)
                && Self::paint_bounds_is_empty(chunk.logical_bounds)
            {
                // An empty retained picture is still a valid cache hit.
                painted = true;
                continue;
            }
            let clip = match *child {
                LayerChild::Chunk { clip, .. } | LayerChild::Boundary { clip, .. } => clip,
                LayerChild::Primitive(primitive) => primitive.clip,
            };
            if clip != open_clip {
                for _ in 0..clips {
                    ctx.pop_clip();
                }
                clips = Self::push_layer_clip(ctx, clip, origin);
                open_clip = clip;
            }
            match *child {
                LayerChild::Chunk { id, offset, .. } => {
                    if let Some(chunk) = layer_store.chunk(id) {
                        let dst = Rect::new(
                            Point::new(
                                origin.x + offset.x + chunk.logical_bounds.origin.x,
                                origin.y + offset.y + chunk.logical_bounds.origin.y,
                            ),
                            chunk.logical_bounds.size,
                        );
                        ctx.draw_buffer_rect_shared(
                            dst,
                            Rect::new(Point::ZERO, chunk.logical_bounds.size),
                            chunk.buffer.clone(),
                            1.0,
                        );
                        painted = true;
                    }
                }
                LayerChild::Boundary { id, offset, .. } => {
                    if Self::composite_layer_container(
                        ctx,
                        layer_store,
                        id,
                        Point::new(origin.x + offset.x, origin.y + offset.y),
                    ) {
                        painted = true;
                    }
                }
                LayerChild::Primitive(primitive) => {
                    Self::paint_layer_primitive(ctx, primitive, origin);
                    painted = true;
                }
            }
        }
        for _ in 0..clips {
            ctx.pop_clip();
        }
        painted
    }

    fn rebuild_root_layer_graph(
        root: &dyn Element,
        window_size: Size,
        scale_milli: u32,
        layer_generation: u64,
        layer_store: &mut LayerStore,
        paint_renderer: &mut CpuPaintRenderer,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) {
        layer_store.begin_container_rebuild(
            LayerId::Root,
            None,
            window_size,
            scale_milli,
            layer_generation,
        );
        let mut chunk_ctx = PaintContext::new();
        #[cfg(test)]
        {
            paint_test_counters.paint_context_news += 1;
        }
        let mut next_ordinal = 0u16;
        Self::build_boundary_walk(
            &mut chunk_ctx,
            root,
            Point::ZERO,
            None,
            root.id(),
            LayerId::Root,
            window_size,
            layer_store,
            paint_renderer,
            scale_milli,
            layer_generation,
            &mut next_ordinal,
            #[cfg(test)]
            paint_test_counters,
        );
        Self::flush_picture_chunk(
            &mut chunk_ctx,
            root.id(),
            LayerId::Root,
            window_size,
            layer_store,
            paint_renderer,
            scale_milli,
            layer_generation,
            &mut next_ordinal,
        );
        layer_store.finish_container_rebuild(LayerId::Root);
    }

    fn rebuild_root_layer_refs(
        root: &dyn Element,
        window_size: Size,
        scale_milli: u32,
        layer_generation: u64,
        layer_store: &mut LayerStore,
    ) {
        layer_store.begin_container_rebuild(
            LayerId::Root,
            None,
            window_size,
            scale_milli,
            layer_generation,
        );
        Self::append_root_layer_refs(root, Point::ZERO, None, layer_store);
        layer_store.finish_container_rebuild(LayerId::Root);
    }

    fn append_root_layer_refs(
        element: &dyn Element,
        origin: Point,
        active_clip: Option<LayerClip>,
        layer_store: &mut LayerStore,
    ) {
        let abs = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );
        if element
            .render_object()
            .and_then(|render_object| render_object.repaint_boundary_size())
            .is_some()
        {
            let id = LayerId::Boundary(element.id());
            if layer_store.container(id).is_some() {
                layer_store.append_child(
                    LayerId::Root,
                    LayerChild::Boundary {
                        id,
                        offset: abs,
                        clip: active_clip,
                    },
                );
            }
            return;
        }

        let mut child_clip = active_clip;
        if let Some((rect, radius)) = Self::clip_for_element(element, abs) {
            child_clip = Some(LayerClip::inside(active_clip, rect, radius));
        }
        for child in element.children() {
            Self::append_root_layer_refs(child.as_ref(), abs, child_clip, layer_store);
        }
        Self::append_retained_overlay_primitives(
            element,
            abs,
            child_clip,
            LayerId::Root,
            layer_store,
        );
    }

    fn sync_retained_layer_offsets_along_path(
        element: &dyn Element,
        origin: Point,
        active_clip: Option<LayerClip>,
        parent_container: LayerId,
        path: &[ElementId],
        path_index: usize,
        layer_store: &mut LayerStore,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        #[cfg(test)]
        {
            paint_test_counters.retained_sync_visits += 1;
        }
        if path.get(path_index).copied() != Some(element.id()) {
            return false;
        }

        let abs = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );
        let is_boundary = element
            .render_object()
            .and_then(|render_object| render_object.repaint_boundary_size())
            .is_some();
        if is_boundary {
            if !Self::sync_retained_boundary_ref(
                element.id(),
                abs,
                active_clip,
                parent_container,
                layer_store,
                false,
            ) {
                return false;
            }
            let id = LayerId::Boundary(element.id());
            if let Some(next_id) = path.get(path_index + 1).copied() {
                let Some(child) = element
                    .children()
                    .iter()
                    .find(|child| child.id() == next_id)
                else {
                    return false;
                };
                return Self::sync_retained_layer_offsets_along_path(
                    child.as_ref(),
                    Point::ZERO,
                    None,
                    id,
                    path,
                    path_index + 1,
                    layer_store,
                    #[cfg(test)]
                    paint_test_counters,
                );
            }
            return true;
        }

        let mut child_clip = active_clip;
        if let Some((rect, radius)) = Self::clip_for_element(element, abs) {
            child_clip = Some(LayerClip::inside(active_clip, rect, radius));
        }
        if let Some(next_id) = path.get(path_index + 1).copied() {
            let Some(child) = element
                .children()
                .iter()
                .find(|child| child.id() == next_id)
            else {
                return false;
            };
            return Self::sync_retained_layer_offsets_along_path(
                child.as_ref(),
                abs,
                child_clip,
                parent_container,
                path,
                path_index + 1,
                layer_store,
                #[cfg(test)]
                paint_test_counters,
            );
        }

        for child in element.children() {
            if !Self::sync_retained_boundary_child(
                child.as_ref(),
                abs,
                child_clip,
                parent_container,
                layer_store,
            ) {
                return false;
            }
        }
        Self::sync_retained_overlay_primitives(
            element,
            abs,
            child_clip,
            parent_container,
            layer_store,
            #[cfg(test)]
            paint_test_counters,
        );
        true
    }

    fn sync_retained_layer_offsets_for_path_target(
        mut element: &dyn Element,
        path: &[ElementId],
        layer_store: &mut LayerStore,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) -> bool {
        let mut origin = Point::ZERO;
        let mut active_clip = None;
        let mut parent_container = LayerId::Root;
        let mut path_index = 0usize;

        loop {
            if path.get(path_index).copied() != Some(element.id()) {
                return false;
            }

            let abs = Point::new(
                origin.x + element.position().x,
                origin.y + element.position().y,
            );
            let is_boundary = element
                .render_object()
                .and_then(|render_object| render_object.repaint_boundary_size())
                .is_some();

            if is_boundary {
                if !Self::sync_retained_boundary_ref(
                    element.id(),
                    abs,
                    active_clip,
                    parent_container,
                    layer_store,
                    false,
                ) {
                    return false;
                }
                if path_index + 1 == path.len() {
                    #[cfg(test)]
                    {
                        paint_test_counters.localized_retained_syncs += 1;
                    }
                    return true;
                }
                let Some(next_id) = path.get(path_index + 1).copied() else {
                    return false;
                };
                let Some(child) = element
                    .children()
                    .iter()
                    .find(|child| child.id() == next_id)
                else {
                    return false;
                };
                element = child.as_ref();
                origin = Point::ZERO;
                active_clip = None;
                parent_container = LayerId::Boundary(path[path_index]);
                path_index += 1;
                continue;
            }

            let mut child_clip = active_clip;
            if let Some((rect, radius)) = Self::clip_for_element(element, abs) {
                child_clip = Some(LayerClip::inside(active_clip, rect, radius));
            }

            if path_index + 1 == path.len() {
                for child in element.children() {
                    if !Self::sync_retained_boundary_child(
                        child.as_ref(),
                        abs,
                        child_clip,
                        parent_container,
                        layer_store,
                    ) {
                        return false;
                    }
                }
                Self::sync_retained_overlay_primitives(
                    element,
                    abs,
                    child_clip,
                    parent_container,
                    layer_store,
                    #[cfg(test)]
                    paint_test_counters,
                );
                #[cfg(test)]
                {
                    paint_test_counters.localized_retained_syncs += 1;
                }
                return true;
            }

            let Some(next_id) = path.get(path_index + 1).copied() else {
                return false;
            };
            let Some(child) = element
                .children()
                .iter()
                .find(|child| child.id() == next_id)
            else {
                return false;
            };
            element = child.as_ref();
            origin = abs;
            active_clip = child_clip;
            path_index += 1;
        }
    }

    fn sync_retained_boundary_ref(
        element_id: ElementId,
        offset: Point,
        active_clip: Option<LayerClip>,
        parent_container: LayerId,
        layer_store: &mut LayerStore,
        allow_missing_non_retained: bool,
    ) -> bool {
        let id = LayerId::Boundary(element_id);
        let retained_container_exists = layer_store.container(id).is_some();
        let Some(container) = layer_store.container_mut(parent_container) else {
            return false;
        };
        if let Some(child) = container.children.iter_mut().find(
            |child| matches!(child, LayerChild::Boundary { id: child_id, .. } if *child_id == id),
        ) {
            if !retained_container_exists {
                return false;
            }
            *child = LayerChild::Boundary {
                id,
                offset,
                clip: active_clip,
            };
            return true;
        }
        allow_missing_non_retained && !retained_container_exists
    }

    fn sync_retained_boundary_child(
        element: &dyn Element,
        origin: Point,
        active_clip: Option<LayerClip>,
        parent_container: LayerId,
        layer_store: &mut LayerStore,
    ) -> bool {
        let offset = Point::new(
            origin.x + element.position().x,
            origin.y + element.position().y,
        );
        let Some(object) = element.render_object() else {
            return element.children().iter().all(|child| {
                Self::sync_retained_boundary_child(
                    child.as_ref(),
                    offset,
                    active_clip,
                    parent_container,
                    layer_store,
                )
            });
        };
        if object.repaint_boundary_size().is_none() {
            return true;
        }
        Self::sync_retained_boundary_ref(
            element.id(),
            offset,
            active_clip,
            parent_container,
            layer_store,
            true,
        )
    }

    fn append_retained_overlay_primitives(
        element: &dyn Element,
        origin: Point,
        active_clip: Option<LayerClip>,
        container_id: LayerId,
        layer_store: &mut LayerStore,
    ) -> bool {
        let Some(render_object) = element.render_object() else {
            return false;
        };
        let mut primitives = [None, None];
        render_object.retained_overlay_primitives(
            element.id(),
            origin,
            active_clip,
            &mut primitives,
        );
        let mut appended = false;
        for primitive in primitives.into_iter().flatten() {
            layer_store.append_child(container_id, LayerChild::Primitive(primitive));
            appended = true;
        }
        appended
    }

    fn sync_retained_overlay_primitives(
        element: &dyn Element,
        origin: Point,
        active_clip: Option<LayerClip>,
        container_id: LayerId,
        layer_store: &mut LayerStore,
        #[cfg(test)] paint_test_counters: &mut PaintTestCounters,
    ) {
        let Some(render_object) = element.render_object() else {
            return;
        };
        let mut primitives = [None, None];
        render_object.retained_overlay_primitives(
            element.id(),
            origin,
            active_clip,
            &mut primitives,
        );
        if layer_store.replace_stable_primitive_range(container_id, element.id(), &primitives) {
            #[cfg(test)]
            {
                paint_test_counters.retained_primitive_slot_syncs += 1;
            }
            return;
        }
        #[cfg(test)]
        {
            paint_test_counters.retained_primitive_scan_syncs += 1;
        }
        let Some(container) = layer_store.container_mut(container_id) else {
            return;
        };
        let mut primitive_index = 0usize;
        let mut child_index = 0usize;
        while child_index < container.children.len() {
            let matches_owner = matches!(
                container.children[child_index],
                LayerChild::Primitive(LayerPrimitive { owner, .. }) if owner == element.id()
            );
            if matches_owner {
                if let Some(primitive) = primitives.get_mut(primitive_index).and_then(Option::take)
                {
                    container.children[child_index] = LayerChild::Primitive(primitive);
                    primitive_index += 1;
                    child_index += 1;
                } else {
                    container.children.remove(child_index);
                }
            } else {
                child_index += 1;
            }
        }
        for primitive in primitives.into_iter().flatten() {
            container.children.push(LayerChild::Primitive(primitive));
        }
        layer_store.rebuild_primitive_ranges(container_id);
    }

    fn paint_layer_primitive(ctx: &mut PaintContext<'_>, primitive: LayerPrimitive, origin: Point) {
        match primitive.kind {
            LayerPrimitiveKind::RoundedRect {
                mut rect,
                corner_radius,
            } => {
                rect.origin.x += origin.x;
                rect.origin.y += origin.y;
                ctx.fill_rounded_rect(rect, corner_radius, primitive.color);
            }
        }
    }

    /// Returns how many clips to pop again.
    fn push_layer_clip(
        ctx: &mut PaintContext<'_>,
        clip: Option<LayerClip>,
        origin: Point,
    ) -> usize {
        let Some(clip) = clip else {
            return 0;
        };
        let mut push = |rect: Rect, radius| {
            let at = Point::new(origin.x + rect.origin.x, origin.y + rect.origin.y);
            ctx.push_rounded_clip(Rect::new(at, rect.size), radius);
        };
        let mut count = 1;
        for (rect, radius) in clip.around.into_iter().rev().flatten() {
            push(rect, radius);
            count += 1;
        }
        push(clip.rect, clip.corner_radius);
        count
    }

    fn paint_select_overlays<'a>(
        ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        around: Space,
        damage_rects: Option<&[Rect]>,
    ) {
        let space = around.enter(element);
        let abs = space.origin;
        // A popup is window-level content, not part of its ancestor's scroll
        // clip. EventDispatcher's select-overlay traversal uses the same rule.
        let around = space.children_of(element);
        for child in element.children() {
            Self::paint_select_overlays(ctx, child.as_ref(), around, damage_rects);
        }
        if Self::shows_select_popup(element)
            && damage_rects.is_none_or(|rects| {
                Self::overlaps_any(
                    space.paint_to_window(Self::element_paint_bounds(element, abs)),
                    rects,
                )
            })
            && let Some(ro) = element.render_object()
        {
            let _scope = element.environment().map(|environment| environment.enter());
            if let Some(outer) = space.outer {
                let mut inner = PaintContext::new();
                ro.paint(&mut inner, abs);
                ctx.draw_transformed(outer, inner.into_display_list());
            } else {
                ro.paint(ctx, abs);
            }
        }
    }

    fn subtree_has_select_overlay(element: &dyn Element) -> bool {
        Self::shows_select_popup(element)
            || element
                .children()
                .iter()
                .any(|child| Self::subtree_has_select_overlay(child.as_ref()))
    }

    fn collect_select_overlay_bounds(
        element: &dyn Element,
        around: Space,
        bounds: &mut BTreeMap<ElementId, Rect>,
    ) {
        let space = around.enter(element);
        let abs = space.origin;
        if Self::shows_select_popup(element) {
            bounds.insert(
                element.id(),
                space.paint_to_window(Self::element_paint_bounds(element, abs)),
            );
        }
        let around = space.children_of(element);
        for child in element.children() {
            Self::collect_select_overlay_bounds(child.as_ref(), around, bounds);
        }
    }

    pub(super) fn clip_for_element(element: &dyn Element, abs: Point) -> Option<(Rect, f32)> {
        element
            .render_object()
            .and_then(|render_object| render_object.clip_bounds(abs))
    }

    fn shows_select_popup(element: &dyn Element) -> bool {
        element
            .render_object()
            .and_then(|render_object| {
                render_object
                    .as_any()
                    .downcast_ref::<crate::views::SelectRenderObject>()
            })
            .is_some_and(|select| select.shows_popup())
    }

    pub(super) fn paint_element_self<'a>(
        ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        abs: Point,
    ) -> bool {
        let Some(ro) = element.render_object() else {
            return false;
        };

        if Self::shows_select_popup(element) {
            return false;
        }
        let before = ctx.commands().len();
        let _scope = element.environment().map(|environment| environment.enter());
        ro.paint(ctx, abs);
        ctx.commands().len() > before
    }

    fn subtree_emits_paint_extension(element: &dyn Element) -> bool {
        element
            .render_object()
            .is_some_and(|render_object| render_object.emits_paint_extension())
            || element
                .children()
                .iter()
                .any(|child| Self::subtree_emits_paint_extension(child.as_ref()))
    }

    pub(super) fn paint_element_overlay<'a>(
        ctx: &mut PaintContext<'a>,
        element: &'a dyn Element,
        abs: Point,
    ) -> bool {
        let Some(ro) = element.render_object() else {
            return false;
        };

        let before = ctx.commands().len();
        let _scope = element.environment().map(|environment| environment.enter());
        ro.paint_overlay(ctx, abs);
        ctx.commands().len() > before
    }

    fn invalidate_repaint_boundary_caches(&mut self) {
        if self.dirty_scratch.ids.is_empty() {
            return;
        }

        if self.dirty_scratch.ids.len() > MAX_PARTIAL_PAINT_IDS
            && !crate::debug::repaint_boundary_log_enabled()
        {
            /// Returns whether what is around `element` has to be drawn again.
            fn invalidate(
                element: &dyn Element,
                owner: LayerId,
                ids: &[ElementId],
                layers: &mut LayerStore,
            ) -> bool {
                let is_resized = RenderingPipeline::is_resized_picture(element, layers);
                let owner = if element
                    .render_object()
                    .and_then(|object| object.repaint_boundary_size())
                    .is_some()
                {
                    LayerId::Boundary(element.id())
                } else {
                    owner
                };
                let is_dirty = ids.binary_search(&element.id()).is_ok();
                let mut moved = false;
                for child in element.children() {
                    moved |= invalidate(child.as_ref(), owner, ids, layers);
                }
                if is_dirty || moved {
                    layers.invalidate_layer(owner, element.id());
                }
                is_resized
            }
            if let Some(root) = self.element_tree.root() {
                invalidate(
                    root,
                    LayerId::Root,
                    &self.dirty_scratch.ids,
                    &mut self.layer_store,
                );
            }
            return;
        }

        for index in 0..self.dirty_scratch.ids.len() {
            let dirty_id = self.dirty_scratch.ids[index];
            self.dirty_scratch.path.clear();
            if !self
                .element_tree
                .find_path_ids_into(dirty_id, &mut self.dirty_scratch.path)
            {
                continue;
            }

            // Nested repaint boundaries are child layers, not pixels of the layer
            // around them. So only the nearest one must be invalidated, unless it
            // has another size and moves what is around it.
            loop {
                let layer_id = self
                    .element_tree
                    .find_nearest_repaint_boundary_in_path(&self.dirty_scratch.path)
                    .map(LayerId::Boundary)
                    .unwrap_or(LayerId::Root);

                let boundary_id = match layer_id {
                    LayerId::Boundary(id) => Some(id),
                    LayerId::Root | LayerId::Chunk { .. } => None,
                };
                if crate::debug::repaint_boundary_log_enabled() {
                    crate::logln!(
                        "[RepaintBoundary] invalidate id={} dirty_id={} retained_layer={:?} path_len={}",
                        boundary_id.map_or(0, ElementId::get),
                        dirty_id.get(),
                        layer_id,
                        self.dirty_scratch.path.len(),
                    );
                }
                self.layer_store.invalidate_layer(layer_id, dirty_id);
                let Some(id) = boundary_id else {
                    break;
                };
                let path = &mut self.dirty_scratch.path;
                while path.last().is_some_and(|last| *last != id) {
                    path.pop();
                }
                let is_resized = (self.element_tree)
                    .element_and_absolute_origin_for_path(path)
                    .is_some_and(|(element, _)| {
                        Self::is_resized_picture(element, &self.layer_store)
                    });
                path.pop();
                // A dirty element is where the layout began. It moves nothing
                // around itself.
                if !is_resized
                    || (path.last())
                        .is_none_or(|around| self.dirty_scratch.ids.binary_search(around).is_ok())
                {
                    break;
                }
            }
        }
    }

    /// Whether an element has another size than the picture that is kept of it.
    fn is_resized_picture(element: &dyn Element, layers: &LayerStore) -> bool {
        element
            .render_object()
            .and_then(|object| object.repaint_boundary_size())
            .is_some_and(|size| {
                (layers.container(LayerId::Boundary(element.id())))
                    .is_some_and(|kept| kept.logical_size != size)
            })
    }

    pub(crate) fn element_paint_bounds(element: &dyn Element, absolute_origin: Point) -> Rect {
        if element.presentation_affects_subtree_bounds() {
            return Self::presentation_subtree_bounds(element, absolute_origin);
        }
        Self::own_element_paint_bounds(element, absolute_origin)
    }

    fn own_element_paint_bounds(element: &dyn Element, absolute_origin: Point) -> Rect {
        element.render_object().map_or_else(
            || Rect::new(absolute_origin, element.bounds().size),
            |render_object| Self::render_object_paint_bounds(render_object, absolute_origin),
        )
    }

    /// Bounds of what an element and everything inside it paints, which can be
    /// more than the element itself.
    pub(super) fn presentation_subtree_bounds(element: &dyn Element, origin: Point) -> Rect {
        let mut bounds = Self::own_element_paint_bounds(element, origin);
        let clip = Self::clip_for_element(element, origin);
        if clip.is_some_and(|(clip, _)| Self::contains_paint_bounds(bounds, clip)) {
            return bounds;
        }
        let transform = subtree_transform(element).map(|transform| transform.around(origin));
        for child in element.children() {
            let position = child.position();
            let mut child_bounds = Self::presentation_subtree_bounds(
                child.as_ref(),
                Point::new(origin.x + position.x, origin.y + position.y),
            );
            if let Some(transform) = transform {
                child_bounds = transform.map_paint(child_bounds);
            }
            if let Some((clip, _)) = clip {
                let Some(clipped) = Self::intersect_paint_bounds(child_bounds, clip) else {
                    continue;
                };
                child_bounds = clipped;
            }
            let left = bounds.left().min(child_bounds.left());
            let top = bounds.top().min(child_bounds.top());
            bounds = Rect::from_xywh(
                left,
                top,
                bounds.right().max(child_bounds.right()) - left,
                bounds.bottom().max(child_bounds.bottom()) - top,
            );
        }
        bounds
    }

    pub(crate) fn render_object_paint_bounds(
        render_object: &dyn crate::element::RenderObject,
        absolute_origin: Point,
    ) -> Rect {
        let bounds = Self::apply_paint_outsets(
            Rect::new(absolute_origin, render_object.size()),
            render_object.paint_outsets(),
        );
        bounds
    }

    fn apply_paint_outsets(bounds: Rect, outsets: crate::geometry::EdgeInsets) -> Rect {
        let finite_positive = |value: f32| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };
        let left = finite_positive(outsets.left);
        let top = finite_positive(outsets.top);
        let right = finite_positive(outsets.right);
        let bottom = finite_positive(outsets.bottom);
        Rect::from_xywh(
            bounds.origin.x - left,
            bounds.origin.y - top,
            bounds.size.width + left + right,
            bounds.size.height + top + bottom,
        )
    }

    fn paint_dirty_rects_into(
        window: Space,
        element_tree: &crate::element::ElementTree,
        last_paint_bounds: &BTreeMap<ElementId, Rect>,
        dirty_ids: &[ElementId],
        self_paint_ids: &[ElementId],
        path_scratch: &mut Vec<ElementId>,
        rects: &mut Vec<Rect>,
    ) {
        rects.clear();
        if dirty_ids.is_empty() {
            return;
        }

        // Resolve dense damage in one tree walk, including self-only paints.
        // Per-ID path searches become quadratic for large sibling lists.
        if dirty_ids.len() > MAX_PARTIAL_PAINT_IDS {
            if let Some(root) = element_tree.root() {
                Self::collect_dirty_paint_rects(
                    root,
                    window,
                    None,
                    dirty_ids,
                    self_paint_ids,
                    last_paint_bounds,
                    rects,
                );
            }
            return;
        }
        for dirty_id in dirty_ids {
            path_scratch.clear();
            if !element_tree.find_path_ids_into(*dirty_id, path_scratch) {
                continue;
            }
            let self_paint_only = self_paint_ids.binary_search(dirty_id).is_ok();
            // Anything but a known part can have had other bounds before.
            let is_part = self_paint_only
                && element_tree
                    .element_and_absolute_origin_for_path(path_scratch)
                    .is_some_and(|(element, _)| Self::has_self_paint_bounds(element));
            let current_bounds = if self_paint_only {
                Self::element_self_paint_bounds_for_path(window, element_tree, path_scratch)
            } else {
                Self::element_paint_bounds_for_path(window, element_tree, path_scratch)
            };
            if let Some(current_bounds) = current_bounds {
                rects.push(current_bounds);
            }
            if !is_part
                && let Some(old_bounds) = last_paint_bounds.get(dirty_id)
                && !Self::paint_bounds_is_empty(*old_bounds)
                && current_bounds != Some(*old_bounds)
            {
                rects.push(*old_bounds);
            }
        }
    }

    /// Note where each element and everything inside it paints. Return that of
    /// `element`.
    fn collect_paint_bounds(
        element: &dyn Element,
        around: Space,
        active_clip: Option<Rect>,
        bounds: &mut BTreeMap<ElementId, Rect>,
    ) -> Rect {
        let space = around.enter(element);
        let abs = space.origin;
        let paint_bounds = space.paint_to_window(Self::own_element_paint_bounds(element, abs));
        let active_clip = if Self::shows_select_popup(element) {
            None
        } else {
            active_clip
        };
        let mut visible_bounds = active_clip
            .and_then(|clip| Self::intersect_paint_bounds(paint_bounds, clip))
            .unwrap_or_else(|| {
                if active_clip.is_some() {
                    Rect::from_xywh(abs.x, abs.y, 0.0, 0.0)
                } else {
                    paint_bounds
                }
            });
        let around = space.children_of(element);
        let clip =
            Self::clip_for_element(element, abs).map(|(clip, _)| Self::clip_in_window(space, clip));
        let child_clip = match (active_clip, clip) {
            (Some(active), Some(clip)) => Some(
                Self::intersect_paint_bounds(active, clip)
                    .unwrap_or_else(|| Rect::from_xywh(abs.x, abs.y, 0.0, 0.0)),
            ),
            (Some(active), None) => Some(active),
            (None, Some(clip)) => Some(clip),
            (None, None) => None,
        };

        for child in element.children() {
            let inside = Self::collect_paint_bounds(child.as_ref(), around, child_clip, bounds);
            if !Self::paint_bounds_is_empty(inside) {
                let left = visible_bounds.left().min(inside.left());
                let top = visible_bounds.top().min(inside.top());
                visible_bounds = Rect::from_xywh(
                    left,
                    top,
                    visible_bounds.right().max(inside.right()) - left,
                    visible_bounds.bottom().max(inside.bottom()) - top,
                );
            }
        }
        bounds.insert(element.id(), visible_bounds);
        visible_bounds
    }

    fn collect_dirty_paint_rects(
        element: &dyn Element,
        around: Space,
        active_clip: Option<Rect>,
        dirty_ids: &[ElementId],
        self_paint_ids: &[ElementId],
        old_bounds: &BTreeMap<ElementId, Rect>,
        rects: &mut Vec<Rect>,
    ) {
        let space = around.enter(element);
        let abs = space.origin;
        let active_clip = if Self::shows_select_popup(element) {
            None
        } else {
            active_clip
        };
        if dirty_ids.binary_search(&element.id()).is_ok() {
            let paint_bounds = if self_paint_ids.binary_search(&element.id()).is_ok() {
                element
                    .render_object()
                    .and_then(|r| r.self_paint_bounds(abs))
                    .unwrap_or_else(|| Self::element_paint_bounds(element, abs))
            } else {
                Self::presentation_subtree_bounds(element, abs)
            };
            let paint_bounds = space.paint_to_window(paint_bounds);
            let visible_bounds = active_clip
                .and_then(|clip| Self::intersect_paint_bounds(paint_bounds, clip))
                .unwrap_or_else(|| {
                    if active_clip.is_some() {
                        Rect::from_xywh(abs.x, abs.y, 0.0, 0.0)
                    } else {
                        paint_bounds
                    }
                });
            if !Self::paint_bounds_is_empty(visible_bounds) {
                rects.push(visible_bounds);
            }
            let is_part = self_paint_ids.binary_search(&element.id()).is_ok()
                && Self::has_self_paint_bounds(element);
            if !is_part
                && let Some(old) = old_bounds.get(&element.id())
                && !Self::paint_bounds_is_empty(*old)
            {
                rects.push(*old);
            }
        }

        let around = space.children_of(element);
        let clip =
            Self::clip_for_element(element, abs).map(|(clip, _)| Self::clip_in_window(space, clip));
        let child_clip = match (active_clip, clip) {
            (Some(active), Some(clip)) => Some(
                Self::intersect_paint_bounds(active, clip)
                    .unwrap_or_else(|| Rect::from_xywh(abs.x, abs.y, 0.0, 0.0)),
            ),
            (Some(active), None) => Some(active),
            (None, Some(clip)) => Some(clip),
            (None, None) => None,
        };

        for child in element.children() {
            Self::collect_dirty_paint_rects(
                child.as_ref(),
                around,
                child_clip,
                dirty_ids,
                self_paint_ids,
                old_bounds,
                rects,
            );
        }
    }

    fn element_paint_bounds_for_path(
        window: Space,
        element_tree: &crate::element::ElementTree,
        path: &[ElementId],
    ) -> Option<Rect> {
        let is_overlay = element_tree
            .find_element(*path.last()?)
            .is_some_and(Self::shows_select_popup);
        let mut element = element_tree.root()?;
        let mut around = window;
        let mut active_clip = None;

        for (index, id) in path.iter().copied().enumerate() {
            if element.id() != id {
                return None;
            }
            let space = around.enter(element);
            let abs = space.origin;
            if index + 1 == path.len() {
                let paint_bounds = Self::presentation_subtree_bounds(element, abs);
                let paint_bounds = space.paint_to_window(paint_bounds);
                return match active_clip {
                    Some(clip) => Self::intersect_paint_bounds(paint_bounds, clip),
                    None => Some(paint_bounds),
                };
            }

            if !is_overlay && let Some((clip, _)) = Self::clip_for_element(element, abs) {
                let clip = Self::clip_in_window(space, clip);
                active_clip = match active_clip {
                    Some(active) => Self::intersect_paint_bounds(active, clip),
                    None => Some(clip),
                };
                active_clip?;
            }
            around = space.children_of(element);
            element = element_tree.child_on_path(element, index, path[index + 1])?;
        }
        None
    }

    fn element_self_paint_bounds_for_path(
        window: Space,
        element_tree: &crate::element::ElementTree,
        path: &[ElementId],
    ) -> Option<Rect> {
        let is_overlay = element_tree
            .find_element(*path.last()?)
            .is_some_and(Self::shows_select_popup);
        let mut element = element_tree.root()?;
        let mut around = window;
        let mut active_clip = None;

        for (index, id) in path.iter().copied().enumerate() {
            if element.id() != id {
                return None;
            }
            let space = around.enter(element);
            let abs = space.origin;
            if index + 1 == path.len() {
                let paint_bounds = element
                    .render_object()
                    .and_then(|render_object| render_object.self_paint_bounds(abs))
                    .unwrap_or_else(|| Self::element_paint_bounds(element, abs));
                let paint_bounds = space.paint_to_window(paint_bounds);
                return match active_clip {
                    Some(clip) => Self::intersect_paint_bounds(paint_bounds, clip),
                    None => Some(paint_bounds),
                };
            }

            if !is_overlay && let Some((clip, _)) = Self::clip_for_element(element, abs) {
                let clip = Self::clip_in_window(space, clip);
                active_clip = match active_clip {
                    Some(active) => Self::intersect_paint_bounds(active, clip),
                    None => Some(clip),
                };
                active_clip?;
            }
            around = space.children_of(element);
            element = element_tree.child_on_path(element, index, path[index + 1])?;
        }
        None
    }

    /// The part of the window in which something shows through a clip.
    fn clip_in_window(space: Space, clip: Rect) -> Rect {
        let scale = crate::graphics::current_scale_milli().max(1) as f32 / 1000.0;
        touched_pixels(space.paint_to_window(clip), Some(scale))
    }

    fn intersect_paint_bounds(left: Rect, right: Rect) -> Option<Rect> {
        let x = left.left().max(right.left());
        let y = left.top().max(right.top());
        let right_edge = left.right().min(right.right());
        let bottom = left.bottom().min(right.bottom());
        (right_edge > x && bottom > y).then(|| Rect::from_xywh(x, y, right_edge - x, bottom - y))
    }

    /// Whether painting only this element is limited to a part of it.
    fn has_self_paint_bounds(element: &dyn Element) -> bool {
        element
            .render_object()
            .is_some_and(|object| object.self_paint_bounds(Point::ZERO).is_some())
    }

    fn contains_paint_bounds(outer: Rect, inner: Rect) -> bool {
        outer.left() <= inner.left()
            && outer.top() <= inner.top()
            && outer.right() >= inner.right()
            && outer.bottom() >= inner.bottom()
    }

    fn paint_bounds_is_empty(bounds: Rect) -> bool {
        bounds.size.width <= 0.0 || bounds.size.height <= 0.0
    }

    fn update_paint_bounds_for_ids(
        window: Space,
        element_tree: &crate::element::ElementTree,
        ids: &[ElementId],
        path_scratch: &mut Vec<ElementId>,
        bounds: &mut BTreeMap<ElementId, Rect>,
    ) {
        for id in ids {
            path_scratch.clear();
            if !element_tree.find_path_ids_into(*id, path_scratch) {
                continue;
            }
            let visible_bounds =
                Self::element_paint_bounds_for_path(window, element_tree, path_scratch).or_else(
                    || {
                        element_tree
                            .element_and_absolute_origin_for_path(path_scratch)
                            .map(|(_, origin)| Rect::from_xywh(origin.x, origin.y, 0.0, 0.0))
                    },
                );
            if let Some(visible_bounds) = visible_bounds {
                bounds.insert(*id, visible_bounds);
            }
        }
    }

    pub(super) fn overlaps_any(rect: Rect, rects: &[Rect]) -> bool {
        rects.iter().any(|r| rect.overlaps(r))
    }

    fn merge_overlapping_rects(rects: &mut Vec<Rect>) {
        if rects.len() > MAX_PARTIAL_PAINT_IDS {
            let left = rects.iter().map(Rect::left).fold(f32::INFINITY, f32::min);
            let top = rects.iter().map(Rect::top).fold(f32::INFINITY, f32::min);
            let right = rects
                .iter()
                .map(Rect::right)
                .fold(f32::NEG_INFINITY, f32::max);
            let bottom = rects
                .iter()
                .map(Rect::bottom)
                .fold(f32::NEG_INFINITY, f32::max);
            rects.clear();
            rects.push(Rect::from_xywh(left, top, right - left, bottom - top));
            return;
        }
        // A bounding union can overlap an earlier rectangle that was skipped.
        // Repeat to a fixed point or alpha content is blended twice in that
        // overlap when the CPU backend replays each damage clip.
        loop {
            // From top to bottom, only what reaches down to a rectangle can
            // overlap it.
            rects.sort_unstable_by(|a, b| {
                (a.top().total_cmp(&b.top())).then(a.left().total_cmp(&b.left()))
            });
            let mut first = 0;
            let mut kept = 0;
            let mut grown = false;
            for index in 0..rects.len() {
                let rect = rects[index];
                while first < kept && rects[first].bottom() <= rect.top() {
                    first += 1;
                }
                if let Some(other) = (first..kept).find(|&other| rects[other].overlaps(&rect)) {
                    let around = rects[other];
                    let left = around.left().min(rect.left());
                    let top = around.top().min(rect.top());
                    let right = around.right().max(rect.right());
                    let bottom = around.bottom().max(rect.bottom());
                    rects[other] = Rect::from_xywh(left, top, right - left, bottom - top);
                    grown |= rects[other] != around;
                } else {
                    rects[kept] = rect;
                    kept += 1;
                }
            }
            rects.truncate(kept);
            if !grown {
                break;
            }
        }
    }

    #[cfg(test)]
    fn present_damage_rects(
        rects: &[Rect],
        window_size: Size,
        scale_milli: u32,
    ) -> Option<Vec<DamageRect>> {
        let mut damage = Vec::new();
        if Self::present_damage_rects_into(rects, window_size, scale_milli, &mut damage) {
            Some(damage)
        } else {
            None
        }
    }

    // Presentation coalescing can bridge a gap containing another reader.
    // Close over the actual clear/present regions, not only the original seeds.
    fn dependency_damage_rects(
        ctx: &PaintContext<'_>,
        changes: &[Rect],
        viewport: Rect,
        scale_milli: u32,
        repairs_locally: bool,
    ) -> Option<Vec<DamageRect>> {
        let factor = scale_milli.max(1) as f32 / 1000.;
        let width = Self::scale_len(viewport.size.width as u32, scale_milli);
        let height = Self::scale_len(viewport.size.height as u32, scale_milli);
        let mut regions = ctx.dependent_damage(changes, viewport, scale_milli);
        if repairs_locally {
            let mut damage = Vec::new();
            return Self::present_damage_rects_into(
                &regions,
                viewport.size,
                scale_milli,
                &mut damage,
            )
            .then_some(damage);
        }
        loop {
            regions = ctx.reconstruction_regions(&regions, viewport, scale_milli);
            let mut before = regions
                .iter()
                .map(|r| Self::rect_to_damage(*r, scale_milli, width, height))
                .filter(|r| r.2 != 0 && r.3 != 0)
                .collect::<Vec<_>>();
            before.sort_unstable();
            let mut damage = Vec::new();
            if !Self::present_damage_rects_into(&regions, viewport.size, scale_milli, &mut damage) {
                return None;
            }
            damage.sort_unstable();
            if damage == before {
                return Some(damage);
            }
            regions = damage
                .iter()
                .map(|&(x, y, w, h)| {
                    Rect::from_xywh(
                        x as f32 / factor,
                        y as f32 / factor,
                        w as f32 / factor,
                        h as f32 / factor,
                    )
                })
                .collect();
        }
    }

    fn present_damage_rects_into(
        rects: &[Rect],
        window_size: Size,
        scale_milli: u32,
        damage: &mut Vec<DamageRect>,
    ) -> bool {
        damage.clear();
        let physical_width = Self::scale_len(window_size.width as u32, scale_milli);
        let physical_height = Self::scale_len(window_size.height as u32, scale_milli);
        for rect in rects {
            let damage_rect =
                Self::rect_to_damage(*rect, scale_milli, physical_width, physical_height);
            if damage_rect.2 > 0 && damage_rect.3 > 0 {
                damage.push(damage_rect);
            }
        }

        damage::coalesce(damage);

        let damage_area = damage::total_area(damage);
        let window_area = (physical_width as u64).saturating_mul(physical_height as u64);
        if damage_area >= window_area {
            damage.clear();
            return false;
        }

        true
    }

    fn store_paint_damage(&mut self, partial: bool) {
        if partial {
            let damage = self.paint_damage.get_or_insert_with(Vec::new);
            damage.clear();
            damage.extend_from_slice(&self.dirty_scratch.damage);
            let scale = self.scale_milli.max(1) as f32 / 1000.0;
            self.dirty_scratch.rects.clear();
            self.dirty_scratch
                .rects
                .extend(damage.iter().map(|&(x, y, width, height)| {
                    Rect::from_xywh(
                        x as f32 / scale,
                        y as f32 / scale,
                        width as f32 / scale,
                        height as f32 / scale,
                    )
                }));
        } else {
            self.paint_damage = None;
        }
    }

    fn scale_len(value: u32, scale_milli: u32) -> u32 {
        ((value as u64)
            .saturating_mul(scale_milli.max(1) as u64)
            .saturating_add(999)
            / 1000)
            .max(1) as u32
    }

    fn rect_to_damage(
        rect: Rect,
        scale_milli: u32,
        physical_width: u32,
        physical_height: u32,
    ) -> DamageRect {
        let scale = scale_milli.max(1) as f32 / 1000.0;
        let x0 = libm::floorf(rect.origin.x * scale).max(0.0);
        let y0 = libm::floorf(rect.origin.y * scale).max(0.0);
        let x1 = libm::ceilf((rect.origin.x + rect.size.width) * scale).min(physical_width as f32);
        let y1 =
            libm::ceilf((rect.origin.y + rect.size.height) * scale).min(physical_height as f32);
        (
            x0 as u32,
            y0 as u32,
            (x1 - x0).max(0.0) as u32,
            (y1 - y0).max(0.0) as u32,
        )
    }

    /// Handle a render frame and return the buffer with physical damage rectangles.
    ///
    /// The damage is `None` when the whole window should be presented.
    pub fn render_with_damage(&mut self) -> Option<(&Buffer, Option<&[DamageRect]>)> {
        match self.render_for_present().ok()? {
            PresentedFrame::Cpu { buffer, damage } => Some((buffer, damage)),
            PresentedFrame::External | PresentedFrame::Idle => None,
        }
    }

    /// Render a frame using the configured paint backend.
    ///
    /// CPU frames still need to be passed to the platform window. External
    /// frames have already been presented by their backend.
    ///
    /// # Returns
    ///
    /// The frame presentation state, or a backend rendering error.
    pub fn render_for_present(&mut self) -> crate::error::Result<PresentedFrame<'_>> {
        let started = crate::debug::frame_log_enabled().then(crate::clock::Instant::now);
        crate::graphics::set_current_scale_milli(self.scale_milli);
        let mut focus_us = 0;
        let mut overlays_us = 0;
        let timings = self.pipeline_owner.flush_before_paint(
            &mut self.element_tree,
            self.window_size,
            |tree, scope| {
                let input_started = started.map(|_| crate::clock::Instant::now());
                let changes = self.scene_metadata.sync(tree, scope);
                changes.note();
                if scope.geometry || changes.topology || changes.popup {
                    self.select_popup_input_synced = false;
                }
                if changes.input || scope.geometry {
                    #[cfg(test)]
                    {
                        self.paint_test_counters.focus_reconciliations += 1;
                    }
                    self.event_dispatcher.reconcile_known_focus(
                        tree,
                        self.scene_metadata.focus_claims(),
                        self.scene_metadata.focus_marks(),
                    );
                    for id in self.event_dispatcher.take_settled_marks() {
                        if let Some(element) = tree.find_element(id) {
                            self.scene_metadata.refresh_focus_mark(element);
                        }
                    }
                }
                self.event_dispatcher.forget_missing_gestures(tree);
                self.event_dispatcher.land_drag(tree);
                focus_us = input_started.map_or(0, |start| start.elapsed().as_micros());
                self.overlays.apply(tree);
                overlays_us =
                    input_started.map_or(0, |start| start.elapsed().as_micros()) - focus_us;
                self.event_dispatcher.observe_layout(
                    tree,
                    self.scene_metadata.input_observers(),
                    scope.may_move(),
                    self.context_menu.is_some(),
                );
            },
        );
        self.refresh_painted_metadata();
        let popup_started = started.map(|_| crate::clock::Instant::now());
        if !self.select_popup_input_synced || self.select_overlay_active {
            self.sync_select_popup_viewports();
        }
        let popup_us = popup_started.map_or(0, |start| start.elapsed().as_micros());
        let layout_us = started.map(|start| start.elapsed().as_micros());
        let background_color = self.extract_background_color();
        let pipeline_id = self.pipeline_id().get();
        let result = self.render_paint_path(background_color);
        if !matches!(&result, Ok(PresentedFrame::Idle))
            && let Some(start) = started
            && let Some(timings) = timings
        {
            crate::logln!(
                "[ScrollTiming] layout_us={} frame_us={} pipeline={} collect_us={} build_us={} relayout_us={} input_us={} focus_us={} overlays_us={} buffers_us={} popup_us={} build_ids={} layout_ids={} paint_ids={}",
                layout_us.unwrap_or_default(),
                start.elapsed().as_micros(),
                pipeline_id,
                timings.collect_us,
                timings.build_us,
                timings.layout_us,
                timings.input_us,
                focus_us,
                overlays_us,
                timings.buffers_us,
                popup_us,
                timings.build_ids,
                timings.layout_ids,
                timings.paint_ids,
            );
        }
        result
    }

    /// Get the current window size
    pub fn window_size(&self) -> Size {
        self.window_size
    }

    /// Handle an event
    ///
    /// In a full implementation, this would route events through the
    /// EventDispatcher to the target elements.
    pub fn handle_event(&mut self, event: &crate::event::Event) -> bool {
        let handled = self.route_event(event);
        // Most events can move the focus, also without anything to draw again. A
        // modifier key is an unknown key as well.
        use crate::event::{Event, KeyCode, KeyEvent, MouseEvent};
        let leaves_focus = match event {
            Event::ModifiersChanged(_)
            | Event::Mouse(MouseEvent::Moved { .. } | MouseEvent::Wheel { .. }) => true,
            Event::Keyboard(
                KeyEvent::Pressed { keycode, .. } | KeyEvent::Released { keycode, .. },
            ) => *keycode == KeyCode::Unknown && !handled,
            _ => false,
        };
        if leaves_focus {
            self.event_dispatcher.note_focus_may_be_stale(true);
        } else {
            self.event_dispatcher.forget_focus_settled();
        }
        let covered = self.context_menu.is_some();
        self.event_dispatcher
            .observe_event(&self.element_tree, event, covered);
        handled
    }

    fn route_event(&mut self, _event: &crate::event::Event) -> bool {
        self.event_dispatcher
            .note_focus_may_be_stale(self.pipeline_owner.has_dirty());
        crate::graphics::set_current_scale_milli(self.scale_milli);
        self.invalidate_text_clipboard_for_event(_event);
        if matches!(_event, crate::event::Event::Exposed) {
            self.request_redraw();
        }
        let key_repeats = self.track_held_key(_event);
        if self.context_menu_swallow_release
            && matches!(
                _event,
                crate::event::Event::Mouse(
                    crate::event::MouseEvent::ButtonReleased { .. }
                        | crate::event::MouseEvent::ButtonCancelled { .. }
                )
            )
        {
            self.context_menu_swallow_release = false;
            return true;
        }

        if let Some(popup) = self.context_menu.as_mut() {
            let (consume, dismiss) = popup.handle(_event);
            if dismiss {
                self.close_context_menu();
                self.context_menu_swallow_release = matches!(
                    _event,
                    crate::event::Event::Mouse(crate::event::MouseEvent::ButtonPressed { .. })
                );
            }
            if consume || dismiss {
                self.request_redraw();
            }
            // A second secondary click can open another provider at its new
            // position instead of requiring a separate dismissal click.
            if consume
                && !matches!(
                    _event,
                    crate::event::Event::Mouse(crate::event::MouseEvent::ButtonPressed {
                        button: crate::event::MouseButton::Right,
                        ..
                    })
                )
            {
                return true;
            }
        }
        if let crate::event::Event::Mouse(crate::event::MouseEvent::ButtonPressed {
            button: crate::event::MouseButton::Right,
            x,
            y,
            ..
        }) = _event
        {
            let point = Point::new(*x, *y);
            let menu = self
                .event_dispatcher
                .hit_test_with_path(&self.element_tree, point)
                .and_then(|hit| {
                    // The path begins at what was hit, and the closest one wins.
                    let has_menu = |element: &&&dyn crate::element::Element| {
                        let object = element.render_object();
                        object.is_some_and(|object| object.context_menu().is_some())
                    };
                    let provider = hit.path.iter().find(has_menu)?;
                    let mut around = crate::element::Space::WINDOW;
                    for element in hit.path.iter().rev() {
                        let space = around.enter(*element);
                        if let Some(object) = element.render_object() {
                            let flat = space.flat_point(point);
                            let origin = space.origin;
                            object.context_menu_opens(Point::new(
                                flat.x - origin.x,
                                flat.y - origin.y,
                            ));
                        }
                        around = space.children_of(*element);
                    }
                    let menu = provider.render_object()?.context_menu()?;
                    Some((menu, provider.environment().cloned()))
                })
                .or_else(|| Some((self.text_edit_context_menu(point)?, None)));
            if let Some((menu, environment)) = menu {
                match environment {
                    Some(environment) => self.open_context_menu_in(menu, point, environment),
                    None => self.open_context_menu_at(menu, point),
                }
                return true;
            }
        }

        if self.handle_text_edit_shortcut(_event) {
            return true;
        }

        // Collapsed selects do not need new viewport geometry for every sample
        // in a motion burst. A discrete event may open a popup; refresh on the
        // next event, and always keep open popups current while scrolling.
        if self.select_overlay_active || !self.select_popup_input_synced {
            self.sync_select_popup_viewports();
        }
        if !_event.is_continuous_motion() {
            self.select_popup_input_synced = false;
        }
        if self.overlays.handle_event(_event) {
            self.overlays.apply_presentation(&mut self.element_tree);
            self.request_redraw();
            return true;
        }
        let started = (crate::debug::frame_log_enabled()
            && matches!(
                _event,
                crate::event::Event::Mouse(crate::event::MouseEvent::Wheel { .. })
            ))
        .then(crate::clock::Instant::now);
        let handled = self
            .event_dispatcher
            .dispatch(&mut self.element_tree, _event);
        if let Some((menu, at, environment)) = self.event_dispatcher.take_pending_context_menu() {
            self.open_context_menu_in(menu, at, environment);
            return true;
        }
        self.reveal_tab_stop();
        let handled = handled || (!key_repeats && self.use_shortcut(_event));
        self.sync_drag_preview();
        if let Some(started) = started {
            crate::logln!(
                "[ScrollTiming] input_us={} handled={handled}",
                started.elapsed().as_micros()
            );
        }
        handled
    }

    /// Handle files that another application drags over this window. Returns
    /// whether a view would take or took them.
    pub fn handle_file_drag(&mut self, drag: crate::file_drop::FileDrag) -> bool {
        if self.context_menu.is_some() {
            self.close_context_menu();
            self.request_redraw();
        }
        let taken = self
            .event_dispatcher
            .drag_files(&mut self.element_tree, drag);
        self.event_dispatcher.observe_file_drag(&self.element_tree);
        self.sync_drag_preview();
        taken
    }

    /// Whether a shared popup currently owns keyboard and pointer input.
    pub fn context_menu_is_open(&self) -> bool {
        self.context_menu.is_some()
    }

    /// Present a menu at a window-local logical position without moving core focus.
    /// The popup is clamped to the window and dismisses on Escape or outside click.
    pub fn open_context_menu_at(&mut self, menu: crate::views::Menu, point: Point) {
        let window = self.element_tree.root().and_then(|root| {
            let mut element = root;
            // Ask the window rather than what the application is made of.
            while !element
                .render_object()
                .is_some_and(|object| object.as_any().is::<WindowRenderObject>())
            {
                element = element.children().first()?.as_ref();
            }
            element.environment().cloned()
        });
        self.open_context_menu_in(menu, point, window.unwrap_or_default());
    }

    /// Present a menu with the colors of the view it belongs to.
    pub(super) fn open_context_menu_in(
        &mut self,
        menu: crate::views::Menu,
        point: Point,
        environment: crate::environment::Values,
    ) {
        if menu.items().is_empty() {
            return;
        }
        self.event_dispatcher.hide_tooltip(&self.element_tree);
        // The menu takes the rest of the input, the release included.
        self.event_dispatcher.cancel_drag(&mut self.element_tree);
        self.event_dispatcher
            .cancel_gestures(&mut self.element_tree);
        self.context_menu = Some(context_menu::ContextMenuPopup::new(
            menu,
            point,
            self.window_size,
            environment,
        ));
        self.request_redraw();
    }

    /// Whether a scroll owner needs another animation tick.
    pub fn has_active_animation(&self) -> bool {
        self.event_dispatcher.has_active_animation() || self.has_visual_animation()
    }

    /// Whether declarative presentation properties need a display frame.
    pub fn has_visual_animation(&self) -> bool {
        self.visual_animations.is_active(self.pipeline_id())
            || self.leaving_context_menu.is_some()
            || (self.context_menu.as_ref()).is_some_and(|menu| menu.is_moving())
    }

    /// Advance only declarative presentation properties, at most once per frame grant.
    pub fn advance_visual_animations(&mut self, elapsed: core::time::Duration) -> bool {
        crate::graphics::set_current_scale_milli(self.scale_milli);
        let menu_moved = self.advance_context_menus(Some(elapsed));
        let id = self.pipeline_id();
        let moved = (self.visual_animations).advance(id, &mut self.element_tree, elapsed, false);
        if moved {
            // What is dragged may be over something else now.
            self.event_dispatcher.retarget_drag(&mut self.element_tree);
        }
        moved || menu_moved
    }

    fn advance_context_menus(&mut self, elapsed: Option<core::time::Duration>) -> bool {
        let mut moved = false;
        let menus = [&mut self.leaving_context_menu, &mut self.context_menu];
        for menu in menus.into_iter().flatten() {
            let rect = menu.advance(elapsed);
            moved |= rect.is_some();
            self.context_menu_damage.extend(rect);
        }
        if (self.leaving_context_menu.as_ref()).is_some_and(|menu| !menu.is_visible()) {
            self.leaving_context_menu = None;
        }
        moved
    }

    fn shows_context_menu(&self) -> bool {
        self.context_menu.is_some() || self.leaving_context_menu.is_some()
    }

    /// Give input back at once. Only the picture of the menu stays a moment.
    fn close_context_menu(&mut self) {
        if let Some(mut menu) = self.context_menu.take() {
            menu.close();
            self.leaving_context_menu = menu.is_visible().then_some(menu);
        }
    }

    fn drop_context_menus(&mut self) {
        self.context_menu = None;
        self.leaving_context_menu = None;
        self.context_menu_damage.clear();
    }

    /// Whether scrolling motion, a held button or a drag needs regular ticks.
    pub(crate) fn has_interaction_animation(&self) -> bool {
        self.event_dispatcher.has_active_animation()
    }

    pub(crate) fn advance_interaction_animations(&mut self, elapsed: core::time::Duration) -> bool {
        let advanced = self
            .event_dispatcher
            .advance_animations(&mut self.element_tree, elapsed);
        if let Some((menu, at, environment)) = self.event_dispatcher.take_pending_context_menu() {
            self.open_context_menu_in(menu, at, environment);
        }
        self.sync_drag_preview();
        advanced
    }

    #[cfg(test)]
    pub(crate) fn has_drag_preview(&self) -> bool {
        self.event_dispatcher.drag_preview().is_some()
    }

    #[cfg(test)]
    pub(crate) fn drag_preview(&self) -> Option<&crate::views::drag_drop::DragPreview> {
        self.event_dispatcher.drag_preview()
    }

    fn sync_drag_preview(&mut self) {
        self.pipeline_owner
            .set_dragged(&mut self.element_tree, self.event_dispatcher.drag_preview());
    }

    /// Advance animations using elapsed monotonic time from the application loop.
    pub fn advance_animations(&mut self, elapsed: core::time::Duration) -> bool {
        crate::graphics::set_current_scale_milli(self.scale_milli);
        let interaction = self.advance_interaction_animations(elapsed);
        self.advance_visual_animations(elapsed) || interaction
    }

    /// Cancel animations when the window stops presenting.
    pub fn cancel_animations(&mut self) {
        self.event_dispatcher
            .cancel_animations(&mut self.element_tree);
        self.event_dispatcher.cancel_drag(&mut self.element_tree);
        self.event_dispatcher
            .cancel_gestures(&mut self.element_tree);
        self.advance_context_menus(None);
        self.visual_animations.advance(
            self.pipeline_id(),
            &mut self.element_tree,
            core::time::Duration::ZERO,
            true,
        );
    }

    /// Take emitted events from the event dispatcher
    pub fn take_emitted_events(&mut self) -> Vec<crate::event::Event> {
        self.event_dispatcher.take_emitted_events()
    }

    pub fn focused_text_input_state(&self) -> Option<crate::element::TextInputElementState> {
        self.element_tree.focused_text_input_state()
    }
}

impl Drop for RenderingPipeline {
    fn drop(&mut self) {
        self.teardown();
    }
}

impl Default for RenderingPipeline {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "rebuild_tests.rs"]
mod rebuild_tests;

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod metadata_tests;

#[cfg(test)]
#[path = "hit_tests.rs"]
mod hit_tests;
#[cfg(test)]
#[path = "local_layout_tests.rs"]
mod local_layout_tests;

#[cfg(test)]
#[path = "unchanged_view_tests.rs"]
mod unchanged_view_tests;

#[cfg(test)]
#[path = "damage_tests.rs"]
mod damage_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::ComponentElement;
    use crate::event::{
        Event, KeyCode, KeyEvent, MouseButton, MouseEvent, ScrollSource, TouchChange, TouchFrame,
        TouchPhase, WheelPhase,
    };
    use crate::state::State;
    use crate::testing::alloc_counter::{
        allocation_snapshot, measure_allocations, reset_allocation_counts,
    };
    use crate::view::{View, ViewExt};
    use crate::views::{
        Button, Either, GridView, LazyVStack, MenuBar, MenuItem, NavigationLink, NavigationView,
        Rectangle, ScrollView, ScrollViewRenderObject, ScrollbarVisibility, Select, Slider, Text,
        TextField, Toggle, Window,
    };
    use core::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn presentation_coalescing_recloses_nonlocal_read_dependencies() {
        use crate::renderer::{PaintDependencies, PaintRegion};
        let mut ctx = PaintContext::new();
        // Two rectangles touch at a corner. Presentation merges their bounds,
        // which introduces a previously clean gap containing this reader.
        ctx.draw_extension_with_dependencies(
            Rect::from_xywh(60., 0., 10., 10.),
            alloc::sync::Arc::new(1u32),
            PaintDependencies::new(
                PaintRegion::Rect(Rect::from_xywh(60., 0., 10., 10.)),
                PaintRegion::Rect(Rect::from_xywh(5., 20., 5., 5.)),
            ),
        );
        let damage = RenderingPipeline::dependency_damage_rects(
            &ctx,
            &[
                Rect::from_xywh(0., 0., 20., 20.),
                Rect::from_xywh(20., 20., 20., 20.),
            ],
            Rect::from_xywh(0., 0., 100., 100.),
            1000,
            false,
        )
        .unwrap();
        assert!(
            damage
                .iter()
                .any(|&(x, y, w, h)| x <= 60 && y == 0 && x + w >= 70 && y + h >= 10)
        );
    }

    #[test]
    fn direct_backend_scrolls_virtual_rows_without_cpu_raster_pictures() {
        use crate::renderer::PaintCommand;
        struct DirectBackend {
            renderer: CpuPaintRenderer,
            saw_primitives: Rc<Cell<bool>>,
        }
        impl PaintBackend for DirectBackend {
            fn resize(&mut self, size: Size, scale: u32) {
                self.renderer.resize(size, scale);
            }
            fn render<'a>(
                &'a mut self,
                ctx: &PaintContext<'_>,
                background: crate::color::Color,
                damage: Option<&[Rect]>,
                _: Option<&[DamageRect]>,
            ) -> crate::Result<BackendFrame<'a>> {
                self.saw_primitives.set(
                    ctx.commands()
                        .iter()
                        .any(|c| matches!(c, PaintCommand::FillPath { .. })),
                );
                assert!(
                    ctx.buffers().is_empty(),
                    "Virtual geometry was flattened into CPU bitmaps"
                );
                // A test-only oracle rasterizes what a real GPU receives, to
                // verify actual pixels as well as the absence of CPU pictures.
                self.renderer.set_background_color(background);
                self.renderer.execute_with_damage(ctx, damage);
                Ok(BackendFrame::Cpu {
                    buffer: self.renderer.buffer(),
                })
            }
        }
        let saw_primitives = Rc::new(Cell::new(false));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_paint_backend(Box::new(DirectBackend {
            renderer: CpuPaintRenderer::new(
                Size::new(400.0, 200.0),
                1000,
                crate::color::Color::WHITE,
            ),
            saw_primitives: saw_primitives.clone(),
        }));
        let grid = GridView::new(
            State::new((0usize..1000).collect::<Vec<_>>()),
            State::new(None),
            4,
            100.0,
            |_, item, _| {
                Rectangle::new()
                    .fill(crate::color::Color::rgb(item as u8, 20, 50))
                    .frame(f32::INFINITY, 100.0)
            },
        )
        .row_spacing(10.0)
        .frame(400.0, 200.0);
        pipeline.set_root(
            Window::new("GPU albums", crate::views::RepaintBoundary::new(grid))
                .decorated(false)
                .size(Size::new(400.0, 200.0))
                .create_element(),
        );
        pipeline.layout_initial();
        pipeline.render_with_damage().unwrap();
        assert!(saw_primitives.get());
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -1_000_000.0,
            x: 20.0,
            y: 20.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        let frame = pipeline.render_with_damage().unwrap().0;
        assert_eq!(
            frame.get_pixel(20, 120),
            Some(crate::color::Color::rgb(996usize as u8, 20, 50).to_bgra())
        );
        assert!(pipeline.paint_renderer.is_none());
        assert!(
            pipeline
                .layer_store
                .chunk(LayerId::Chunk {
                    owner: pipeline.element_tree.root().unwrap().id(),
                    ordinal: 0
                })
                .is_none()
        );
        assert_eq!(pipeline.paint_test_counters.boundary_rebuilds, 0);
        assert!(
            pipeline.render_with_damage().is_none(),
            "Idle GPU window submitted another frame"
        );
    }

    #[test]
    fn empty_retained_damage_is_idle_but_visible_gpu_errors_propagate() {
        struct FailingBackend(Rc<Cell<usize>>);
        impl PaintBackend for FailingBackend {
            fn resize(&mut self, _: Size, _: u32) {}
            fn render<'a>(
                &'a mut self,
                _: &PaintContext<'_>,
                _: crate::color::Color,
                _: Option<&[Rect]>,
                _: Option<&[DamageRect]>,
            ) -> crate::Result<BackendFrame<'a>> {
                self.0.set(self.0.get() + 1);
                Err(crate::Error::RenderError)
            }
        }
        let attempts = Rc::new(Cell::new(0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_paint_backend(Box::new(FailingBackend(attempts.clone())));
        pipeline.paint_damage = Some(Vec::new());
        assert!(matches!(
            pipeline.render_prepared_retained_composite(crate::color::Color::BLACK),
            Ok(PresentedFrame::Idle)
        ));
        assert_eq!(attempts.get(), 0);
        pipeline.paint_damage = Some(alloc::vec![(0, 0, 1, 1)]);
        assert!(matches!(
            pipeline.render_prepared_retained_composite(crate::color::Color::BLACK),
            Err(crate::Error::RenderError)
        ));
        assert_eq!(attempts.get(), 1);
    }

    fn touch_frame(serial: u64, id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::TouchFrame(TouchFrame {
            seat_id: 0,
            serial,
            time_ns: serial * 16_000_000,
            changes: alloc::vec![TouchChange {
                seat_id: 0,
                serial,
                time_ns: serial * 16_000_000,
                id,
                phase,
                x,
                y,
                pressure: None,
                touch_major: None,
            }],
        })
    }

    #[test]
    fn slider_claims_horizontal_touch_drag_but_leaves_vertical_scroll_to_parent() {
        let value = State::new(0.2_f32);
        let slider = Slider::new(value.clone());
        let dragging = slider.get_dragging().clone();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            ScrollView::new(slider)
                .content_size(800.0, 1_200.0)
                .create_element(),
        );
        pipeline.layout_initial();

        for event in [
            touch_frame(1, 1, TouchPhase::Down, 50.0, 10.0),
            touch_frame(2, 1, TouchPhase::Move, 250.0, 11.0),
        ] {
            pipeline.handle_event(&event);
        }
        assert!(dragging.get());
        assert!(value.get() > 0.25);
        let offset = |pipeline: &RenderingPipeline| {
            pipeline
                .element_tree()
                .root()
                .unwrap()
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<ScrollViewRenderObject<Slider>>()
                .unwrap()
                .offset()
                .1
        };
        assert_eq!(offset(&pipeline), 0.0);
        pipeline.handle_event(&touch_frame(3, 1, TouchPhase::Up, 300.0, 11.0));
        assert!(!dragging.get());
        let committed = value.get();

        for event in [
            touch_frame(4, 2, TouchPhase::Down, 50.0, 10.0),
            touch_frame(5, 2, TouchPhase::Move, 51.0, -30.0),
            touch_frame(6, 2, TouchPhase::Up, 51.0, -30.0),
        ] {
            pipeline.handle_event(&event);
        }
        assert_eq!(value.get(), committed);
        assert!(!dragging.get());
        assert!(offset(&pipeline) > 0.0);
    }

    #[test]
    fn motion_bursts_reuse_collapsed_popup_geometry_and_refresh_after_opening() {
        let selected = State::new(0);
        let select = Select::new(
            vec![String::from("First"), String::from("Second")],
            selected,
        );
        let expanded = select.expanded().clone();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(select.create_element());
        pipeline.layout_initial();
        pipeline.sync_select_popup_viewports();
        pipeline.reset_paint_test_counters();
        for serial in 1..=20 {
            pipeline.handle_event(&touch_frame(serial, 1, TouchPhase::Move, 10.0, 10.0));
        }
        assert_eq!(pipeline.paint_test_counters.popup_viewport_syncs, 0);
        pipeline.handle_event(&touch_frame(21, 1, TouchPhase::Down, 10.0, 10.0));
        pipeline.handle_event(&touch_frame(22, 1, TouchPhase::Up, 10.0, 10.0));
        assert!(expanded.get());
        // Opening was processed synchronously. The next event must discover
        // the popup even without a render between events in the same batch.
        pipeline.handle_event(&touch_frame(23, 2, TouchPhase::Move, 10.0, 10.0));
        assert!(pipeline.select_overlay_active);
        let syncs = pipeline.paint_test_counters.popup_viewport_syncs;
        pipeline.handle_event(&touch_frame(24, 2, TouchPhase::Move, 10.0, 20.0));
        assert_eq!(pipeline.paint_test_counters.popup_viewport_syncs, syncs + 1);
        pipeline.teardown();
    }

    #[test]
    fn touch_toggles_and_selects_only_after_a_tap() {
        let is_on = State::new(false);
        let mut toggle_pipeline = RenderingPipeline::new();
        toggle_pipeline.set_root(Toggle::new(is_on.clone()).create_element());
        toggle_pipeline.layout_initial();
        for event in [
            touch_frame(1, 1, TouchPhase::Down, 10.0, 10.0),
            touch_frame(2, 1, TouchPhase::Move, 10.0, 30.0),
            touch_frame(3, 1, TouchPhase::Up, 10.0, 30.0),
        ] {
            toggle_pipeline.handle_event(&event);
        }
        assert!(!is_on.get());
        toggle_pipeline.handle_event(&touch_frame(4, 2, TouchPhase::Down, 10.0, 10.0));
        assert!(!is_on.get());
        toggle_pipeline.handle_event(&touch_frame(5, 2, TouchPhase::Up, 10.0, 10.0));
        assert!(is_on.get());

        let selected = State::new(0);
        let row_height = 32.0;
        let select = Select::new(
            alloc::vec![String::from("First"), String::from("Second")],
            selected.clone(),
        )
        .row_height(row_height);
        let expanded = select.expanded().clone();
        let mut select_pipeline = RenderingPipeline::new();
        select_pipeline.set_root(select.create_element());
        select_pipeline.layout_initial();
        select_pipeline.handle_event(&touch_frame(6, 3, TouchPhase::Down, 10.0, 10.0));
        select_pipeline.handle_event(&touch_frame(7, 3, TouchPhase::Up, 10.0, 10.0));
        assert!(expanded.get());
        let trigger_height = select_pipeline
            .element_tree()
            .root()
            .unwrap()
            .bounds()
            .size
            .height;
        // The form popup is detached: 6px gap, 4px inset, then row centers.
        // Rows keep their preferred height even when the root trigger stretches.
        let second_row_y = trigger_height + 6.0 + 4.0 + row_height * 1.5;
        select_pipeline.handle_event(&touch_frame(8, 4, TouchPhase::Down, 10.0, second_row_y));
        assert_eq!(selected.get(), 0);
        assert!(expanded.get());
        select_pipeline.handle_event(&touch_frame(9, 4, TouchPhase::Up, 10.0, second_row_y));
        assert_eq!(selected.get(), 1);
        assert!(!expanded.get());
    }

    #[test]
    fn select_overlay_escapes_ancestor_clip_hits_above_trigger_and_repairs_close_damage() {
        fn find_select(element: &dyn Element, parent: Point) -> Option<(ElementId, Point)> {
            let origin = Point::new(
                parent.x + element.position().x,
                parent.y + element.position().y,
            );
            if element
                .render_object()
                .is_some_and(|ro| ro.as_any().is::<crate::views::SelectRenderObject>())
            {
                return Some((element.id(), origin));
            }
            element
                .children()
                .iter()
                .find_map(|child| find_select(child.as_ref(), origin))
        }
        struct CommandBackend {
            renderer: CpuPaintRenderer,
            retained: bool,
        }
        impl PaintBackend for CommandBackend {
            fn supports_retained_display_lists(&self) -> bool {
                self.retained
            }
            fn resize(&mut self, size: Size, scale: u32) {
                self.renderer.resize(size, scale);
            }
            fn render<'a>(
                &'a mut self,
                context: &PaintContext<'_>,
                background: crate::Color,
                damage: Option<&[Rect]>,
                _: Option<&[DamageRect]>,
            ) -> crate::Result<BackendFrame<'a>> {
                assert!(
                    context.buffers().is_empty(),
                    "direct/SGFX path must retain vector menu geometry"
                );
                self.renderer.set_background_color(background);
                self.renderer.execute_with_damage(context, damage);
                Ok(BackendFrame::Cpu {
                    buffer: self.renderer.buffer(),
                })
            }
        }
        // CPU pictures, direct commands, and retained command lists.
        for mode in 0..3 {
            let selected = State::new(1);
            let select = Select::new(
                alloc::vec![
                    String::from("Compact"),
                    String::from("Regular"),
                    String::from("Comfortable")
                ],
                selected.clone(),
            )
            .style(crate::views::SelectStyle::Menu)
            .width(260.0);
            let expanded = select.expanded().clone();
            let mut pipeline = RenderingPipeline::new();
            if mode >= 1 {
                pipeline.set_paint_backend(Box::new(CommandBackend {
                    renderer: CpuPaintRenderer::new(
                        Size::new(400.0, 240.0),
                        1000,
                        crate::Color::WHITE,
                    ),
                    retained: mode == 2,
                }));
            }
            pipeline.set_root(
                Window::new(
                    "Select overlay",
                    crate::views::VStack::new((
                        Rectangle::new()
                            .fill(crate::Color::WHITE)
                            .frame(360.0, 80.0),
                        select.clip().frame(260.0, 36.0),
                        Rectangle::new()
                            .fill(crate::Color::WHITE)
                            .frame(360.0, 100.0),
                    ))
                    .spacing(0.0),
                )
                .decorated(false)
                .size(Size::new(400.0, 240.0))
                .create_element(),
            );
            pipeline.layout_initial();
            let baseline = pipeline.render().unwrap().as_slice().to_vec();
            let (id, origin) =
                find_select(pipeline.element_tree.root().unwrap(), Point::ZERO).unwrap();
            let click = |pressed: bool, x: f32, y: f32| {
                Event::Mouse(if pressed {
                    MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        x,
                        y,
                        click_count: 1,
                    }
                } else {
                    MouseEvent::ButtonReleased {
                        button: MouseButton::Left,
                        x,
                        y,
                        click_count: 1,
                    }
                })
            };
            let trigger_x = origin.x + 245.0;
            let trigger_y = origin.y + 18.0;
            pipeline.handle_event(&click(true, trigger_x, trigger_y));
            pipeline.handle_event(&click(false, trigger_x, trigger_y));
            assert!(expanded.get());
            let opened = pipeline.render().unwrap().as_slice().to_vec();
            let select_ro = pipeline
                .element_tree
                .find_element(id)
                .unwrap()
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::views::SelectRenderObject>()
                .unwrap();
            let first_x = (0..400)
                .find(|x| {
                    select_ro.option_index_at_point(Point::new(*x as f32 - origin.x, -6.0))
                        == Some(0)
                })
                .unwrap() as f32
                + 12.0;
            let first_y = origin.y - 6.0;
            let changed_above = ((origin.y as i32 - 20).max(0)..origin.y as i32).any(|y| {
                (0..400).any(|x| opened[y as usize * 400 + x] != baseline[y as usize * 400 + x])
            });
            assert!(
                changed_above,
                "popup text above trigger must paint outside clip, mode={mode}"
            );
            pipeline.handle_event(&Event::Mouse(MouseEvent::Moved {
                x: first_x,
                y: first_y,
            }));
            let hovered = pipeline
                .element_tree
                .find_element(id)
                .unwrap()
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::views::SelectRenderObject>()
                .unwrap()
                .hovered_index();
            assert_eq!(hovered, Some(0), "negative local-Y hover must escape clip");
            pipeline.render().unwrap();
            pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Escape,
                modifiers: crate::event::KeyModifiers::empty(),
            }));
            assert!(!expanded.get());
            let repaired = pipeline.render().unwrap().as_slice().to_vec();
            pipeline.request_redraw();
            let full = pipeline.render().unwrap().as_slice().to_vec();
            let mismatch = repaired
                .iter()
                .zip(&full)
                .enumerate()
                .find(|(_, (a, b))| a != b);
            assert!(
                mismatch.is_none(),
                "closing overlay must remove old pixels, mode={mode}: {mismatch:?}"
            );
            pipeline.handle_event(&click(true, trigger_x, trigger_y));
            pipeline.handle_event(&click(false, trigger_x, trigger_y));
            pipeline.handle_event(&click(true, first_x, first_y));
            pipeline.handle_event(&click(false, first_x, first_y));
            assert_eq!(
                selected.get(),
                0,
                "mouse must select a row above its trigger"
            );
            assert!(!expanded.get());
        }
    }

    #[test]
    fn select_popup_partial_repaint_matches_fresh_repaint() {
        fn find_select(element: &dyn Element, parent: Point) -> Option<(ElementId, Point)> {
            let origin = Point::new(
                parent.x + element.position().x,
                parent.y + element.position().y,
            );
            if element
                .render_object()
                .is_some_and(|ro| ro.as_any().is::<crate::views::SelectRenderObject>())
            {
                return Some((element.id(), origin));
            }
            element
                .children()
                .iter()
                .find_map(|child| find_select(child.as_ref(), origin))
        }

        fn diff_bounds(a: &[u32], b: &[u32]) -> (usize, Option<(usize, usize, usize, usize)>) {
            let mut count = 0usize;
            let mut bounds: Option<(usize, usize, usize, usize)> = None;
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                if x != y {
                    count += 1;
                    let px = i % 400;
                    let py = i / 400;
                    let entry = bounds.get_or_insert((px, py, px, py));
                    entry.0 = entry.0.min(px);
                    entry.1 = entry.1.min(py);
                    entry.2 = entry.2.max(px);
                    entry.3 = entry.3.max(py);
                }
            }
            (count, bounds)
        }

        struct CommandBackend {
            renderer: CpuPaintRenderer,
            retained: bool,
        }
        impl PaintBackend for CommandBackend {
            fn supports_retained_display_lists(&self) -> bool {
                self.retained
            }
            fn resize(&mut self, size: Size, scale: u32) {
                self.renderer.resize(size, scale);
            }
            fn render<'a>(
                &'a mut self,
                context: &PaintContext<'_>,
                background: crate::Color,
                damage: Option<&[Rect]>,
                _: Option<&[DamageRect]>,
            ) -> crate::Result<BackendFrame<'a>> {
                self.renderer.set_background_color(background);
                self.renderer.execute_with_damage(context, damage);
                Ok(BackendFrame::Cpu {
                    buffer: self.renderer.buffer(),
                })
            }
        }
        for zero_width in [false, true] {
            for mode in 0..3 {
                let selected = State::new(1);
                let labels = alloc::vec![
                    String::from("A considerably longer option label here"),
                    String::from("Regular"),
                    String::from("Comfortable"),
                ];
                let select = Select::new(labels, selected.clone())
                    .style(crate::views::SelectStyle::Menu)
                    .width(260.0);
                let expanded = select.expanded().clone();
                let mut pipeline = RenderingPipeline::new();
                if mode >= 1 {
                    pipeline.set_paint_backend(Box::new(CommandBackend {
                        renderer: CpuPaintRenderer::new(
                            Size::new(400.0, 240.0),
                            1000,
                            crate::Color::WHITE,
                        ),
                        retained: mode == 2,
                    }));
                }
                pipeline.set_root(
                    Window::new(
                        "Select overflow probe",
                        crate::views::HStack::new((
                            crate::views::AnyView::new(if zero_width {
                                crate::views::AnyView::new(
                                    crate::views::VStack::new((select.clone().clip(),))
                                        .frame_width(0.0),
                                )
                            } else {
                                crate::views::AnyView::new(select.clone().clip().frame(260.0, 36.0))
                            }),
                            Rectangle::new()
                                .fill(crate::Color::rgb(200, 30, 30))
                                .frame(120.0, 100.0),
                        ))
                        .alignment(crate::Alignment::TopLeading),
                    )
                    .decorated(false)
                    .size(Size::new(400.0, 240.0))
                    .create_element(),
                );
                pipeline.layout_initial();
                let _ = pipeline.render().unwrap().as_slice().to_vec();
                let (id, origin) =
                    find_select(pipeline.element_tree.root().unwrap(), Point::ZERO).unwrap();
                let click = |pressed: bool, x: f32, y: f32| {
                    Event::Mouse(if pressed {
                        MouseEvent::ButtonPressed {
                            button: MouseButton::Left,
                            x,
                            y,
                            click_count: 1,
                        }
                    } else {
                        MouseEvent::ButtonReleased {
                            button: MouseButton::Left,
                            x,
                            y,
                            click_count: 1,
                        }
                    })
                };
                if zero_width {
                    expanded.set(true);
                } else {
                    pipeline.handle_event(&click(true, origin.x + 30.0, origin.y + 18.0));
                    pipeline.handle_event(&click(false, origin.x + 30.0, origin.y + 18.0));
                }
                assert!(expanded.get(), "zero_width={zero_width}");
                // Let the opening reveal finish, so frames are compared settled.
                pipeline.advance_visual_animations(core::time::Duration::from_secs(1));
                let mut last = pipeline
                    .render()
                    .map(|b| b.as_slice().to_vec())
                    .unwrap_or_default();
                if last.is_empty() {
                    pipeline.request_redraw();
                    last = pipeline
                        .render()
                        .map(|b| b.as_slice().to_vec())
                        .unwrap_or_default();
                }
                assert_eq!(last.len(), 400 * 240, "zero_width={zero_width}");
                let popup = {
                    let element = pipeline.element_tree().find_element(id).unwrap();
                    let object = element.render_object().unwrap();
                    let select = object
                        .as_any()
                        .downcast_ref::<crate::views::SelectRenderObject>()
                        .unwrap();
                    let rect = select.popup_rect();
                    Rect::new(
                        Point::new(origin.x + rect.origin.x, origin.y + rect.origin.y),
                        rect.size,
                    )
                };
                let row_x = popup.origin.x + popup.size.width * 0.5;
                let mut points = alloc::vec![
                    (origin.x + 30.0, origin.y + 14.0),
                    (row_x, popup.origin.y - 10.0),
                ];
                for row in 0..3 {
                    points.push((row_x, popup.origin.y + 16.0 + row as f32 * 24.0));
                }
                for (x, y) in points {
                    pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
                    pipeline.advance_visual_animations(core::time::Duration::from_secs(1));
                    let partial = pipeline
                        .render()
                        .map(|b| b.as_slice().to_vec())
                        .unwrap_or_else(|| last.clone());
                    last = partial.clone();
                    pipeline.request_redraw();
                    let full = pipeline
                        .render()
                        .map(|b| b.as_slice().to_vec())
                        .expect("a requested redraw presents");
                    let (count, bounds) = diff_bounds(&partial, &full);
                    assert_eq!(
                        count, 0,
                        "zero_width={zero_width} mode={mode} point=({x},{y}) bounds={bounds:?}"
                    );
                    // Closing must remove exactly the pixels a fresh frame would.
                    expanded.set(false);
                    assert!(!expanded.get(), "zero_width={zero_width} point=({x},{y})");
                    pipeline.advance_visual_animations(core::time::Duration::from_secs(1));
                    let closed_partial = pipeline
                        .render()
                        .map(|b| b.as_slice().to_vec())
                        .unwrap_or_else(|| partial.clone());
                    last = closed_partial.clone();
                    pipeline.request_redraw();
                    let closed_full = pipeline
                        .render()
                        .map(|b| b.as_slice().to_vec())
                        .expect("a requested redraw presents");
                    let (count, bounds) = diff_bounds(&closed_partial, &closed_full);
                    assert_eq!(
                        count, 0,
                        "close zero_width={zero_width} mode={mode} point=({x},{y}) bounds={bounds:?}"
                    );
                    expanded.set(true);
                    pipeline.advance_visual_animations(core::time::Duration::from_secs(1));
                    if let Some(b) = pipeline.render() {
                        last = b.as_slice().to_vec();
                    }
                }
            }
        }
    }

    #[test]
    fn direct_touch_selects_navigation_sidebar_without_mouse_hover() {
        let callback_count = Rc::new(Cell::new(0));
        let count = callback_count.clone();
        let navigation = NavigationView::new((
            NavigationLink::new("First", || Text::new("first page")),
            NavigationLink::new("Second", || Text::new("second page")).on_select(move || {
                count.set(count.get() + 1);
            }),
        ))
        .sidebar_width(150.0);
        let selected = navigation.selected_index_state().clone();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(navigation.create_element());
        pipeline.layout_initial();
        pipeline.handle_event(&touch_frame(1, 1, TouchPhase::Down, 32.0, 72.0));
        assert_eq!(selected.get(), 0);
        pipeline.handle_event(&touch_frame(2, 1, TouchPhase::Up, 32.0, 72.0));
        assert_eq!(selected.get(), 1);
        assert_eq!(callback_count.get(), 1);
    }

    #[test]
    fn menu_touch_tap_activates_once_on_release_without_hover() {
        let clicks = Rc::new(Cell::new(0));
        let hovers = Rc::new(Cell::new(0));
        let on_click = clicks.clone();
        let on_hover = hovers.clone();
        let bar = MenuBar::new(alloc::vec![
            MenuItem::new("File")
                .on_click(move || on_click.set(on_click.get() + 1))
                .on_hover(move || on_hover.set(on_hover.get() + 1)),
        ]);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(bar.create_element());
        pipeline.layout_initial();
        let frame = |serial, id, phase, x, y| {
            Event::TouchFrame(TouchFrame {
                seat_id: 0,
                serial,
                time_ns: serial * 1_000_000,
                changes: alloc::vec![TouchChange {
                    seat_id: 0,
                    serial,
                    time_ns: serial * 1_000_000,
                    id,
                    phase,
                    x,
                    y,
                    pressure: None,
                    touch_major: None,
                }],
            })
        };
        let down = frame(1, 7, TouchPhase::Down, 10.0, 10.0);
        let up = frame(2, 7, TouchPhase::Up, 10.0, 10.0);
        pipeline.handle_event(&down);
        pipeline.handle_event(&up);
        assert_eq!(clicks.get(), 1);
        assert_eq!(hovers.get(), 0);

        let down = frame(3, 8, TouchPhase::Down, 10.0, 10.0);
        let moved = frame(4, 8, TouchPhase::Move, 10.0, 30.0);
        let up = frame(5, 8, TouchPhase::Up, 10.0, 30.0);
        for event in [&down, &moved, &up] {
            pipeline.handle_event(event);
        }
        assert_eq!(clicks.get(), 1);
        assert_eq!(hovers.get(), 0);
    }

    #[test]
    fn direct_touch_fling_animates_the_scroll_owner_and_stops_on_new_touch_or_edge() {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            ScrollView::new(Text::new("content"))
                .content_size(100.0, 2_000.0)
                .create_element(),
        );
        pipeline.layout_initial();

        let frame = |serial, phase, y| {
            Event::TouchFrame(TouchFrame {
                seat_id: 0,
                serial,
                time_ns: serial * 16_000_000,
                changes: alloc::vec![TouchChange {
                    seat_id: 0,
                    serial,
                    time_ns: serial * 16_000_000,
                    id: 7,
                    phase,
                    x: 50.0,
                    y,
                    pressure: None,
                    touch_major: None,
                }],
            })
        };
        for event in [
            frame(1, TouchPhase::Down, 80.0),
            frame(2, TouchPhase::Move, 60.0),
            frame(3, TouchPhase::Move, 40.0),
            frame(4, TouchPhase::Move, 20.0),
            frame(5, TouchPhase::Up, 20.0),
        ] {
            pipeline.handle_event(&event);
        }
        let offset = |pipeline: &RenderingPipeline| {
            pipeline
                .element_tree()
                .root()
                .unwrap()
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<ScrollViewRenderObject<Text>>()
                .unwrap()
                .offset()
                .1
        };
        let released_offset = offset(&pipeline);
        assert!(released_offset > 0.0);
        assert!(pipeline.has_active_animation());
        pipeline.advance_animations(core::time::Duration::from_millis(16));
        assert!(offset(&pipeline) > released_offset);
        assert!(pipeline.has_dirty());

        pipeline.handle_event(&frame(6, TouchPhase::Down, 50.0));
        let interrupted_offset = offset(&pipeline);
        assert!(!pipeline.has_active_animation());
        pipeline.advance_animations(core::time::Duration::from_millis(100));
        assert_eq!(offset(&pipeline), interrupted_offset);

        pipeline.set_root(
            ScrollView::new(Text::new("short content"))
                .content_size(800.0, 640.0)
                .create_element(),
        );
        pipeline.layout_initial();
        for event in [
            frame(7, TouchPhase::Down, 80.0),
            frame(8, TouchPhase::Move, 60.0),
            frame(9, TouchPhase::Move, 40.0),
            frame(10, TouchPhase::Up, 40.0),
        ] {
            pipeline.handle_event(&event);
        }
        assert_eq!(offset(&pipeline), 40.0);
        assert!(pipeline.has_active_animation());
        pipeline.advance_animations(core::time::Duration::from_millis(16));
        assert_eq!(offset(&pipeline), 40.0);
        assert!(!pipeline.has_active_animation());
    }

    #[test]
    fn direct_touch_momentum_hands_off_from_inner_scroll_to_parent() {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            ScrollView::new(
                ScrollView::new(Text::new("inner content"))
                    .content_size(800.0, 640.0)
                    .frame(800.0, 600.0),
            )
            .content_size(800.0, 1_200.0)
            .create_element(),
        );
        pipeline.layout_initial();

        for (serial, phase, y) in [
            (1, TouchPhase::Down, 80.0),
            (2, TouchPhase::Move, 60.0),
            (3, TouchPhase::Move, 40.0),
            (4, TouchPhase::Up, 40.0),
        ] {
            pipeline.handle_event(&Event::TouchFrame(TouchFrame {
                seat_id: 0,
                serial,
                time_ns: serial * 16_000_000,
                changes: alloc::vec![TouchChange {
                    seat_id: 0,
                    serial,
                    time_ns: serial * 16_000_000,
                    id: 9,
                    phase,
                    x: 50.0,
                    y,
                    pressure: None,
                    touch_major: None,
                }],
            }));
        }

        let parent_offset = |pipeline: &RenderingPipeline| {
            pipeline
                .element_tree()
                .root()
                .unwrap()
                .render_object()
                .unwrap()
                .as_any()
                .downcast_ref::<ScrollViewRenderObject<crate::views::Frame<ScrollView<Text>>>>()
                .unwrap()
                .offset()
                .1
        };
        assert_eq!(parent_offset(&pipeline), 0.0);
        assert!(pipeline.has_active_animation());
        pipeline.advance_animations(core::time::Duration::from_millis(16));
        assert!(parent_offset(&pipeline) > 0.0);
        assert!(pipeline.has_active_animation());
    }

    #[derive(Clone)]
    struct PaintExtensionProbe;

    #[test]
    fn paint_outsets_expand_damage_bounds_conservatively() {
        let bounds = Rect::from_xywh(20.0, 30.0, 80.0, 40.0);
        let expanded = RenderingPipeline::apply_paint_outsets(
            bounds,
            crate::geometry::EdgeInsets::new(6.0, 4.0, 8.0, 10.0),
        );

        assert_eq!(expanded, Rect::from_xywh(14.0, 26.0, 94.0, 54.0));
    }

    #[test]
    fn runtime_input_environment_transition_invalidates_layout_and_paint() {
        let desktop = crate::InputEnvironment::desktop();
        let _environment_guard = crate::input_environment::install_test_input_environment(desktop);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(Rectangle::new().frame(100.0, 100.0).create_element());
        pipeline.layout_initial();
        let _ = pipeline.render_with_damage();
        assert!(!pipeline.has_dirty());

        crate::input_environment::install_input_environment(crate::InputEnvironment::new(
            1,
            Some(true),
            None,
            true,
            false,
            false,
            false,
        ));
        pipeline.invalidate_input_environment();
        assert!(pipeline.has_dirty());
        let _ = pipeline.render_with_damage();
        assert!(!pipeline.has_dirty());
    }

    impl View for PaintExtensionProbe {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::RenderElement::new(
                self.clone(),
                PaintExtensionProbeRenderObject { size: Size::ZERO },
            ))
        }

        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    struct PaintExtensionProbeRenderObject {
        size: Size,
    }

    impl crate::element::RenderObject for PaintExtensionProbeRenderObject {
        fn layout(&mut self, constraints: LayoutConstraints) -> Size {
            self.size = constraints.constrain(Size::new(1.0, 1.0));
            self.size
        }

        fn size(&self) -> Size {
            self.size
        }

        fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
            ctx.draw_extension(Rect::new(origin, self.size), Arc::new(0u8));
        }

        fn emits_paint_extension(&self) -> bool {
            true
        }

        fn as_any(&self) -> &dyn core::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    }

    #[derive(Clone)]
    struct PaintOnlyComponentHarness {
        color: State<crate::color::Color>,
    }

    #[derive(Clone)]
    struct BulkPaintChildren(Vec<State<crate::color::Color>>);

    impl crate::views::containers::ViewTuple for BulkPaintChildren {
        fn create_elements(&self) -> Vec<Box<dyn Element>> {
            self.clone_views()
                .iter()
                .map(|view| view.create_element())
                .collect()
        }
        fn clone_views(&self) -> Vec<Box<dyn View>> {
            self.0
                .iter()
                .map(|color| {
                    Box::new(
                        PaintOnlyComponentHarness {
                            color: color.clone(),
                        }
                        .repaint_boundary(),
                    ) as Box<dyn View>
                })
                .collect()
        }
        fn collect_listenables<'a>(&'a self, _: &mut Vec<&'a dyn crate::state::Listenable>) {}
    }

    #[test]
    fn dense_mixed_self_damage_matches_individual_paths_with_clipping() {
        let colors = (0..MAX_PARTIAL_PAINT_IDS + 8)
            .map(|_| State::new(crate::color::Color::RED))
            .collect();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new(
                "damage",
                ScrollView::new(crate::views::VStack::new(BulkPaintChildren(colors)))
                    .content_size(80.0, 2000.0)
                    .frame(80.0, 100.0),
            )
            .decorated(false)
            .size(Size::new(100.0, 120.0))
            .create_element(),
        );
        pipeline.layout_initial();
        let mut old = BTreeMap::new();
        RenderingPipeline::collect_paint_bounds(
            pipeline.element_tree.root().unwrap(),
            Space::WINDOW,
            None,
            &mut old,
        );
        let ids: Vec<_> = old.keys().copied().collect();
        assert!(ids.len() > MAX_PARTIAL_PAINT_IDS);
        // Old geometry must contribute only for subtree damage, never self-only.
        for rect in old.values_mut() {
            rect.origin.x -= 3.0;
        }
        let self_ids: Vec<_> = ids.iter().copied().step_by(2).collect();
        let mut dense = Vec::new();
        let mut path = Vec::new();
        RenderingPipeline::paint_dirty_rects_into(
            Space::WINDOW,
            &pipeline.element_tree,
            &old,
            &ids,
            &self_ids,
            &mut path,
            &mut dense,
        );
        let mut sparse = Vec::new();
        for id in &ids {
            let mut one = Vec::new();
            RenderingPipeline::paint_dirty_rects_into(
                Space::WINDOW,
                &pipeline.element_tree,
                &old,
                &[*id],
                &self_ids,
                &mut path,
                &mut one,
            );
            sparse.extend(one);
        }
        let normalize = |rects: Vec<Rect>| {
            let mut rects: Vec<_> = rects
                .into_iter()
                .filter(|r| !RenderingPipeline::paint_bounds_is_empty(*r))
                .map(|r| {
                    (
                        r.origin.x.to_bits(),
                        r.origin.y.to_bits(),
                        r.size.width.to_bits(),
                        r.size.height.to_bits(),
                    )
                })
                .collect();
            rects.sort_unstable();
            rects
        };
        assert_eq!(normalize(dense), normalize(sparse));
        pipeline.teardown();
    }

    #[test]
    fn dense_paint_changes_rebuild_cached_boundaries_and_match_a_fresh_frame() {
        use crate::color::Color;
        let colors: Vec<_> = (0..MAX_PARTIAL_PAINT_IDS + 8)
            .map(|_| State::new(Color::RED))
            .collect();
        let make_pipeline = || {
            let mut pipeline = RenderingPipeline::new();
            pipeline.set_root(
                Window::new(
                    "bulk paint",
                    crate::views::VStack::new(BulkPaintChildren(colors.clone())),
                )
                .decorated(false)
                .background_color(Color::rgb(20, 30, 40))
                .size(Size::new(80.0, 120.0))
                .create_element(),
            );
            pipeline.layout_initial();
            pipeline
        };
        let pixels = |pipeline: &mut RenderingPipeline| match pipeline.render_for_present().unwrap()
        {
            PresentedFrame::Cpu { buffer, .. } => buffer.data().to_vec(),
            _ => panic!("expected a rendered CPU frame"),
        };
        let mut updated = make_pipeline();
        let before = pixels(&mut updated);
        for color in &colors {
            color.set(Color::rgba(40, 180, 90, 128));
        }
        let after = pixels(&mut updated);
        assert!(after != before, "changed colors must reach cached pictures");
        assert_eq!(updated.paint_test_counters.dense_damage_updates, 1);

        let mut fresh = make_pipeline();
        assert!(
            after == pixels(&mut fresh),
            "bulk repaint must match a fresh render, including alpha"
        );
        updated.teardown();
        fresh.teardown();
    }

    #[test]
    fn turned_fractional_clip_repaint_matches_a_fresh_frame() {
        use crate::color::Color;
        fn check<V: View + Clone + 'static>(
            label: &str,
            make: impl Fn(Color) -> V + Clone + 'static,
        ) {
            let make_pipeline = |color: State<Color>| {
                let root = crate::views::rebuilt::Rebuilt::new(color, make.clone());
                let mut pipeline = RenderingPipeline::new();
                pipeline.set_root(
                    Window::new("probe", root)
                        .decorated(false)
                        .background_color(Color::WHITE)
                        .size(Size::new(200.0, 200.0))
                        .create_element(),
                );
                pipeline.layout_initial();
                pipeline
            };
            let pixels = |pipeline: &mut RenderingPipeline| {
                match pipeline.render_for_present().unwrap() {
                    PresentedFrame::Cpu { buffer, .. } => {
                        (buffer.logical_width() as usize, buffer.data().to_vec())
                    }
                    _ => panic!("expected a rendered CPU frame"),
                }
            };
            let color = State::new(Color::RED);
            let mut updated = make_pipeline(color.clone());
            let _ = pixels(&mut updated);
            color.set(Color::BLUE);
            let (width, after) = pixels(&mut updated);
            let mut fresh = make_pipeline(State::new(Color::BLUE));
            let (_, full) = pixels(&mut fresh);
            if after == full {
                eprintln!("{label}: match");
            } else {
                let mut diffs = Vec::new();
                for (i, (a, b)) in after.iter().zip(full.iter()).enumerate() {
                    if a != b {
                        let p = i / 4;
                        diffs.push((p % width, p / width, i % 4, *a, *b));
                    }
                }
                panic!(
                    "{label}: MISMATCH {} bytes, first: {:?}",
                    diffs.len(),
                    &diffs[..diffs.len().min(12)]
                );
            }
            updated.teardown();
            fresh.teardown();
        }

        fn check_move<V: View + Clone + 'static>(
            label: &str,
            scale: u32,
            make: impl Fn(f32) -> V + Clone + 'static,
            from: f32,
            to: f32,
        ) {
            let make_pipeline = |value: State<f32>| {
                let root = crate::views::rebuilt::Rebuilt::new(value, make.clone());
                let mut pipeline = RenderingPipeline::new();
                pipeline.set_root(
                    Window::new("probe", root)
                        .decorated(false)
                        .background_color(Color::WHITE)
                        .size(Size::new(200.0, 200.0))
                        .create_element(),
                );
                pipeline.set_scale_milli(scale);
                pipeline.layout_initial();
                pipeline
            };
            let pixels = |pipeline: &mut RenderingPipeline| {
                match pipeline.render_for_present().unwrap() {
                    PresentedFrame::Cpu { buffer, .. } => {
                        (buffer.logical_width() as usize, buffer.data().to_vec())
                    }
                    _ => panic!("expected a rendered CPU frame"),
                }
            };
            let value = State::new(from);
            let mut updated = make_pipeline(value.clone());
            let _ = pixels(&mut updated);
            value.set(to);
            let (width, after) = pixels(&mut updated);
            let mut fresh = make_pipeline(State::new(to));
            let (_, full) = pixels(&mut fresh);
            if after == full {
                eprintln!("{label}: match");
            } else {
                let mut diffs = Vec::new();
                for (i, (a, b)) in after.iter().zip(full.iter()).enumerate() {
                    if a != b {
                        let p = i / 4;
                        diffs.push((p % width, p / width, i % 4, *a, *b));
                    }
                }
                panic!(
                    "{label}: MISMATCH {} bytes, first: {:?}",
                    diffs.len(),
                    &diffs[..diffs.len().min(12)]
                );
            }
            updated.teardown();
            fresh.teardown();
        }

        use crate::shape::{Circle, RoundedRectangle};
        use crate::view::ViewExt;
        // Rotated rounded clip, fractional offset.
        check("rotated-rounded-fractional", |c: Color| {
            crate::views::Rectangle::new()
                .fill(c)
                .frame(100.0, 60.0)
                .clip_shape(RoundedRectangle::new(18.0))
                .rotation_effect(20.0)
                .offset(10.3, 7.7)
        });
        // Fractional clip only.
        check("fractional-rounded", |c: Color| {
            crate::views::Rectangle::new()
                .fill(c)
                .frame(100.0, 60.0)
                .clip_shape(RoundedRectangle::new(18.0))
                .offset(10.3, 7.7)
        });
        // Integer clip only.
        check("integer-rounded", |c: Color| {
            crate::views::Rectangle::new()
                .fill(c)
                .frame(100.0, 60.0)
                .clip_shape(RoundedRectangle::new(18.0))
                .offset(10.0, 8.0)
        });
        // Rotated integer.
        check("rotated-rounded-integer", |c: Color| {
            crate::views::Rectangle::new()
                .fill(c)
                .frame(100.0, 60.0)
                .clip_shape(RoundedRectangle::new(18.0))
                .rotation_effect(20.0)
                .offset(10.0, 8.0)
        });
        // Clip inside a rotated container, content bigger than the clip.
        check("rotated-container-clip", |c: Color| {
            crate::views::Rectangle::new()
                .fill(c)
                .frame(120.0, 80.0)
                .clip_shape(Circle)
                .frame(80.0, 50.0)
                .rotation_effect(-15.0)
                .offset(3.7, 9.2)
        });
        // Rotated smaller angles.
        for degrees in [5.0f32, 45.0, 90.0] {
            check("rotated-angle", move |c: Color| {
                crate::views::Rectangle::new()
                    .fill(c)
                    .frame(100.0, 60.0)
                    .clip_shape(RoundedRectangle::new(18.0))
                    .rotation_effect(degrees)
                    .offset(10.3, 7.7)
            });
        }
        // With a repaint boundary inside the rotation.
        check("rotated-repaint-boundary", |c: Color| {
            crate::views::Rectangle::new()
                .fill(c)
                .frame(100.0, 60.0)
                .clip_shape(RoundedRectangle::new(18.0))
                .repaint_boundary()
                .rotation_effect(20.0)
                .offset(10.3, 7.7)
        });
        // Alpha content (blending at the clip edge).
        check("rotated-rounded-alpha", |c: Color| {
            let c = Color::rgba(c.r, c.g, c.b, 128);
            crate::views::Rectangle::new()
                .fill(c)
                .frame(100.0, 60.0)
                .clip_shape(RoundedRectangle::new(18.0))
                .rotation_effect(20.0)
                .offset(10.3, 7.7)
        });
        // Movement at a fractional scale.
        for scale in [1250u32, 1500, 2000] {
            check_move(
                "move-subpixel-rotated",
                scale,
                |x: f32| {
                    crate::views::Rectangle::new()
                        .fill(Color::RED)
                        .frame(100.0, 60.0)
                        .clip_shape(RoundedRectangle::new(18.0))
                        .rotation_effect(20.0)
                        .offset(x, 7.7)
                },
                10.3,
                10.7,
            );
            check_move(
                "move-3px-rotated",
                scale,
                |x: f32| {
                    crate::views::Rectangle::new()
                        .fill(Color::RED)
                        .frame(100.0, 60.0)
                        .clip_shape(RoundedRectangle::new(18.0))
                        .rotation_effect(20.0)
                        .offset(x, 7.7)
                },
                10.3,
                13.3,
            );
            check_move(
                "rotate-rotated",
                scale,
                |x: f32| {
                    crate::views::Rectangle::new()
                        .fill(Color::RED)
                        .frame(100.0, 60.0)
                        .clip_shape(RoundedRectangle::new(18.0))
                        .rotation_effect(x)
                        .offset(10.3, 7.7)
                },
                20.0,
                23.0,
            );
            check_move(
                "move-subpixel-boundary",
                scale,
                |x: f32| {
                    crate::views::Rectangle::new()
                        .fill(Color::RED)
                        .frame(100.0, 60.0)
                        .clip_shape(RoundedRectangle::new(18.0))
                        .repaint_boundary()
                        .rotation_effect(20.0)
                        .offset(x, 7.7)
                },
                10.3,
                10.7,
            );
        }
    }

    fn build_paint_only_patch(view: &PaintOnlyComponentHarness) -> Box<dyn View> {
        Box::new(PaintOnlyPatch {
            color: view.color.get(),
        })
    }

    impl View for PaintOnlyComponentHarness {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(
                self.clone(),
                build_paint_only_patch,
            ))
        }

        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            alloc::vec![&self.color]
        }

        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    #[derive(Clone)]
    struct PaintOnlyPatch {
        color: crate::color::Color,
    }

    impl View for PaintOnlyPatch {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::RenderElement::new(
                self.clone(),
                PaintOnlyPatchRenderObject {
                    color: self.color,
                    size: Size::ZERO,
                },
            ))
        }

        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    struct PaintOnlyPatchRenderObject {
        color: crate::color::Color,
        size: Size,
    }

    impl crate::element::RenderObject for PaintOnlyPatchRenderObject {
        fn layout(&mut self, _constraints: LayoutConstraints) -> Size {
            self.size = Size::new(40.0, 40.0);
            self.size
        }

        fn size(&self) -> Size {
            self.size
        }

        fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
            ctx.fill_rect(Rect::new(origin, self.size), self.color);
        }

        fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
            let Some(patch) = new_view.as_any().downcast_ref::<PaintOnlyPatch>() else {
                return crate::element::UpdateResult::Replaced;
            };
            if self.color == patch.color {
                return crate::element::UpdateResult::NoChange;
            }
            self.color = patch.color;
            crate::element::UpdateResult::Updated
        }

        fn as_any(&self) -> &dyn core::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    }

    #[derive(Clone)]
    struct LauncherInputHarness {
        query: State<alloc::string::String>,
        focus_requested: State<bool>,
        selection_moves: State<usize>,
    }

    fn build_launcher_input(view: &LauncherInputHarness) -> Box<dyn View> {
        let query = view.query.clone();
        let focus_requested = view.focus_requested.clone();
        let empty_focus = focus_requested.clone();
        let selection_moves = view.selection_moves.clone();
        Box::new(
            TextField::new(view.query.clone())
                .autofocus(view.focus_requested.get())
                .blur_on_empty(true)
                .on_empty(move || empty_focus.set(false))
                .on_key(move |event| match event {
                    KeyEvent::Char { c } if !c.is_control() => {
                        focus_requested.set(true);
                        query.update(|value| value.push(c));
                        true
                    }
                    KeyEvent::Pressed {
                        keycode: KeyCode::Up,
                        ..
                    } => {
                        selection_moves.update(|moves| *moves += 1);
                        true
                    }
                    _ => false,
                }),
        )
    }

    impl View for LauncherInputHarness {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(
                self.clone(),
                build_launcher_input,
            ))
        }

        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            alloc::vec![&self.query, &self.focus_requested]
        }

        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    #[test]
    fn paint_only_reconciliation_does_not_damage_full_ancestor() {
        let color = State::new(crate::color::Color::rgb(220, 40, 40));
        let root = PaintOnlyComponentHarness {
            color: color.clone(),
        }
        .frame(800.0, 600.0)
        .create_element();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        color.set(crate::color::Color::rgb(40, 80, 220));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("paint-only state update should render a frame");
        let damage = damage.expect("paint-only state update should remain partial");

        assert!(!damage.is_empty());
        // The intrinsic 40x40 patch is centered inside its 800x600 frame.
        // Damage must follow that child-local placement, not cover the frame.
        assert!(damage.iter().all(|&(x, y, width, height)| {
            x >= 380
                && y >= 280
                && x.saturating_add(width) <= 420
                && y.saturating_add(height) <= 320
        }));
    }

    #[test]
    fn backdrop_material_reads_preceding_scene_and_bypasses_picture_cache() {
        use crate::color::Color;
        use crate::views::{GlassMaterial, Spacer, Surface, ZStack};
        let color = State::new(Color::rgb(220, 40, 40));
        let glass = Surface::section(Spacer::new().frame(40.0, 80.0))
            .material(GlassMaterial::new(9.0, Color::WHITE.with_opacity(0.5)))
            .corner_radius(10.0);
        let root = ZStack::new((
            PaintOnlyComponentHarness {
                color: color.clone(),
            },
            ScrollView::new(glass)
                .content_size(40.0, 80.0)
                .wheel_sensitivity(1.0)
                .frame(40.0, 40.0),
        ))
        .alignment(crate::Alignment::TopLeading)
        .frame(40.0, 40.0)
        .create_element();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(root);
        pipeline.layout_initial();
        let first = pipeline
            .render_with_damage()
            .expect("initial material frame")
            .0
            .get_pixel(20, 20)
            .unwrap();
        assert!(pipeline.scene_reads_backdrop);
        assert_eq!(pipeline.paint_test_counters.boundary_rebuilds, 0);

        color.set(Color::rgb(40, 80, 220));
        let (buffer, damage) = pipeline
            .render_with_damage()
            .expect("changed backdrop frame");
        let changed = buffer.get_pixel(20, 20).unwrap();
        assert!(
            damage.is_some(),
            "backdrop dependencies remain a bounded output update"
        );
        assert_ne!(
            first, changed,
            "glass must observe the sibling behind its boundary"
        );
        assert!((first >> 16 & 255) > (first & 255));
        assert!((changed & 255) > (changed >> 16 & 255));
        assert!(
            pipeline.render_with_damage().is_none(),
            "glass is not perpetual animation"
        );

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -20.0,
            x: 20.0,
            y: 20.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("material scroll frame");
        assert!(
            damage.is_some(),
            "composite-only scroll invalidates the affected backdrop reads"
        );

        pipeline.set_root(PaintOnlyComponentHarness { color }.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();
        assert!(
            !pipeline.scene_reads_backdrop,
            "ordinary cache routing returns when glass is removed"
        );
    }

    #[test]
    fn navigation_hover_damages_only_changed_sidebar_rows() {
        let root = NavigationView::new((
            NavigationLink::new("First", || Text::new("first page")),
            NavigationLink::new("Second", || Text::new("second page")),
        ))
        .sidebar_style(crate::views::NavigationSidebarStyle::Simple)
        .sidebar_width(150.0)
        .create_element();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 10.0 })));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("navigation hover should render a frame");
        let damage = damage.expect("navigation hover should remain partial");

        assert_eq!(damage, &[(0, 0, 150, 40)]);

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 50.0 })));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("moving hover between rows should render a frame");
        let damage = damage.expect("moving hover between rows should remain partial");

        assert_eq!(damage, &[(0, 0, 150, 80)]);

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 200.0, y: 50.0 }));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("leaving the sidebar should clear its hover");
        let damage = damage.expect("clearing sidebar hover should remain partial");

        assert_eq!(damage, &[(0, 40, 150, 40)]);
    }

    #[test]
    fn moving_between_children_does_not_exit_shared_hover_ancestor() {
        let entered = Rc::new(Cell::new(0u32));
        let exited = Rc::new(Cell::new(0u32));
        let entered_callback = entered.clone();
        let exited_callback = exited.clone();
        let target = crate::hstack! {
            Rectangle::new().frame(40.0, 40.0),
            Rectangle::new().frame(40.0, 40.0),
        }
        .spacing(0.0)
        .on_hover(move || entered_callback.set(entered_callback.get() + 1))
        .on_exit(move || exited_callback.set(exited_callback.get() + 1));

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(target.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 10.0 }));
        assert_eq!(entered.get(), 1);
        assert_eq!(exited.get(), 0);

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 50.0, y: 10.0 }));
        assert_eq!(entered.get(), 1);
        assert_eq!(exited.get(), 0);

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 900.0, y: 700.0 }));
        assert_eq!(entered.get(), 1);
        assert_eq!(exited.get(), 1);
    }

    #[test]
    fn framed_button_click_composes_with_modifier_for_mouse_and_touch() {
        use crate::event::{TouchChange, TouchFrame, TouchPhase};
        for own_action in [false, true] {
            for touch in [false, true] {
                let own = Rc::new(Cell::new(0));
                let modifier = Rc::new(Cell::new(0));
                let parent = Rc::new(Cell::new(0));
                let mut button = Button::new("Task");
                if own_action {
                    let count = own.clone();
                    button = button.on_click(move || count.set(count.get() + 1));
                }
                let count = modifier.clone();
                let outer = parent.clone();
                let view = button
                    .frame(100.0, 50.0)
                    .on_click(move || count.set(count.get() + 1))
                    .on_click(move || outer.set(outer.get() + 1));
                let mut pipeline = RenderingPipeline::new();
                pipeline.set_root(view.create_element());
                pipeline.layout_initial();
                pipeline.render_with_damage();
                for pressed in [true, false] {
                    let event = if touch {
                        Event::TouchFrame(TouchFrame {
                            seat_id: 0,
                            serial: if pressed { 1 } else { 2 },
                            time_ns: if pressed { 1 } else { 10_000_000 },
                            changes: alloc::vec![TouchChange {
                                seat_id: 0,
                                serial: if pressed { 1 } else { 2 },
                                time_ns: if pressed { 1 } else { 10_000_000 },
                                id: 1,
                                phase: if pressed {
                                    TouchPhase::Down
                                } else {
                                    TouchPhase::Up
                                },
                                x: 10.0,
                                y: 10.0,
                                pressure: None,
                                touch_major: None,
                            }],
                        })
                    } else {
                        Event::Mouse(if pressed {
                            MouseEvent::ButtonPressed {
                                button: MouseButton::Left,
                                x: 10.0,
                                y: 10.0,
                                click_count: 1,
                            }
                        } else {
                            MouseEvent::ButtonReleased {
                                button: MouseButton::Left,
                                x: 10.0,
                                y: 10.0,
                                click_count: 1,
                            }
                        })
                    };
                    pipeline.handle_event(&event);
                }
                assert_eq!(own.get(), usize::from(own_action), "touch={touch}");
                assert_eq!(modifier.get(), usize::from(!own_action), "touch={touch}");
                assert_eq!(parent.get(), 0, "handled clicks must stop bubbling");
            }
        }
    }

    #[test]
    fn modifier_button_release_outside_capture_cancels_click() {
        let count = Rc::new(Cell::new(0));
        let captured = count.clone();
        let view = Button::new("Task")
            .frame(100.0, 50.0)
            .on_click(move || captured.set(captured.get() + 1));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(view.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();
        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        }));
        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: 200.0,
            y: 200.0,
            click_count: 1,
        }));
        assert_eq!(count.get(), 0);
    }

    #[test]
    fn non_button_click_modifier_still_activates_once() {
        let count = Rc::new(Cell::new(0));
        let captured = count.clone();
        let view = crate::views::Rectangle::new()
            .frame(100.0, 50.0)
            .on_click(move || captured.set(captured.get() + 1));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(view.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();
        for event in [
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 10.0,
                y: 10.0,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 10.0,
                y: 10.0,
                click_count: 1,
            },
        ] {
            pipeline.handle_event(&Event::Mouse(event));
        }
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn button_release_outside_capture_cancels_click() {
        let clicked = State::new(false);
        let clicked_callback = clicked.clone();
        let button = Button::new("Task")
            .on_click(move || clicked_callback.set(true))
            .frame(100.0, 50.0);

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(button.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 10.0 }));
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 10.0,
                y: 10.0,
                click_count: 1,
            }))
        );
        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 200.0, y: 200.0 }));
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 200.0,
                y: 200.0,
                click_count: 1,
            }))
        );

        assert!(!clicked.get());
    }

    #[test]
    fn touch_terminal_events_clear_hover_and_only_release_activates() {
        let click_count = Rc::new(Cell::new(0));
        let click_count_for_button = click_count.clone();
        let hover_enter_count = Rc::new(Cell::new(0));
        let hover_enter_for_button = hover_enter_count.clone();
        let hover_exit_count = Rc::new(Cell::new(0));
        let hover_exit_for_button = hover_exit_count.clone();
        let button = Button::new("Task")
            .on_click(move || click_count_for_button.set(click_count_for_button.get() + 1))
            .on_hover(move || hover_enter_for_button.set(hover_enter_for_button.get() + 1))
            .on_exit(move || hover_exit_for_button.set(hover_exit_for_button.get() + 1));

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(button.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 10.0 }));
        assert_eq!(hover_enter_count.get(), 1);
        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        }));
        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonCancelled {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
        }));
        assert_eq!(click_count.get(), 0);
        pipeline.handle_event(&Event::Mouse(MouseEvent::Exited { x: 10.0, y: 10.0 }));
        assert_eq!(hover_exit_count.get(), 1);

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 10.0 }));
        assert_eq!(hover_enter_count.get(), 2);
        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        }));
        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        }));
        assert_eq!(click_count.get(), 1);
        pipeline.handle_event(&Event::Mouse(MouseEvent::Exited { x: 10.0, y: 10.0 }));
        assert_eq!(hover_exit_count.get(), 2);
    }

    #[test]
    fn cancelled_pointer_does_not_select_navigation_or_call_its_callback() {
        let callback_count = Rc::new(Cell::new(0));
        let callback_count_for_link = callback_count.clone();
        let navigation = NavigationView::new((
            NavigationLink::new("First", || Text::new("first page")),
            NavigationLink::new("Second", || Text::new("second page")).on_select(move || {
                callback_count_for_link.set(callback_count_for_link.get() + 1);
            }),
        ))
        .sidebar_width(150.0);
        let selected_index = navigation.selected_index_state().clone();

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(navigation.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 10.0,
            y: 50.0,
            click_count: 1,
        }));
        assert!(
            !pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 10.0,
                y: 50.0,
            }))
        );
        assert_eq!(selected_index.get(), 0);
        assert_eq!(callback_count.get(), 0);
    }

    #[test]
    fn cancelled_pointer_does_not_open_or_change_select() {
        let selected_index = State::new(0);
        let change_count = Rc::new(Cell::new(0));
        let change_count_for_select = change_count.clone();
        let select = Select::new(
            alloc::vec![String::from("First"), String::from("Second")],
            selected_index.clone(),
        )
        .on_change(move |_| change_count_for_select.set(change_count_for_select.get() + 1));

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(select.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        }));
        assert!(
            !pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x: 10.0,
                y: 10.0,
            }))
        );
        assert_eq!(selected_index.get(), 0);
        assert_eq!(change_count.get(), 0);
    }

    #[test]
    fn taskbar_menu_item_clears_hover_and_press_when_pointer_leaves() {
        let clicked = Rc::new(Cell::new(false));
        let clicked_callback = clicked.clone();
        let item = MenuItem::new("Terminal").on_click(move || clicked_callback.set(true));

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(item.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 10.0, y: 10.0 }));
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 10.0,
                y: 10.0,
                click_count: 1,
            }))
        );
        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 900.0, y: 700.0 }));
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 900.0,
                y: 700.0,
                click_count: 1,
            }))
        );

        assert!(!clicked.get());
        let render_object = pipeline
            .element_tree
            .root()
            .and_then(|root| root.render_object())
            .and_then(|render_object| {
                render_object
                    .as_any()
                    .downcast_ref::<crate::views::menu::MenuItemRenderObject>()
            })
            .expect("taskbar item should retain its menu-item render object");
        assert!(!render_object.is_hovered());
        assert!(!render_object.is_pressed());
    }

    /// Phase 1 warm-scroll allocation baseline measured on this machine.
    /// This is the Phase 2 max budget and Phase 7's target is zero.
    const PHASE_1_WARM_SCROLL_ALLOCS: usize = 22;
    /// Phase 2 retained-scratch warm-scroll allocation baseline measured on this machine.
    const PHASE_2_WARM_SCROLL_ALLOCS: usize = 21;
    /// Phase 3 shadow LayerStore warm-scroll allocation baseline measured on this machine.
    const PHASE_3_WARM_SCROLL_ALLOCS: usize = 21;
    /// Phase 4 nested retained-boundary warm-scroll allocation baseline measured on this machine.
    const PHASE_4_WARM_SCROLL_ALLOCS: usize = 21;
    /// Phase 5 nearest-invalidation warm-scroll allocation baseline measured on this machine.
    const PHASE_5_WARM_SCROLL_ALLOCS: usize = 13;
    /// Phase 6a cascade-fix warm-scroll allocation baseline measured on this machine.
    const PHASE_6A_WARM_SCROLL_ALLOCS: usize = 13;
    /// Phase 6b retained-composite fast-path warm-scroll allocation baseline.
    const PHASE_6B_WARM_SCROLL_ALLOCS: usize = 0;
    /// Phase 7 retained-scrollbar visible warm-scroll allocation baseline.
    const PHASE_7_WARM_SCROLL_ALLOCS: usize = 0;

    fn warm_scroll_event() -> Event {
        Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })
    }

    fn build_warm_scroll_pipeline() -> RenderingPipeline {
        build_warm_scroll_pipeline_with_visibility(ScrollbarVisibility::Never)
    }

    fn build_warm_scroll_pipeline_with_visibility(
        visibility: ScrollbarVisibility,
    ) -> RenderingPipeline {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(220, 40, 40))
                .frame(100.0, 2_000.0),
        )
        .content_size(100.0, 2_000.0)
        .wheel_sensitivity(1.0)
        .scrollbar_visibility(visibility)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        for _ in 0..4 {
            drive_warm_scroll_frame(&mut pipeline);
        }

        pipeline
    }

    fn drive_warm_scroll_frame(pipeline: &mut RenderingPipeline) {
        assert!(pipeline.handle_event(&warm_scroll_event()));
        pipeline
            .render_with_damage()
            .expect("warm scroll frame should render");
    }

    #[test]
    fn transparent_window_scroll_recomposes_the_window_background() {
        let scroll = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(220, 40, 40))
                .frame(100.0, 2_000.0),
        )
        .content_size(100.0, 2_000.0)
        .wheel_sensitivity(1.0)
        .scrollbar_visibility(ScrollbarVisibility::Never)
        .frame(100.0, 100.0);
        let window = Window::new("Transparent scroll", scroll).size(Size::new(120.0, 160.0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 10.0,
            y: 40.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let (buffer, damage) = pipeline
            .render_with_damage()
            .expect("transparent scroll frame should render");

        assert!(
            damage.is_some(),
            "transparent damage can retain the unchanged exterior"
        );
        assert_eq!(
            buffer.get_pixel(10, 40),
            Some(crate::color::Color::rgb(220, 40, 40).to_bgra())
        );
        assert_eq!(
            buffer.get_pixel(0, 0),
            Some(crate::color::Color::TRANSPARENT.to_bgra())
        );
    }

    #[test]
    fn transparent_window_warm_scroll_preserves_unpainted_background() {
        let background = crate::color::Color::rgb(38, 48, 64);
        let scroll = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::TRANSPARENT)
                .frame(100.0, 600.0),
        )
        .content_size(100.0, 600.0)
        .wheel_sensitivity(1.0)
        .scrollbar_visibility(ScrollbarVisibility::Never)
        .frame(100.0, 100.0);
        let window = Window::new("Transparent scroll gap", scroll)
            .background_color(background)
            .shadow(true)
            .size(Size::new(120.0, 160.0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        pipeline
            .render_with_damage()
            .expect("initial transparent window frame should render");
        pipeline.reset_paint_test_counters();

        for _ in 0..4 {
            assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
                delta_x: 0.0,
                delta_y: -40.0,
                x: 60.0,
                y: 80.0,
                phase: WheelPhase::Moved,
                source: ScrollSource::Wheel,
            })));
            let (buffer, damage) = pipeline
                .render_with_damage()
                .expect("warm transparent scroll frame should render");
            assert!(damage_contains_rect(
                damage,
                Rect::from_xywh(60.0, 80.0, 1.0, 1.0)
            ));
            assert_eq!(buffer.get_pixel(60, 80), Some(background.to_bgra()));
        }
        assert!(pipeline.paint_test_counters().retained_composites > 0);
    }

    #[test]
    fn warm_scroll_preserves_background_painted_behind_scroll_view() {
        let background = crate::color::Color::rgba_f32(0.30, 0.34, 0.41, 0.78);
        let scroll = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::TRANSPARENT)
                .frame(100.0, 600.0),
        )
        .content_size(100.0, 600.0)
        .wheel_sensitivity(1.0)
        .scrollbar_visibility(ScrollbarVisibility::Never)
        .frame(100.0, 100.0)
        .background(background);
        let window = Window::new("Painted ancestor behind scroll", scroll)
            .background_color(crate::color::Color::TRANSPARENT)
            .opaque(false)
            .shadow(false)
            .size(Size::new(120.0, 160.0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        let (initial, _) = pipeline
            .render_with_damage()
            .expect("initial background frame should render");
        let initial_pixel = initial.get_pixel(60, 80);
        assert_ne!(
            initial_pixel,
            Some(crate::color::Color::TRANSPARENT.to_bgra())
        );

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 60.0,
            y: 80.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let (during_scroll, _) = pipeline
            .render_with_damage()
            .expect("moving scroll frame should render");
        assert_eq!(during_scroll.get_pixel(60, 80), initial_pixel);
        assert!(pipeline.paint_test_counters().retained_composites > 0);
    }

    #[test]
    fn shadowed_window_reuses_backdrop_for_descendant_paint() {
        let color = State::new(crate::color::Color::rgb(220, 40, 40));
        let content = PaintOnlyComponentHarness {
            color: color.clone(),
        }
        .frame(160.0, 100.0);
        let window = Window::new("Video-like paint", content)
            .shadow(true)
            .size(Size::new(180.0, 140.0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        pipeline
            .render_with_damage()
            .expect("initial shadowed frame should render");

        assert_eq!(pipeline.paint_test_counters().window_backdrop_rebuilds, 1);
        let initial_backdrop = pipeline
            .window_backdrop_cache
            .as_ref()
            .expect("shadowed window should retain its backdrop")
            .buffer
            .clone();
        let shadow_alpha_at = |x, y| {
            crate::color::Color::from_bgra(
                initial_backdrop
                    .get_pixel(x, y)
                    .expect("shadow sample should be inside the cached surface"),
            )
            .a
        };
        let top_alpha = shadow_alpha_at(101, 4);
        let left_alpha = shadow_alpha_at(5, 76);
        let right_alpha = shadow_alpha_at(196, 76);
        let bottom_alpha = shadow_alpha_at(101, 156);
        assert!(top_alpha > 0.0);
        assert!(left_alpha > 0.0);
        assert!(right_alpha > 0.0);
        // The sampled points sit different distances from their shadows'
        // edges, so only presence and a partial strength are pinned here;
        // the falloff itself is covered by the renderer tests.
        assert!(bottom_alpha > 0.0);
        assert!(bottom_alpha < 1.0);

        pipeline.reset_paint_test_counters();
        color.set(crate::color::Color::rgb(40, 80, 220));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("descendant paint should render");
        let damage = damage
            .expect("retained window backdrop should preserve partial damage")
            .to_vec();

        assert_eq!(pipeline.paint_test_counters().window_backdrop_rebuilds, 0);
        assert!(damage.iter().all(|&(x, y, width, height)| {
            x >= 11 && y >= 6 && x.saturating_add(width) <= 191 && y.saturating_add(height) <= 146
        }));
        let retained_backdrop = &pipeline
            .window_backdrop_cache
            .as_ref()
            .expect("descendant paint should preserve the backdrop")
            .buffer;
        assert!(Arc::ptr_eq(&initial_backdrop, retained_backdrop));
    }

    #[test]
    fn flat_window_does_not_allocate_a_shadow_backdrop() {
        let window = Window::new("Flat", Text::new("Content"))
            .shadow(false)
            .size(Size::new(180.0, 140.0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        pipeline
            .render_with_damage()
            .expect("flat window should render");

        assert!(pipeline.window_backdrop_cache.is_none());
        assert_eq!(pipeline.paint_test_counters().window_backdrop_rebuilds, 0);
    }

    fn first_any_scrollbar_primitive_rect(pipeline: &RenderingPipeline) -> Option<Rect> {
        fn in_container(pipeline: &RenderingPipeline, container_id: LayerId) -> Option<Rect> {
            let container = pipeline.layer_store.container(container_id)?;
            for child in &container.children {
                match *child {
                    LayerChild::Primitive(primitive) => {
                        let LayerPrimitiveKind::RoundedRect { rect, .. } = primitive.kind;
                        return Some(rect);
                    }
                    LayerChild::Boundary { id, .. } => {
                        if let Some(rect) = in_container(pipeline, id) {
                            return Some(rect);
                        }
                    }
                    LayerChild::Chunk { .. } => {}
                }
            }
            None
        }
        in_container(pipeline, LayerId::Root)
    }

    fn damage_contains_rect(damage: Option<&[DamageRect]>, rect: Rect) -> bool {
        let Some(damage) = damage else {
            return true;
        };
        let target = RenderingPipeline::rect_to_damage(rect, 1000, 800, 600);
        damage.iter().any(|damage| {
            damage.0 <= target.0
                && damage.1 <= target.1
                && damage.0.saturating_add(damage.2) >= target.0.saturating_add(target.2)
                && damage.1.saturating_add(damage.3) >= target.1.saturating_add(target.3)
        })
    }

    #[test]
    fn warm_scroll_allocation_baseline_is_measured() {
        let mut pipeline = build_warm_scroll_pipeline();

        let snapshot = measure_allocations(|| {
            drive_warm_scroll_frame(&mut pipeline);
        });

        println!(
            "PHASE_6B_WARM_SCROLL_ALLOCS={} PHASE_6A_WARM_SCROLL_ALLOCS={} PHASE_5_WARM_SCROLL_ALLOCS={} PHASE_4_WARM_SCROLL_ALLOCS={} PHASE_3_WARM_SCROLL_ALLOCS={} PHASE_2_WARM_SCROLL_ALLOCS={} PHASE_1_WARM_SCROLL_ALLOCS={} allocated_bytes={} deallocations={}",
            snapshot.allocations,
            PHASE_6A_WARM_SCROLL_ALLOCS,
            PHASE_5_WARM_SCROLL_ALLOCS,
            PHASE_4_WARM_SCROLL_ALLOCS,
            PHASE_3_WARM_SCROLL_ALLOCS,
            PHASE_2_WARM_SCROLL_ALLOCS,
            PHASE_1_WARM_SCROLL_ALLOCS,
            snapshot.allocated_bytes,
            snapshot.deallocations
        );
        assert!(snapshot.allocations <= PHASE_1_WARM_SCROLL_ALLOCS);
        assert!(snapshot.allocations <= PHASE_2_WARM_SCROLL_ALLOCS);
        assert!(snapshot.allocations <= PHASE_3_WARM_SCROLL_ALLOCS);
        assert!(snapshot.allocations <= PHASE_4_WARM_SCROLL_ALLOCS);
        assert!(snapshot.allocations <= PHASE_5_WARM_SCROLL_ALLOCS);
        assert!(snapshot.allocations <= PHASE_6A_WARM_SCROLL_ALLOCS);
        assert_eq!(snapshot.allocations, PHASE_6B_WARM_SCROLL_ALLOCS);
        assert_eq!(snapshot.deallocations, 0);
        assert_eq!(snapshot.allocated_bytes, 0);
    }

    #[test]
    fn warm_scroll_without_dynamic_overlay_allocates_zero_after_warmup() {
        let mut pipeline = build_warm_scroll_pipeline();

        let snapshot = measure_allocations(|| {
            drive_warm_scroll_frame(&mut pipeline);
        });

        assert_eq!(snapshot.allocations, PHASE_6B_WARM_SCROLL_ALLOCS);
        assert_eq!(snapshot.deallocations, 0);
        assert_eq!(snapshot.allocated_bytes, 0);
    }

    #[test]
    fn default_scroll_view_warm_scroll_allocates_zero_after_warmup() {
        let mut pipeline =
            build_warm_scroll_pipeline_with_visibility(ScrollbarVisibility::Automatic);

        let snapshot = measure_allocations(|| {
            drive_warm_scroll_frame(&mut pipeline);
        });

        assert_eq!(snapshot.allocations, PHASE_7_WARM_SCROLL_ALLOCS);
        assert_eq!(snapshot.deallocations, 0);
        assert_eq!(snapshot.allocated_bytes, 0);
    }

    #[test]
    fn warm_scroll_path_counter_baseline_is_measured() {
        let mut pipeline = build_warm_scroll_pipeline();
        pipeline.reset_paint_test_counters();

        drive_warm_scroll_frame(&mut pipeline);

        let counters = pipeline.paint_test_counters();
        assert_eq!(counters.paint_context_news, 0);
        assert_eq!(counters.walk_and_paint_calls, 0);
        assert_eq!(counters.boundary_rebuilds, 0);
        assert_eq!(counters.retained_composites, 1);
        assert_eq!(counters.retained_sync_visits, 0);
        assert_eq!(counters.localized_retained_syncs, 1);
        assert_eq!(counters.retained_sync_fallbacks, 0);
    }

    #[test]
    fn default_scroll_view_warm_scroll_skips_paint_context_and_walk() {
        let mut pipeline =
            build_warm_scroll_pipeline_with_visibility(ScrollbarVisibility::Automatic);
        pipeline.reset_paint_test_counters();

        drive_warm_scroll_frame(&mut pipeline);

        let counters = pipeline.paint_test_counters();
        assert_eq!(counters.paint_context_news, 0);
        assert_eq!(counters.walk_and_paint_calls, 0);
        assert_eq!(counters.boundary_rebuilds, 0);
        assert_eq!(counters.retained_composites, 1);
        assert_eq!(counters.retained_sync_visits, 0);
        assert_eq!(counters.localized_retained_syncs, 1);
        assert_eq!(counters.retained_sync_fallbacks, 0);
        assert_eq!(counters.retained_primitive_slot_syncs, 1);
        assert_eq!(counters.retained_primitive_scan_syncs, 0);
    }

    #[test]
    fn scrollbar_overlay_retained_composite_updates_position_on_scroll() {
        let mut pipeline = build_warm_scroll_pipeline_with_visibility(ScrollbarVisibility::Always);
        let before = first_any_scrollbar_primitive_rect(&pipeline)
            .expect("always-visible scrollbar should be retained");
        pipeline.reset_paint_test_counters();

        drive_warm_scroll_frame(&mut pipeline);

        let after = first_any_scrollbar_primitive_rect(&pipeline)
            .expect("scrollbar primitive should remain retained");
        assert!(after.origin.y > before.origin.y);
        let counters = pipeline.paint_test_counters();
        assert_eq!(counters.paint_context_news, 0);
        assert_eq!(counters.walk_and_paint_calls, 0);
        assert_eq!(counters.boundary_rebuilds, 0);
        assert_eq!(counters.retained_composites, 1);
        assert_eq!(counters.retained_sync_visits, 0);
        assert_eq!(counters.localized_retained_syncs, 1);
        assert_eq!(counters.retained_sync_fallbacks, 0);
        assert_eq!(counters.retained_primitive_slot_syncs, 1);
        assert_eq!(counters.retained_primitive_scan_syncs, 0);
    }

    #[test]
    fn scrollbar_overlay_damage_includes_old_and_new_thumb() {
        let mut pipeline = build_warm_scroll_pipeline_with_visibility(ScrollbarVisibility::Always);
        let old_thumb = first_any_scrollbar_primitive_rect(&pipeline)
            .expect("always-visible scrollbar should be retained");

        assert!(pipeline.handle_event(&warm_scroll_event()));
        let (_, damage) = pipeline
            .render_with_damage()
            .expect("scroll frame should render with damage");
        let damage = damage.map(|damage| damage.to_vec());
        let new_thumb = first_any_scrollbar_primitive_rect(&pipeline)
            .expect("scrollbar primitive should update");

        assert!(damage_contains_rect(damage.as_deref(), old_thumb));
        assert!(damage_contains_rect(damage.as_deref(), new_thumb));
    }

    #[test]
    fn overlay_chunk_order_is_after_child_layers() {
        let pipeline = build_warm_scroll_pipeline_with_visibility(ScrollbarVisibility::Always);
        let root = pipeline.layer_store.root();
        let boundary_index = root
            .children
            .iter()
            .position(|child| matches!(child, LayerChild::Boundary { .. }))
            .expect("root should contain retained child content");
        let primitive_index = root
            .children
            .iter()
            .position(|child| matches!(child, LayerChild::Primitive(_)))
            .expect("root should contain retained scrollbar overlay");

        assert!(primitive_index > boundary_index);
    }

    #[test]
    fn real_app_like_nested_default_and_always_scroll_stays_retained() {
        let inner = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(80, 140, 220))
                .frame(520.0, 360.0),
        )
        .both_axes()
        .content_size(520.0, 360.0)
        .scrollbar_visibility(ScrollbarVisibility::Always)
        .frame(320.0, 160.0);
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(inner)
            .vertical()
            .content_size(320.0, 520.0)
            .frame(320.0, 180.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();
        for _ in 0..4 {
            drive_warm_scroll_frame(&mut pipeline);
        }
        pipeline.reset_paint_test_counters();

        drive_warm_scroll_frame(&mut pipeline);

        let counters = pipeline.paint_test_counters();
        assert_eq!(counters.paint_context_news, 0);
        assert_eq!(counters.walk_and_paint_calls, 0);
        assert_eq!(counters.boundary_rebuilds, 0);
        assert_eq!(counters.retained_composites, 1);
        assert_eq!(counters.retained_sync_visits, 0);
        assert_eq!(counters.localized_retained_syncs, 1);
        assert_eq!(counters.retained_sync_fallbacks, 0);
    }

    #[test]
    fn nested_scroll_content_stays_clipped_when_outer_scrolls() {
        let red = crate::color::Color::rgb(255, 0, 0);
        let inner = ScrollView::new(Rectangle::new().fill(red).frame(200.0, 240.0))
            .content_size(200.0, 240.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
            .frame(200.0, 80.0);
        let content = crate::vstack! {
            inner,
            crate::views::Spacer::new().frame(200.0, 220.0),
            PaintExtensionProbe.frame(1.0, 1.0),
        }
        .spacing(0.0);
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(content)
            .content_size(200.0, 300.0)
            .wheel_sensitivity(1.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
            .frame(200.0, 150.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();

        let initial_outside = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(100, 90))
            .expect("initial pixel outside the inner viewport should exist");
        assert_ne!(initial_outside, red.to_bgra());

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 100.0,
            y: 120.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let after_outer_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(100, 50))
            .expect("pixel below the moved inner viewport should exist");
        assert_ne!(after_outer_scroll, red.to_bgra());
    }

    #[test]
    fn retained_composite_sync_does_not_walk_cached_scroll_content() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(LazyVStack::new(1_000, 20.0, |index| {
            Text::new(format!("Item {index}"))
        }))
        .wheel_sensitivity(1.0)
        .scrollbar_visibility(ScrollbarVisibility::Always)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();
        for _ in 0..4 {
            drive_warm_scroll_frame(&mut pipeline);
        }
        pipeline.reset_paint_test_counters();

        // Stay within the already materialized row range. Crossing a virtual
        // row boundary must repaint new content, rather than move old pixels.
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -1.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        }));
        pipeline
            .render_with_damage()
            .expect("cached scroll must render");

        let counters = pipeline.paint_test_counters();
        assert_eq!(counters.paint_context_news, 0);
        assert_eq!(counters.walk_and_paint_calls, 0);
        assert_eq!(counters.boundary_rebuilds, 0);
        assert_eq!(counters.retained_composites, 1);
        assert_eq!(counters.retained_sync_visits, 0);
        assert_eq!(counters.localized_retained_syncs, 1);
        assert_eq!(counters.retained_sync_fallbacks, 0);
    }

    #[test]
    fn navigation_page_switch_then_scroll_visibly_updates_without_hover_damage() {
        let even_color = crate::color::Color::rgb(20, 180, 80);
        let odd_color = crate::color::Color::rgb(40, 80, 220);
        let page = move || {
            ScrollView::new(LazyVStack::new(30, 30.0, move |index| {
                let color = if index % 2 == 0 {
                    even_color
                } else {
                    odd_color
                };
                Rectangle::new().fill(color).frame(600.0, 30.0)
            }))
            .content_size(600.0, 900.0)
            .wheel_sensitivity(1.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
        };
        let mut pipeline = RenderingPipeline::new();
        let root = NavigationView::new((
            NavigationLink::new("First", || Text::new("first page")),
            NavigationLink::new("Second", page),
        ))
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 32.0,
                y: 72.0,
                click_count: 1,
            }))
        );
        let before_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(220, 10))
            .expect("content pixel should be available after switch");
        assert_eq!(before_scroll, even_color.to_bgra());
        pipeline.reset_paint_test_counters();

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 220.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let after_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(220, 10))
            .expect("content pixel should be available after scroll");
        assert_eq!(after_scroll, odd_color.to_bgra());
        assert_ne!(before_scroll, after_scroll);
    }

    #[test]
    fn window_component_replacement_relayouts_new_grid_content() {
        let show_grid = State::new(false);
        let page_state = show_grid.clone();
        let colors = [
            crate::color::Color::rgb(220, 40, 40),
            crate::color::Color::rgb(40, 180, 80),
            crate::color::Color::rgb(40, 80, 220),
            crate::color::Color::rgb(220, 180, 40),
            crate::color::Color::rgb(180, 40, 220),
            crate::color::Color::rgb(220, 100, 40),
            crate::color::Color::rgb(40, 180, 180),
            crate::color::Color::rgb(100, 40, 220),
            crate::color::Color::rgb(180, 180, 40),
            crate::color::Color::rgb(40, 120, 180),
        ];
        let window = Window::new(
            "Files",
            NavigationView::new((NavigationLink::new("Files", move || {
                if page_state.get() {
                    let items = State::new((0usize..10).collect());
                    let selected = State::new(None);
                    Either::B(
                        GridView::new(items, selected, 5, 120.0, move |index, _, _| {
                            Rectangle::new()
                                .fill(colors[index])
                                .frame(f32::INFINITY, 100.0)
                        })
                        .spacing(10.0),
                    )
                } else {
                    Either::A(Text::new("Loading"))
                }
            }),))
            .sidebar_width(170.0),
        )
        .size(Size::new(960.0, 640.0));

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        show_grid.set(true);
        let root = pipeline
            .element_tree_mut()
            .root_mut()
            .expect("window root should exist");
        root.update(&window);

        let buffer = pipeline
            .render_with_damage()
            .map(|(buffer, _)| buffer)
            .expect("replacement grid should render");
        for (index, color) in colors.into_iter().enumerate() {
            let row = (index / 5) as u32;
            let column = (index % 5) as u32;
            let left = 170 + column * 160;
            let right = left + 150;
            let top = 32 + row * 120;
            let bottom = top + 100;
            assert!(
                (left..right.min(buffer.width())).any(|x| {
                    (top..bottom.min(buffer.height()))
                        .any(|y| buffer.get_pixel(x, y) == Some(color.to_bgra()))
                }),
                "replacement grid item {index} should be painted in row {row}, column {column}"
            );
        }
    }

    #[test]
    fn navigation_factory_like_page_switch_refreshes_retained_state_before_scroll() {
        let top_color = crate::color::Color::rgb(210, 40, 40);
        let inner_color = crate::color::Color::rgb(40, 80, 220);
        let page = move || {
            let inner_scroll = ScrollView::new(LazyVStack::new(30, 30.0, move |_| {
                Rectangle::new().fill(inner_color).frame(520.0, 30.0)
            }))
            .both_axes()
            .content_size(520.0, 900.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
            .frame(320.0, 160.0);
            let content = crate::vstack! {
                Rectangle::new().fill(top_color).frame(600.0, 30.0),
                inner_scroll,
                Rectangle::new().fill(top_color).frame(600.0, 30.0),
                Rectangle::new().fill(top_color).frame(600.0, 700.0),
            }
            .spacing(0.0);
            ScrollView::new(content)
                .vertical()
                .content_size(600.0, 920.0)
                .wheel_sensitivity(1.0)
        };
        let mut pipeline = RenderingPipeline::new();
        let root = NavigationView::new((
            NavigationLink::new("First", || Text::new("first page")),
            NavigationLink::new("Factory", page),
        ))
        // This regression exercises the CPU picture-cache route; backdrop
        // chrome deliberately uses a different retained-command route.
        .chrome_style(crate::views::ChromeStyle::Simple)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 10.0,
                y: 45.0,
                click_count: 1,
            }))
        );
        pipeline.reset_paint_test_counters();
        let before_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(220, 10))
            .expect("content pixel should be available after switch");
        let switch_counters = pipeline.paint_test_counters();
        assert!(switch_counters.paint_context_news > 0);
        assert_eq!(switch_counters.retained_composites, 0);
        assert_eq!(before_scroll, top_color.to_bgra());
        pipeline.reset_paint_test_counters();

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 220.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let after_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(220, 10))
            .expect("content pixel should be available after scroll");
        assert_ne!(before_scroll, after_scroll);
        let scroll_counters = pipeline.paint_test_counters();
        assert_eq!(scroll_counters.paint_context_news, 0);
        assert_eq!(scroll_counters.walk_and_paint_calls, 0);
        assert_eq!(scroll_counters.boundary_rebuilds, 0);
        assert_eq!(scroll_counters.retained_composites, 1);
    }

    #[test]
    fn navigation_widget_factory_like_invalid_retained_graph_repaints_on_scroll() {
        let top_color = crate::color::Color::rgb(210, 40, 40);
        let next_color = crate::color::Color::rgb(40, 80, 220);
        let inner_color = crate::color::Color::rgb(80, 160, 90);
        let overview = move || {
            let inner_scroll = ScrollView::new(
                crate::vstack! {
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                }
                .spacing(8.0)
                .padding(12.0),
            )
            .both_axes()
            .content_size(520.0, 360.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
            .frame(320.0, 160.0);
            let content = crate::vstack! {
                Rectangle::new().fill(top_color).frame(600.0, 30.0),
                inner_scroll,
                Rectangle::new().fill(next_color).frame(600.0, 30.0),
                Rectangle::new().fill(next_color).frame(600.0, 700.0),
            }
            .spacing(16.0)
            .padding(24.0);
            ScrollView::new(content).vertical().content_size(0.0, 760.0)
        };
        let controls = || {
            ScrollView::new(
                crate::vstack! {
                    Text::new("Controls").font_size(24.0),
                    Rectangle::new().fill(crate::color::Color::rgb(230, 230, 230)).frame(600.0, 320.0),
                }
                .spacing(16.0)
                .padding(24.0),
            )
            .vertical()
            .content_size(0.0, 360.0)
        };
        let inputs = || {
            ScrollView::new(
                crate::vstack! {
                    Text::new("Inputs").font_size(24.0),
                    Rectangle::new().fill(crate::color::Color::rgb(230, 230, 230)).frame(600.0, 520.0),
                }
                .spacing(16.0)
                .padding(24.0),
            )
            .vertical()
            .content_size(0.0, 560.0)
        };
        let display = move || {
            let both_scroll = ScrollView::new(
                crate::vstack! {
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                    Rectangle::new().fill(inner_color).frame(520.0, 30.0),
                }
                .spacing(8.0)
                .padding(12.0),
            )
            .both_axes()
            .content_size(520.0, 360.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
            .frame(320.0, 160.0);
            let x_scroll = ScrollView::new(
                crate::hstack! {
                    Rectangle::new().fill(inner_color).frame(120.0, 40.0),
                    Rectangle::new().fill(inner_color).frame(120.0, 40.0),
                    Rectangle::new().fill(inner_color).frame(120.0, 40.0),
                    Rectangle::new().fill(inner_color).frame(120.0, 40.0),
                }
                .spacing(8.0)
                .padding(8.0),
            )
            .horizontal()
            .content_size(560.0, 64.0)
            .frame(240.0, 64.0);
            let y_scroll = ScrollView::new(
                crate::vstack! {
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                    Rectangle::new().fill(inner_color).frame(160.0, 24.0),
                }
                .spacing(8.0)
                .padding(8.0),
            )
            .vertical()
            .content_size(160.0, 240.0)
            .scrollbar_visibility(ScrollbarVisibility::Always)
            .frame(160.0, 96.0);
            let content = crate::vstack! {
                Rectangle::new().fill(top_color).frame(600.0, 30.0),
                both_scroll,
                x_scroll,
                y_scroll,
                Rectangle::new().fill(next_color).frame(600.0, 700.0),
            }
            .spacing(16.0)
            .padding(24.0);
            ScrollView::new(content).vertical().content_size(0.0, 940.0)
        };
        let mut pipeline = RenderingPipeline::new();
        let root = crate::navigation! {
            NavigationLink::new("Overview", overview),
            NavigationLink::new("Controls", controls),
            NavigationLink::new("Inputs", inputs),
            NavigationLink::new("Display", display),
        }
        .sidebar_width(190.0)
        // This regression exercises the CPU picture-cache route; backdrop
        // chrome deliberately uses a different retained-command route.
        .chrome_style(crate::views::ChromeStyle::Simple)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 10.0,
                y: 125.0,
                click_count: 1,
            }))
        );
        let before_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(220, 30))
            .expect("display page pixel should be available");
        assert_eq!(before_scroll, top_color.to_bgra());
        let invalidated_by = pipeline
            .element_tree
            .root()
            .map(|root| root.id())
            .expect("root should exist");
        pipeline
            .layer_store
            .invalidate_layer(LayerId::Root, invalidated_by);
        pipeline.reset_paint_test_counters();

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -240.0,
            x: 220.0,
            y: 30.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        let after_scroll = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(220, 30))
            .expect("display page pixel should be available after scroll");
        assert_ne!(before_scroll, after_scroll);
        let counters = pipeline.paint_test_counters();
        assert!(counters.paint_context_news > 0);
        assert_eq!(counters.retained_composites, 0);
    }

    #[test]
    fn allocation_counter_measurement_does_not_allocate_while_reading_counts() {
        reset_allocation_counts();
        let _ = allocation_snapshot();

        let snapshot = measure_allocations(|| {
            let _ = allocation_snapshot();
            let _ = allocation_snapshot();
        });

        assert_eq!(snapshot.allocations, 0);
        assert_eq!(snapshot.deallocations, 0);
        assert_eq!(snapshot.allocated_bytes, 0);
    }

    fn scroll_content_boundary_id(pipeline: &RenderingPipeline) -> ElementId {
        pipeline
            .layer_store
            .boundary_ids()
            .into_iter()
            .next()
            .expect("scroll content should be a retained repaint boundary")
    }

    fn nested_scroll_boundary_ids(pipeline: &RenderingPipeline) -> (ElementId, ElementId) {
        let mut outer = None;
        let mut inner = None;
        for id in pipeline.layer_store.boundary_ids() {
            let container = pipeline
                .layer_store
                .container(LayerId::Boundary(id))
                .expect("boundary id should resolve to a container");
            if container
                .children
                .iter()
                .any(|child| matches!(child, LayerChild::Boundary { .. }))
            {
                outer = Some(id);
            } else {
                inner = Some(id);
            }
        }
        (
            outer.expect("outer scroll content should be retained"),
            inner.expect("inner scroll content should be retained"),
        )
    }

    fn first_chunk_id(pipeline: &RenderingPipeline, boundary_id: ElementId) -> LayerId {
        pipeline
            .layer_store
            .container(LayerId::Boundary(boundary_id))
            .and_then(|container| {
                container.children.iter().find_map(|child| match child {
                    LayerChild::Chunk { id, .. } => Some(*id),
                    LayerChild::Boundary { .. } | LayerChild::Primitive(_) => None,
                })
            })
            .expect("retained boundary should contain a picture chunk")
    }

    fn first_child_id(pipeline: &RenderingPipeline, id: ElementId) -> ElementId {
        pipeline
            .element_tree()
            .find_element(id)
            .and_then(|element| element.children().first())
            .map(|child| child.id())
            .expect("element should have a child")
    }

    fn invalidate_for_test(pipeline: &mut RenderingPipeline, dirty_id: ElementId) {
        pipeline.dirty_scratch.clear_for_frame();
        pipeline.dirty_scratch.ids.push(dirty_id);
        pipeline.invalidate_repaint_boundary_caches();
    }

    #[test]
    fn present_damage_keeps_large_partial_region() {
        let damage = RenderingPipeline::present_damage_rects(
            &[Rect::from_xywh(0.0, 0.0, 800.0, 400.0)],
            Size::new(800.0, 600.0),
            1000,
        )
        .expect("partial damage should not force full present");

        assert_eq!(damage, vec![(0, 0, 800, 400)]);
    }

    #[test]
    fn present_damage_uses_full_for_whole_window() {
        let damage = RenderingPipeline::present_damage_rects(
            &[Rect::from_xywh(0.0, 0.0, 800.0, 600.0)],
            Size::new(800.0, 600.0),
            1000,
        );

        assert_eq!(damage, None);
    }

    #[test]
    fn scroll_view_updates_lazy_vstack_viewport_hint() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(LazyVStack::new(1_000, 20.0, |index| {
            Text::new(format!("Item {index}"))
        }))
        .wheel_sensitivity(1.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();

        let initial_child_count = pipeline
            .element_tree()
            .root()
            .and_then(|root| root.children().first())
            .and_then(|boundary| boundary.children().first())
            .map(|lazy| lazy.children().len())
            .expect("scroll view should have lazy child");
        assert!(initial_child_count < 100);

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -900.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));

        // These are whole notches, so the content glides there.
        pipeline.advance_animations(core::time::Duration::from_millis(200));

        let first_materialized_y = pipeline
            .element_tree()
            .root()
            .and_then(|root| root.children().first())
            .and_then(|boundary| boundary.children().first())
            .and_then(|lazy| lazy.children().first())
            .map(|item| item.position().y)
            .expect("lazy child should materialize visible items");
        assert!(first_materialized_y > 0.0);
    }

    #[test]
    fn repaint_boundary_cache_survives_scroll_offset_repaint() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(220, 40, 40))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .wheel_sensitivity(1.0)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let boundary_id = scroll_content_boundary_id(&pipeline);
        let layer_id = LayerId::Boundary(boundary_id);
        let chunk_id = first_chunk_id(&pipeline, boundary_id);
        let before = Arc::as_ptr(&pipeline.layer_store.chunk(chunk_id).unwrap().buffer);

        assert!(pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        })));
        pipeline.render_with_damage();

        assert!(pipeline.layer_store.container(layer_id).unwrap().valid);
        let after = Arc::as_ptr(&pipeline.layer_store.chunk(chunk_id).unwrap().buffer);
        assert_eq!(before, after);
    }

    #[test]
    fn boundary_rebuild_uses_pipeline_renderer_scratch() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(40, 120, 220))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let boundary = pipeline
            .element_tree()
            .root()
            .and_then(|root| root.children().first())
            .expect("scroll content should be a repaint boundary");
        let descendant_id = boundary
            .children()
            .first()
            .expect("boundary should have a child")
            .id();
        let first_capacity = pipeline
            .retained_boundary_scratch_capacity_for_test()
            .expect("paint renderer should exist after initial render");
        assert!(first_capacity.scaled_points > 0);
        assert!(first_capacity.crossings > 0);

        pipeline.pipeline_owner.mark_needs_paint(descendant_id);
        pipeline.render_with_damage();
        let second_capacity = pipeline
            .retained_boundary_scratch_capacity_for_test()
            .expect("paint renderer should be retained after rebuild");

        assert_eq!(first_capacity.scaled_points, second_capacity.scaled_points);
        assert_eq!(first_capacity.crossings, second_capacity.crossings);
    }

    #[test]
    fn repaint_boundary_cache_is_invalidated_by_descendant_dirty() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(40, 120, 220))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let boundary = pipeline
            .element_tree()
            .root()
            .and_then(|root| root.children().first())
            .expect("scroll content should be a repaint boundary");
        let descendant_id = boundary
            .children()
            .first()
            .expect("boundary should have a child")
            .id();
        let boundary_id = scroll_content_boundary_id(&pipeline);
        let layer_id = LayerId::Boundary(boundary_id);
        let chunk_id = first_chunk_id(&pipeline, boundary_id);
        let before = Arc::as_ptr(&pipeline.layer_store.chunk(chunk_id).unwrap().buffer);

        invalidate_for_test(&mut pipeline, descendant_id);
        let container = pipeline.layer_store.container(layer_id).unwrap();
        assert!(!container.valid);
        assert_eq!(container.invalidated_by, Some(descendant_id));

        pipeline.pipeline_owner.mark_needs_paint(descendant_id);
        pipeline.render_with_damage();
        let after = Arc::as_ptr(&pipeline.layer_store.chunk(chunk_id).unwrap().buffer);
        assert_eq!(before, after);
        assert!(pipeline.layer_store.container(layer_id).unwrap().valid);
    }

    #[test]
    fn stateful_leaf_inside_scroll_repaints_without_unrelated_input() {
        let is_on = State::new(false);
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(Toggle::new(is_on.clone()))
            .content_size(100.0, 100.0)
            .frame(100.0, 100.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();

        let before = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(10, 15))
            .expect("initial toggle pixel should be available");

        is_on.set(true);
        assert!(pipeline.has_dirty(), "toggle State must schedule a frame");
        let after = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(10, 15))
            .expect("toggle-only update should render a frame");

        assert_ne!(before, after, "the scroll boundary must repaint the toggle");
    }

    #[test]
    fn launcher_style_keyboard_routing_focuses_and_edits_text_field() {
        let query = State::new(alloc::string::String::new());
        let focus_requested = State::new(false);
        let selection_moves = State::new(0usize);
        let harness = LauncherInputHarness {
            query: query.clone(),
            focus_requested: focus_requested.clone(),
            selection_moves: selection_moves.clone(),
        };
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(harness.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'a' })));
        pipeline
            .render_with_damage()
            .expect("the first character should focus and repaint the field");
        assert_eq!(query.get(), "a");
        assert!(focus_requested.get());
        assert!(pipeline.focused_text_input_state().is_some());

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'b' })));
        pipeline
            .render_with_damage()
            .expect("focused text entry should repaint");
        assert_eq!(query.get(), "ab");

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Left,
            modifiers: crate::event::KeyModifiers::default(),
        })));
        pipeline.render_with_damage();
        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Backspace,
            modifiers: crate::event::KeyModifiers::default(),
        })));
        pipeline
            .render_with_damage()
            .expect("backspace should repaint the edited text");
        assert_eq!(query.get(), "b");

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Up,
            modifiers: crate::event::KeyModifiers::default(),
        })));
        pipeline.render_with_damage();
        assert_eq!(selection_moves.get(), 1);

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Delete,
            modifiers: crate::event::KeyModifiers::default(),
        })));
        pipeline.render_with_damage();
        assert!(query.get().is_empty());
        assert!(!focus_requested.get());
        assert!(pipeline.focused_text_input_state().is_none());

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Up,
            modifiers: crate::event::KeyModifiers::default(),
        })));
        pipeline.render_with_damage();
        assert_eq!(selection_moves.get(), 2);

        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'c' })));
        pipeline.render_with_damage();
        assert_eq!(query.get(), "c");
        assert!(focus_requested.get());
        assert!(pipeline.focused_text_input_state().is_some());
    }

    #[test]
    fn stateful_leaf_on_lazily_selected_navigation_page_schedules_a_frame() {
        let is_on = State::new(false);
        let controls_state = is_on.clone();
        let root = NavigationView::new((
            NavigationLink::new("Overview", || Text::new("overview")),
            NavigationLink::new("Controls", move || {
                ScrollView::new(crate::vstack! {
                    Text::new("Controls").font_size(24.0),
                    Toggle::new(controls_state.clone()),
                })
                .content_size(0.0, 360.0)
            }),
        ))
        .create_element();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 32.0,
                y: 72.0,
                click_count: 1,
            }))
        );
        pipeline
            .render_with_damage()
            .expect("selecting the controls page should render");

        fn find_toggle_id(element: &dyn Element) -> Option<ElementId> {
            if element.render_object().is_some_and(|render_object| {
                render_object
                    .as_any()
                    .downcast_ref::<crate::views::ToggleRenderObject>()
                    .is_some()
            }) {
                return Some(element.id());
            }
            element
                .children()
                .iter()
                .find_map(|child| find_toggle_id(child.as_ref()))
        }

        let toggle_id = find_toggle_id(
            pipeline
                .element_tree()
                .root()
                .expect("navigation tree should have a root"),
        )
        .expect("controls page should contain a toggle");
        let toggle_path = pipeline
            .element_tree()
            .find_path_ids(toggle_id)
            .expect("toggle should remain in the element tree");
        let (toggle_element, toggle_origin) = pipeline
            .element_tree()
            .element_and_absolute_origin_for_path(&toggle_path)
            .expect("toggle origin should resolve");
        let toggle_size = toggle_element.bounds().size;
        let click_x = toggle_origin.x + toggle_size.width * 0.5;
        let click_y = toggle_origin.y + toggle_size.height * 0.5;

        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: click_x,
                y: click_y,
                click_count: 1,
            }))
        );
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: click_x,
                y: click_y,
                click_count: 1,
            }))
        );
        assert!(is_on.get(), "clicking the visible toggle must update State");
        assert!(
            pipeline.has_dirty(),
            "a control mounted after navigation must retain its subscription"
        );
        pipeline
            .render_with_damage()
            .expect("the toggle-only update should present a frame");
    }

    #[test]
    fn nested_repaint_boundary_dirty_descendant_invalidates_inner_only() {
        let mut pipeline = RenderingPipeline::new();
        let inner = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(80, 180, 120))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0);
        let root = ScrollView::new(inner)
            .content_size(100.0, 200.0)
            .frame(100.0, 100.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let (outer_id, inner_id) = nested_scroll_boundary_ids(&pipeline);
        let dirty_id = first_child_id(&pipeline, inner_id);

        invalidate_for_test(&mut pipeline, dirty_id);

        let outer = pipeline
            .layer_store
            .container(LayerId::Boundary(outer_id))
            .expect("outer boundary should exist");
        let inner = pipeline
            .layer_store
            .container(LayerId::Boundary(inner_id))
            .expect("inner boundary should exist");
        assert!(outer.valid);
        assert_eq!(outer.invalidated_by, None);
        assert!(!inner.valid);
        assert_eq!(inner.invalidated_by, Some(dirty_id));
    }

    #[test]
    fn nested_repaint_boundary_inner_dirty_does_not_rebuild_outer() {
        let mut pipeline = RenderingPipeline::new();
        let inner = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(80, 180, 120))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0);
        let root = ScrollView::new(inner)
            .content_size(100.0, 200.0)
            .frame(100.0, 100.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let (outer_id, inner_id) = nested_scroll_boundary_ids(&pipeline);
        let dirty_id = first_child_id(&pipeline, inner_id);

        pipeline.reset_paint_test_counters();
        pipeline.pipeline_owner.mark_needs_paint(dirty_id);
        pipeline.render_with_damage();

        let counters = pipeline.paint_test_counters();
        assert_eq!(counters.boundary_rebuilds, 1);
        assert!(
            pipeline
                .layer_store
                .container(LayerId::Boundary(outer_id))
                .expect("outer boundary should still exist")
                .valid
        );
        assert!(
            pipeline
                .layer_store
                .container(LayerId::Boundary(inner_id))
                .expect("inner boundary should still exist")
                .valid
        );
    }

    #[test]
    fn dirty_root_invalidates_root_layer_only() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(40, 120, 220))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let root_id = pipeline.element_tree().root().unwrap().id();
        let boundary_id = scroll_content_boundary_id(&pipeline);

        invalidate_for_test(&mut pipeline, root_id);

        assert_eq!(pipeline.layer_store.root().invalidated_by, Some(root_id));
        assert!(
            pipeline
                .layer_store
                .container(LayerId::Boundary(boundary_id))
                .unwrap()
                .valid
        );
    }

    #[test]
    fn find_path_ids_into_reuses_capacity() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(40, 120, 220))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let boundary_id = scroll_content_boundary_id(&pipeline);
        let dirty_id = first_child_id(&pipeline, boundary_id);
        let mut path = Vec::new();
        assert!(
            pipeline
                .element_tree()
                .find_path_ids_into(dirty_id, &mut path)
        );
        let warmed_capacity = path.capacity();
        assert!(
            pipeline
                .element_tree()
                .find_path_ids_into(boundary_id, &mut path)
        );
        assert!(path.capacity() <= warmed_capacity);
        assert_eq!(
            pipeline
                .element_tree()
                .find_nearest_repaint_boundary_in_path(&path),
            Some(boundary_id)
        );
    }

    #[test]
    fn paint_dirty_rects_does_not_allocate_after_capacity_warmup() {
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(40, 120, 220))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let boundary_id = scroll_content_boundary_id(&pipeline);
        let dirty_id = first_child_id(&pipeline, boundary_id);
        pipeline.dirty_scratch.ids.clear();
        pipeline.dirty_scratch.ids.push(dirty_id);
        RenderingPipeline::paint_dirty_rects_into(
            Space::WINDOW,
            &pipeline.element_tree,
            &pipeline.last_paint_bounds,
            &pipeline.dirty_scratch.ids,
            &[],
            &mut pipeline.dirty_scratch.path,
            &mut pipeline.dirty_scratch.rects,
        );

        let snapshot = measure_allocations(|| {
            RenderingPipeline::paint_dirty_rects_into(
                Space::WINDOW,
                &pipeline.element_tree,
                &pipeline.last_paint_bounds,
                &pipeline.dirty_scratch.ids,
                &[],
                &mut pipeline.dirty_scratch.path,
                &mut pipeline.dirty_scratch.rects,
            );
        });

        assert_eq!(snapshot.allocations, 0);
        assert_eq!(snapshot.deallocations, 0);
    }

    #[test]
    fn repaint_boundary_cache_respects_ancestor_clip() {
        let red = crate::color::Color::rgb(255, 0, 0);
        let mut pipeline = RenderingPipeline::new();
        let root = ScrollView::new(Rectangle::new().fill(red).frame(20.0, 20.0))
            .content_size(20.0, 20.0)
            .frame(10.0, 10.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();

        let (inside, outside) = {
            let (buffer, _) = pipeline.render_with_damage().expect("frame should render");
            (buffer.get_pixel(5, 5), buffer.get_pixel(15, 5))
        };
        let boundary_id = scroll_content_boundary_id(&pipeline);
        assert!(
            pipeline
                .layer_store
                .container(LayerId::Boundary(boundary_id))
                .is_some()
        );
        assert_eq!(inside, Some(red.to_bgra()));
        assert_ne!(outside, Some(red.to_bgra()));
    }

    #[test]
    fn damage_bounds_respect_scroll_ancestor_clip() {
        let mut pipeline = RenderingPipeline::new();
        let root = crate::vstack! {
            Rectangle::new()
                .fill(crate::color::Color::rgb(40, 80, 180))
                .frame(200.0, 40.0),
            ScrollView::new(
                Rectangle::new()
                    .fill(crate::color::Color::rgb(220, 40, 40))
                    .frame(200.0, 300.0),
            )
            .content_size(200.0, 300.0)
            .frame(200.0, 150.0),
        }
        .spacing(0.0)
        .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let boundary_id = scroll_content_boundary_id(&pipeline);
        let mut path = Vec::new();
        assert!(
            pipeline
                .element_tree
                .find_path_ids_into(boundary_id, &mut path)
        );
        let bounds = RenderingPipeline::element_paint_bounds_for_path(
            Space::WINDOW,
            &pipeline.element_tree,
            &path,
        )
        .expect("scroll content should intersect its viewport");

        assert_eq!(bounds, Rect::from_xywh(300.0, 40.0, 200.0, 150.0));
    }

    #[test]
    fn nested_repaint_boundary_rebuild_preserves_parent_and_child_layers() {
        let mut pipeline = RenderingPipeline::new();
        let inner = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(80, 180, 120))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0);
        let root = ScrollView::new(inner)
            .content_size(100.0, 200.0)
            .frame(100.0, 100.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let (outer_id, inner_id) = nested_scroll_boundary_ids(&pipeline);
        assert!(
            pipeline
                .layer_store
                .container(LayerId::Boundary(outer_id))
                .is_some()
        );
        assert!(
            pipeline
                .layer_store
                .container(LayerId::Boundary(inner_id))
                .is_some()
        );
    }

    #[test]
    fn nested_repaint_boundary_child_is_composited_through_parent_order() {
        let mut pipeline = RenderingPipeline::new();
        let inner = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(80, 180, 120))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0);
        let root = ScrollView::new(inner)
            .content_size(100.0, 200.0)
            .frame(100.0, 100.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let (outer_id, inner_id) = nested_scroll_boundary_ids(&pipeline);
        let outer = pipeline
            .layer_store
            .container(LayerId::Boundary(outer_id))
            .expect("outer boundary should be retained");
        assert!(matches!(
            outer.children.first(),
            Some(LayerChild::Chunk { .. })
        ));
        assert!(outer.children.iter().any(|child| matches!(
            child,
            LayerChild::Boundary { id, .. } if *id == LayerId::Boundary(inner_id)
        )));
        assert!(matches!(
            outer.children.last(),
            Some(LayerChild::Chunk { .. })
        ));
    }

    #[test]
    fn sparse_virtual_content_rasterization_is_bounded_by_painted_rows() {
        use crate::testing::alloc_counter::measure_allocations;
        let owner = ElementId::new(92_721);
        let id = LayerId::Boundary(owner);
        let size = Size::new(400.0, 100_000.0);
        let mut store = LayerStore::new();
        let mut renderer =
            CpuPaintRenderer::new(Size::new(400.0, 200.0), 2000, crate::color::Color::WHITE);
        for shared in [false, true] {
            let generation = store.begin_rebuild();
            store.begin_container_rebuild(id, Some(owner), size, 2000, generation);
            let mut ctx = PaintContext::new();
            ctx.fill_rect(
                Rect::from_xywh(20.0, 99_950.0, 300.0, 40.0),
                crate::color::Color::RED,
            );
            let old = shared.then(|| {
                store
                    .chunk(LayerId::Chunk { owner, ordinal: 0 })
                    .unwrap()
                    .buffer
                    .clone()
            });
            let allocation = measure_allocations(|| {
                assert!(RenderingPipeline::flush_picture_chunk(
                    &mut ctx,
                    owner,
                    id,
                    size,
                    &mut store,
                    &mut renderer,
                    2000,
                    generation,
                    &mut 0
                ));
            });
            // A full content bitmap would allocate 640 MB before cropping.
            assert!(allocation.allocated_bytes < 1_000_000, "{allocation:?}");
            let chunk = store.chunk(LayerId::Chunk { owner, ordinal: 0 }).unwrap();
            assert!(chunk.buffer.width() <= 604 && chunk.buffer.height() <= 84);
            assert_eq!(chunk.logical_bounds.origin, Point::new(20.0, 99_950.0));
            assert_eq!(
                chunk.buffer.get_pixel(20, 20),
                Some(crate::color::Color::RED.to_bgra())
            );
            drop(old);
        }
    }

    #[test]
    fn bounded_chunks_match_full_raster_with_text_paths_clips_and_fractional_dpi() {
        use crate::renderer::PaintCommand;
        for scale in [1000, 1250, 1500, 2000, 2750] {
            crate::graphics::set_current_scale_milli(scale);
            let owner = ElementId::new(92_722);
            let id = LayerId::Boundary(owner);
            let size = Size::new(120.0, 90.0);
            let mut ctx = PaintContext::new();
            ctx.push_rounded_clip(Rect::from_xywh(19.25, 14.75, 70.0, 55.0), 7.0);
            ctx.fill_rect(
                Rect::from_xywh(22.25, 16.5, 41.75, 31.0),
                crate::color::Color::rgba(220, 70, 30, 100),
            );
            ctx.stroke_path(
                alloc::vec![Point::new(20.25, 21.5), Point::new(85.0, 58.0)],
                3.0,
                crate::color::Color::RED,
            );
            ctx.draw_text(
                Point::new(21.75, 39.25),
                "fÅ日本",
                crate::color::Color::BLACK,
                15.0,
            );
            ctx.pop_clip();
            let mut expected = Buffer::from_logical_dimensions_with_scale(120, 90, scale);
            let mut renderer = CpuPaintRenderer::new(size, scale, crate::color::Color::TRANSPARENT);
            renderer.execute_into_external_buffer(
                &mut expected,
                crate::color::Color::TRANSPARENT,
                &ctx,
                None,
            );
            let mut store = LayerStore::new();
            let generation = store.begin_rebuild();
            store.begin_container_rebuild(id, Some(owner), size, scale, generation);
            RenderingPipeline::flush_picture_chunk(
                &mut ctx,
                owner,
                id,
                size,
                &mut store,
                &mut renderer,
                scale,
                generation,
                &mut 0,
            );
            store.finish_container_rebuild(id);
            let mut full_ctx = PaintContext::new();
            full_ctx.draw_buffer_rect_ref(
                Rect::new(Point::ZERO, size),
                Rect::new(Point::ZERO, size),
                &expected,
                1.0,
            );
            let mut actual_ctx = PaintContext::new();
            RenderingPipeline::composite_layer_container(&mut actual_ctx, &store, id, Point::ZERO);
            let mut full = expected.clone();
            let mut actual = expected.clone();
            renderer.execute_into_external_buffer(
                &mut full,
                crate::color::Color::WHITE,
                &full_ctx,
                None,
            );
            renderer.execute_into_external_buffer(
                &mut actual,
                crate::color::Color::WHITE,
                &actual_ctx,
                None,
            );
            assert_eq!(
                actual.data(),
                full.data(),
                "scale={scale}, commands={:?}",
                actual_ctx
                    .commands()
                    .iter()
                    .filter(|c| matches!(c, PaintCommand::DrawBufferRect { .. }))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn compact_picture_chunks_preserve_pixels_at_fractional_scale_and_origin() {
        for scale in [1000, 1250, 1500, 2000, 2750] {
            let mut original = Buffer::from_logical_dimensions_with_scale(120, 90, scale);
            original.clear_rect(23, 17, 9, 7, crate::color::Color::rgba(220, 80, 40, 127));
            let mut compact = original.clone();
            let bounds = RenderingPipeline::compact_picture_chunk(&mut compact);
            assert!(compact.data().len() < original.data().len() / 4);
            let origin = Point::new(3.25, 4.75);
            let mut before = PaintContext::new();
            before.draw_buffer_rect_ref(
                Rect::new(origin, Size::new(120.0, 90.0)),
                Rect::from_xywh(0.0, 0.0, 120.0, 90.0),
                &original,
                1.0,
            );
            let mut after = PaintContext::new();
            after.draw_buffer_rect_ref(
                Rect::new(
                    Point::new(origin.x + bounds.origin.x, origin.y + bounds.origin.y),
                    bounds.size,
                ),
                Rect::new(Point::ZERO, bounds.size),
                &compact,
                1.0,
            );
            let mut expected = Buffer::from_logical_dimensions_with_scale(140, 110, scale);
            let mut actual = expected.clone();
            let mut renderer =
                CpuPaintRenderer::new(Size::new(140.0, 110.0), scale, crate::color::Color::BLACK);
            renderer.execute_into_external_buffer(
                &mut expected,
                crate::color::Color::BLACK,
                &before,
                None,
            );
            renderer.execute_into_external_buffer(
                &mut actual,
                crate::color::Color::BLACK,
                &after,
                None,
            );
            assert_eq!(actual.data(), expected.data(), "scale={scale}");
        }
        let mut empty = Buffer::from_dimensions(1024, 1024);
        let bounds = RenderingPipeline::compact_picture_chunk(&mut empty);
        assert_eq!(bounds.size, Size::ZERO);
        assert!(empty.data().is_empty());
    }

    #[test]
    fn scroll_view_auto_boundary_retains_nested_boundaries() {
        let mut pipeline = RenderingPipeline::new();
        let inner = ScrollView::new(
            Rectangle::new()
                .fill(crate::color::Color::rgb(80, 180, 120))
                .frame(100.0, 300.0),
        )
        .content_size(100.0, 300.0)
        .frame(100.0, 100.0);
        let root = ScrollView::new(inner)
            .content_size(100.0, 200.0)
            .frame(100.0, 100.0)
            .create_element();
        pipeline.set_root(root);
        pipeline.layout_initial();
        pipeline.render_with_damage();

        let (outer_id, inner_id) = nested_scroll_boundary_ids(&pipeline);
        let outer = pipeline
            .layer_store
            .container(LayerId::Boundary(outer_id))
            .expect("outer boundary should be retained");
        let inner = pipeline
            .layer_store
            .container(LayerId::Boundary(inner_id))
            .expect("inner boundary should be retained");
        assert_eq!(outer.logical_size, Size::new(100.0, 100.0));
        assert_eq!(inner.logical_size, Size::new(100.0, 300.0));
    }

    #[test]
    fn overlapping_rects_merge_until_none_overlap() {
        let mut seed = 5u32;
        let mut random = move |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 16) % n) as f32
        };
        for round in 0..200 {
            let rects = (0..1 + round % 30)
                .map(|_| Rect::from_xywh(random(200), random(200), 1. + random(30), random(30)))
                .collect::<Vec<_>>();
            // One pair after the other, from the start after each.
            let mut expected = rects.clone();
            while let Some((a, b)) = (0..expected.len())
                .flat_map(|a| (a + 1..expected.len()).map(move |b| (a, b)))
                .find(|(a, b)| expected[*a].overlaps(&expected[*b]))
            {
                let other = expected.remove(b);
                let rect = &mut expected[a];
                let (left, top) = (rect.left().min(other.left()), rect.top().min(other.top()));
                let right = rect.right().max(other.right());
                let bottom = rect.bottom().max(other.bottom());
                *rect = Rect::from_xywh(left, top, right - left, bottom - top);
            }
            let mut merged = rects;
            RenderingPipeline::merge_overlapping_rects(&mut merged);
            let sorted = |mut rects: Vec<Rect>| {
                rects.sort_by(|a, b| {
                    let key = |r: &Rect| [r.top(), r.left(), r.size.width, r.size.height];
                    key(a).partial_cmp(&key(b)).unwrap()
                });
                rects
            };
            assert_eq!(sorted(merged), sorted(expected), "round {round}");
        }
    }

    #[test]
    fn elements_are_found_from_wherever_the_last_one_was() {
        use crate::{HStack, VStack, views::Spacer};
        fn collect(
            element: &dyn Element,
            path: &mut Vec<ElementId>,
            all: &mut Vec<Vec<ElementId>>,
        ) {
            path.push(element.id());
            all.push(path.clone());
            for child in element.children() {
                collect(child.as_ref(), path, all);
            }
            path.pop();
        }
        let row = |i: usize| HStack::new((Text::new(alloc::format!("{i}")), Spacer::new()));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            VStack::new((
                row(0),
                VStack::new((row(1), row(2))),
                Text::new("x"),
                row(3),
            ))
            .create_element(),
        );
        pipeline.resize(Size::new(200., 200.));
        let _ = pipeline.render_for_present();
        let mut all = Vec::new();
        let tree = pipeline.element_tree_mut();
        collect(tree.root().unwrap(), &mut Vec::new(), &mut all);
        assert!(all.len() > 12);
        for from in &all {
            for path in &all {
                let id = *path.last().unwrap();
                assert!(tree.find_element(*from.last().unwrap()).is_some());
                assert_eq!(tree.find_element(id).map(|e| e.id()), Some(id));
                assert!(tree.find_element(*from.last().unwrap()).is_some());
                assert_eq!(tree.find_path_ids(id).as_ref(), Some(path));
                assert!(tree.find_element_mut(ElementId::new(u32::MAX)).is_none());
                assert_eq!(tree.find_element_mut(id).map(|e| e.id()), Some(id));
            }
        }
    }
}
