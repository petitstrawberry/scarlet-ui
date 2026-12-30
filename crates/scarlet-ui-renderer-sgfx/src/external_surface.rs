//! External GPU images placed directly in the ScarletUI paint order.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use scarlet_ui_core::color::Color;
use scarlet_ui_core::element::{Element, ElementRenderObject, LayoutConstraints, UpdateResult};
use scarlet_ui_core::geometry::{Point, Rect, Size};
use scarlet_ui_core::renderer::PaintContext;
use scarlet_ui_core::state::{InvalidationKind, Listenable, State, SubscriptionId};
use scarlet_ui_core::view::View;

use crate::SgfxTexture;

/// Shared ownership of one use of an externally produced image.
///
/// A producer that recycles its images attaches one lease per completed image.
/// The surface keeps the lease while the image is current, and every submitted
/// frame that samples it keeps another reference until its GPU work completes.
/// Dropping the last reference therefore means that the image may be written
/// again. That can happen on the platform's presentation thread.
#[derive(Clone)]
pub struct SgfxFrameLease(#[allow(dead_code)] Arc<dyn Any + Send + Sync>);

impl SgfxFrameLease {
    /// Wrap the producer's owner of one image use.
    pub fn new(owner: Arc<dyn Any + Send + Sync>) -> Self {
        Self(owner)
    }
}

impl core::fmt::Debug for SgfxFrameLease {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SgfxFrameLease")
    }
}

/// ScarletUI view that composites an imported GPU image directly.
///
/// This is the lightweight path for an image produced by Vulkan, a video
/// decoder, or another GPU API. Unlike [`crate::SgfxCanvas`], it does not
/// allocate or render an intermediate canvas target. The active platform
/// backend must know how to import the [`SgfxTexture`]'s external image. Where
/// it does not, the view shows its [`placeholder`](Self::placeholder) and the
/// rest of the window is drawn as usual.
///
/// The view is as large as [`new`](Self::new) says and shrinks if there is less
/// room. With [`resizable`](Self::resizable) it takes all of the room.
#[derive(Clone, Debug)]
pub struct ExternalGpuSurface {
    size: Size,
    resizable: bool,
    source: ExternalGpuSurfaceSource,
    placeholder: Color,
    damage: Option<State<Option<Rect>>>,
    lease: Option<State<Option<SgfxFrameLease>>>,
}

#[derive(Clone, Debug)]
enum ExternalGpuSurfaceSource {
    Snapshot(Arc<SgfxTexture>),
    State(ExternalTextureState),
}

// New image contents are read at paint time and leave element geometry unchanged.
#[derive(Clone, Debug)]
struct ExternalTextureState(State<Arc<SgfxTexture>>);

impl Listenable for ExternalTextureState {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.0.subscribe_any(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.0.unsubscribe(id)
    }

    fn invalidation_kind(&self) -> InvalidationKind {
        InvalidationKind::SelfPaint
    }
}

impl ExternalGpuSurfaceSource {
    fn texture(&self) -> Arc<SgfxTexture> {
        match self {
            Self::Snapshot(texture) => Arc::clone(texture),
            Self::State(texture) => texture.0.get(),
        }
    }
}

impl ExternalGpuSurface {
    /// Create a surface backed by one external texture.
    ///
    /// Use [`Self::from_state`] when the producer updates the contents or
    /// rotates through multiple images.
    pub fn new(width: f32, height: f32, texture: Arc<SgfxTexture>) -> Self {
        Self {
            size: Size::new(width, height),
            resizable: false,
            source: ExternalGpuSurfaceSource::Snapshot(texture),
            placeholder: Color::rgb(0.025, 0.035, 0.055),
            damage: None,
            lease: None,
        }
    }

    /// Create a reactive surface backed by an external texture state.
    ///
    /// Set the state after the producer has finished a new image. Setting the
    /// same texture again is valid and invalidates the surface; alternating
    /// texture objects supports image queues once the platform supplies the
    /// corresponding producer/consumer synchronization contract.
    pub fn from_state(width: f32, height: f32, texture: State<Arc<SgfxTexture>>) -> Self {
        Self {
            size: Size::new(width, height),
            resizable: false,
            source: ExternalGpuSurfaceSource::State(ExternalTextureState(texture)),
            placeholder: Color::rgb(0.025, 0.035, 0.055),
            damage: None,
            lease: None,
        }
    }

    /// Take all of the space that is offered instead of the size given to
    /// [`new`](Self::new), and scale the image to it.
    ///
    /// On an axis without a limit the given size counts. Content of a scroll
    /// view fills at least the visible area, so there the surface can be larger
    /// than the given size, but not smaller. The proportions of the image are
    /// not kept.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use scarlet_ui_core::color::Color;
    /// use scarlet_ui_renderer_sgfx::{ExternalGpuSurface, SgfxTexture};
    ///
    /// // What the platform needs to find the image.
    /// #[derive(Debug)]
    /// struct SharedImage(u64);
    ///
    /// let texture = SgfxTexture::external_bgra8(1280, 720, Arc::new(SharedImage(7)));
    /// let video = ExternalGpuSurface::new(640.0, 360.0, texture)
    ///     .resizable()
    ///     .placeholder(Color::BLACK);
    /// ```
    pub fn resizable(mut self) -> Self {
        self.resizable = true;
        self
    }

    /// Set the color used when the active paint backend cannot draw the image.
    pub fn placeholder(mut self, color: Color) -> Self {
        self.placeholder = color;
        self
    }

    /// Producer damage in local logical coordinates. Set this before changing
    /// the texture state, unioning skipped updates until presentation succeeds.
    /// `None` requests a full repaint. Geometry changes retain full invalidation.
    pub fn damage(mut self, damage: State<Option<Rect>>) -> Self {
        self.damage = Some(damage);
        self
    }

    /// Lease of the image currently in the texture state. Set this before
    /// changing the texture state.
    ///
    /// The SWS platform retains it with every submitted frame until the GPU has
    /// finished sampling; its presentation callback gives no such guarantee.
    /// Other platforms retain only the current lease, so producers there must
    /// synchronize reused images themselves.
    pub fn lease(mut self, lease: State<Option<SgfxFrameLease>>) -> Self {
        self.lease = Some(lease);
        self
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ExternalGpuSurfacePaint {
    pub(crate) texture: Arc<SgfxTexture>,
    pub(crate) lease: Option<SgfxFrameLease>,
}

impl View for ExternalGpuSurface {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui_core::element::RenderElement::new(
            self.clone(),
            ExternalGpuSurfaceRenderObject {
                wanted: self.size,
                resizable: self.resizable,
                size: self.size,
                source: self.source.clone(),
                placeholder: self.placeholder,
                damage: self.damage.clone(),
                lease: self.lease.clone(),
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        match &self.source {
            ExternalGpuSurfaceSource::Snapshot(_) => Vec::new(),
            ExternalGpuSurfaceSource::State(texture) => alloc::vec![texture as &dyn Listenable],
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Render object used by [`ExternalGpuSurface`].
pub struct ExternalGpuSurfaceRenderObject {
    /// The size that the view asks for.
    wanted: Size,
    resizable: bool,
    /// The size that the last layout gave.
    size: Size,
    source: ExternalGpuSurfaceSource,
    placeholder: Color,
    damage: Option<State<Option<Rect>>>,
    lease: Option<State<Option<SgfxFrameLease>>>,
}

impl ElementRenderObject for ExternalGpuSurfaceRenderObject {
    fn self_paint_bounds(&self, origin: Point) -> Option<Rect> {
        let damage = self.damage.as_ref()?.get()?;
        if !damage.origin.x.is_finite()
            || !damage.origin.y.is_finite()
            || !damage.size.width.is_finite()
            || !damage.size.height.is_finite()
            || damage.size.width < 0.0
            || damage.size.height < 0.0
        {
            return None;
        }
        let x = damage.origin.x.max(0.0).min(self.size.width);
        let y = damage.origin.y.max(0.0).min(self.size.height);
        let right = (damage.origin.x + damage.size.width)
            .max(x)
            .min(self.size.width);
        let bottom = (damage.origin.y + damage.size.height)
            .max(y)
            .min(self.size.height);
        Some(Rect::from_xywh(
            origin.x + x,
            origin.y + y,
            right - x,
            bottom - y,
        ))
    }
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let wanted = |offered: f32, given: f32| {
            if self.resizable && offered.is_finite() {
                offered
            } else {
                given
            }
        };
        let width = wanted(constraints.max_width, self.wanted.width)
            .clamp(constraints.min_width, constraints.max_width);
        let height = wanted(constraints.max_height, self.wanted.height)
            .clamp(constraints.min_height, constraints.max_height);
        self.size = Size::new(width, height);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn fill_width(&self) -> bool {
        self.resizable
    }

    fn fill_height(&self) -> bool {
        self.resizable
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let rect = Rect::new(origin, self.size);
        ctx.fill_rect(rect, self.placeholder);
        ctx.draw_extension_with_dependencies(
            rect,
            Arc::new(ExternalGpuSurfacePaint {
                texture: self.source.texture(),
                lease: self.lease.as_ref().and_then(State::get),
            }),
            crate::canvas::image_dependencies(rect),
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
        let Some(surface) = new_view.as_any().downcast_ref::<ExternalGpuSurface>() else {
            return UpdateResult::Replaced;
        };
        self.wanted = surface.size;
        self.resizable = surface.resizable;
        self.source = surface.source.clone();
        self.placeholder = surface.placeholder;
        self.damage = surface.damage.clone();
        self.lease = surface.lease.clone();
        UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use scarlet_ui_core::renderer::PaintCommand;
    use scarlet_ui_core::state::generate_state_id;

    #[test]
    fn producer_damage_clips_to_the_surface_and_full_damage_is_explicit() {
        #[derive(Debug)]
        struct Image;
        let texture = State::new(
            generate_state_id(),
            SgfxTexture::external_bgra8(320, 240, Arc::new(Image)),
        );
        let damage = State::new(
            generate_state_id(),
            Some(Rect::from_xywh(20.0, 30.0, 40.0, 50.0)),
        );
        let view = ExternalGpuSurface::from_state(320.0, 240.0, texture).damage(damage.clone());
        let mut element = view.create_element();
        element.layout(LayoutConstraints::tight(320.0, 240.0));
        let render = element.render_object().unwrap();
        assert_eq!(
            render.self_paint_bounds(Point::new(5.0, 7.0)),
            Some(Rect::from_xywh(25.0, 37.0, 40.0, 50.0))
        );
        damage.set(Some(Rect::from_xywh(-10.0, 200.0, 100.0, 100.0)));
        assert_eq!(
            render.self_paint_bounds(Point::ZERO),
            Some(Rect::from_xywh(0.0, 200.0, 90.0, 40.0))
        );
        damage.set(None);
        assert_eq!(render.self_paint_bounds(Point::ZERO), None);
    }

    #[test]
    fn a_surface_grows_back_when_its_space_does() {
        #[derive(Debug)]
        struct Image;
        let texture = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let view = ExternalGpuSurface::new(320.0, 240.0, texture);
        let mut element = view.create_element();
        for (space, size) in [
            ((400.0, 300.0), (320.0, 240.0)),
            ((100.0, 80.0), (100.0, 80.0)),
            ((400.0, 100.0), (320.0, 100.0)),
            ((400.0, 300.0), (320.0, 240.0)),
        ] {
            let constraints = LayoutConstraints::loose(space.0, space.1);
            assert_eq!(element.layout(constraints), Size::new(size.0, size.1));
        }
    }

    #[test]
    fn a_resizable_surface_takes_the_space_on_axes_with_a_limit() {
        #[derive(Debug)]
        struct Image;
        let texture = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let view = ExternalGpuSurface::new(320.0, 240.0, texture).resizable();
        let mut element = view.create_element();
        for (space, size) in [
            ((800.0, 600.0), (800.0, 600.0)),
            ((100.0, 80.0), (100.0, 80.0)),
            ((500.0, f32::INFINITY), (500.0, 240.0)),
            ((f32::INFINITY, f32::INFINITY), (320.0, 240.0)),
        ] {
            let constraints = LayoutConstraints::loose(space.0, space.1);
            assert_eq!(element.layout(constraints), Size::new(size.0, size.1));
        }
    }

    #[test]
    fn a_resizable_surface_shares_a_stack_with_other_views() {
        use scarlet_ui_core::view::ViewExt;
        use scarlet_ui_core::views::{ScrollView, Spacer, VStack};
        #[derive(Debug)]
        struct Image;
        fn size_in(element: &dyn Element) -> Option<Size> {
            element
                .render_object()
                .filter(|object| object.as_any().is::<ExternalGpuSurfaceRenderObject>())
                .map(|object| object.size())
                .or_else(|| {
                    element
                        .children()
                        .iter()
                        .find_map(|child| size_in(child.as_ref()))
                })
        }
        let texture = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let surface = ExternalGpuSurface::new(100.0, 60.0, texture);
        let stack = |surface: ExternalGpuSurface| {
            VStack::new((Spacer::new().frame(20.0, 30.0), surface)).spacing(0.0)
        };
        let window = LayoutConstraints::tight(300.0, 200.0);

        let mut element = stack(surface.clone()).create_element();
        element.layout(window);
        assert_eq!(size_in(element.as_ref()), Some(Size::new(100.0, 60.0)));
        // The same element after its view was described anew.
        for (view, size) in [
            (surface.clone().resizable(), Size::new(300.0, 170.0)),
            (surface.clone(), Size::new(100.0, 60.0)),
        ] {
            element.update(&stack(view));
            element.layout(window);
            assert_eq!(size_in(element.as_ref()), Some(size));
        }

        // Content that scrolls has the given height, or more to fill the view.
        let mut scrolled = ScrollView::new(surface.resizable()).create_element();
        for (visible, height) in [(40.0, 60.0), (200.0, 200.0), (40.0, 60.0)] {
            scrolled.layout(LayoutConstraints::tight(300.0, visible));
            assert_eq!(size_in(scrolled.as_ref()), Some(Size::new(300.0, height)));
        }
    }

    #[test]
    fn frames_retain_the_lease_of_the_image_they_sample() {
        #[derive(Debug)]
        struct Image;
        let texture = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let state = State::new(generate_state_id(), Arc::clone(&texture));
        let owner = Arc::new(());
        let lease = State::new(
            generate_state_id(),
            Some(SgfxFrameLease::new(owner.clone())),
        );
        let view = ExternalGpuSurface::from_state(16.0, 16.0, state).lease(lease.clone());
        let mut element = view.create_element();
        element.layout(LayoutConstraints::tight(16.0, 16.0));
        let paint = |element: &dyn Element| {
            let mut paint = PaintContext::new();
            element
                .render_object()
                .unwrap()
                .paint(&mut paint, Point::ZERO);
            crate::external_frame_leases(&paint)
        };
        let submitted = paint(element.as_ref());
        assert_eq!(submitted.len(), 1);

        // The producer replaced the image, but this frame still samples it.
        lease.set(None);
        assert_eq!(Arc::strong_count(&owner), 2);
        assert!(paint(element.as_ref()).is_empty());
        drop(submitted);
        assert_eq!(Arc::strong_count(&owner), 1);
    }

    #[test]
    fn texture_updates_repaint_existing_surface_without_canvas_or_layout_reset() {
        #[derive(Debug)]
        struct Image;
        let first = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let next = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
        let state = State::new(generate_state_id(), first);
        let view = ExternalGpuSurface::from_state(800.0, 600.0, state.clone());
        let listenables = view.listenables();
        assert_eq!(listenables.len(), 1);
        assert_eq!(
            listenables[0].invalidation_kind(),
            InvalidationKind::SelfPaint
        );
        let notifications = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&notifications);
        let subscription = listenables[0].subscribe_any(Arc::new(move || {
            observed.fetch_add(1, Ordering::SeqCst);
        }));
        let mut element = view.create_element();
        element.layout(LayoutConstraints::tight(320.0, 240.0));
        let mut before = PaintContext::new();
        element
            .render_object()
            .unwrap()
            .paint(&mut before, Point::ZERO);
        let before = before.into_display_list();
        state.set(Arc::clone(&next));
        assert_eq!(notifications.load(Ordering::SeqCst), 1);
        let render = element.render_object().unwrap();
        assert_eq!(render.size(), Size::new(320.0, 240.0));
        let mut paint = PaintContext::new();
        assert!(render.paint(&mut paint, Point::ZERO));
        let payloads: Vec<_> = paint
            .commands()
            .iter()
            .filter_map(|command| {
                let PaintCommand::Extension { payload, .. } = command else {
                    return None;
                };
                Some(payload)
            })
            .collect();
        assert_eq!(payloads.len(), 1);
        assert!(
            payloads[0]
                .as_ref()
                .as_any()
                .downcast_ref::<crate::canvas::SgfxCanvasPaint>()
                .is_none()
        );
        let surface = payloads[0]
            .as_ref()
            .as_any()
            .downcast_ref::<ExternalGpuSurfacePaint>()
            .unwrap();
        assert!(Arc::ptr_eq(&surface.texture, &next));
        let after = paint.into_display_list();
        let damage = after
            .damage_since(&before, 1000)
            .expect("imported image revisions have bounded writes");
        assert!(!damage.is_empty());
        assert!(
            damage
                .iter()
                .all(|r| *r == Rect::from_xywh(0., 0., 320., 240.))
        );
        assert!(
            after
                .paint_dependencies(1000)
                .iter()
                .all(|dep| dep.reads == scarlet_ui_core::renderer::PaintRegion::Empty)
        );
        assert!(listenables[0].unsubscribe(subscription));
        state.set(next);
        assert_eq!(notifications.load(Ordering::SeqCst), 1);
    }
}
