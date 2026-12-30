//! The API as `docs/2.0-contract.md` describes it, used from another crate as an
//! application or a host uses it.

use scarlet_ui::backend::{
    self, BackendFrame, DisplayList, PaintBackend, PaintCommand, PaintDependencies, PaintRegion,
    RecordedPaint,
};
use scarlet_ui::drawing::{self, PaintContext};
use scarlet_ui::element::{Element, ElementRenderObject, LayoutConstraints, RenderElement};
use scarlet_ui::pipeline::{PresentedFrame, RenderingPipeline};
use scarlet_ui::platform::{self, DamageRect};
use scarlet_ui::{Affine, Buffer, Color, Point, Rect, Size, View};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Each function has a type of its own.
fn function<F: 'static>(_: F) -> TypeId {
    TypeId::of::<F>()
}

// The older paths go away before 2.0, and this test with them.
#[test]
fn old_and_new_paths_name_the_same_items() {
    use scarlet_ui::{compositor, element, event, graphics, icon, pipeline, renderer, views};

    macro_rules! same {
        ($($new:ty = $old:ty),* $(,)?) => {
            $(assert_eq!(TypeId::of::<$new>(), TypeId::of::<$old>(), stringify!($new));)*
        };
    }
    macro_rules! same_function {
        ($new:ident, $old:ident: $($name:ident),*) => {
            $(assert_eq!(function($new::$name), function($old::$name), stringify!($name));)*
        };
    }

    same! {
        drawing::PaintContext<'static> = renderer::PaintContext<'static>,
        drawing::Path = renderer::Path,

        backend::BackendFrame<'static> = renderer::BackendFrame<'static>,
        backend::BufferHandle = renderer::BufferHandle,
        backend::CpuPaintBackend = renderer::CpuPaintBackend,
        backend::CpuPaintRenderer = renderer::CpuPaintRenderer,
        backend::DisplayList = renderer::DisplayList,
        dyn backend::PaintBackend = dyn renderer::PaintBackend,
        backend::PaintBuffer<'static> = renderer::PaintBuffer<'static>,
        backend::PaintCommand = renderer::PaintCommand,
        backend::PaintDependencies = renderer::PaintDependencies,
        dyn backend::PaintExtension = dyn renderer::PaintExtension,
        backend::PaintRegion = renderer::PaintRegion,
        backend::ElementTree = element::ElementTree,
        backend::EventDispatcher = event::EventDispatcher,
        backend::GlyphRasterKey = graphics::GlyphRasterKey,
        backend::RasterizedGlyph = graphics::RasterizedGlyph,
        backend::IconMaskKey = icon::IconMaskKey,
        backend::RasterizedIcon = icon::RasterizedIcon,
        backend::text::TextViewLayout = views::text_view::TextViewLayout,
        backend::text::VisualLine = views::text_view::VisualLine,

        platform::DamageRect = compositor::DamageRect,
        platform::RendererBackendKind = renderer::RendererBackendKind,
        platform::CompositorBackendKind = renderer::CompositorBackendKind,
        pipeline::PresentedFrame<'static> = renderer::PresentedFrame<'static>,
    }
    same_function!(drawing, renderer:
        path_circle, path_rect, path_rounded_rect, path_triangle);
    same_function!(backend, graphics:
        rasterize_text, rasterize_text_cached, rasterize_text_cached_with_font_stack,
        rasterize_text_with_font_stack);
    same_function!(backend, icon: rasterize_icon);
}

const AREA: Rect = Rect {
    origin: Point { x: 10.0, y: 5.0 },
    size: Size {
        width: 20.0,
        height: 10.0,
    },
};

/// A clip, a shape, a picture, a list at an offset, and the end of the clip.
fn sample(picture: &Buffer) -> PaintContext<'_> {
    let mut listed = PaintContext::new();
    listed.fill_rounded_rect(AREA, 2.0, Color::GREEN);
    let mut paint = PaintContext::new();
    paint.push_clip(Rect::from_xywh(0.0, 0.0, 100.0, 100.0));
    paint.fill_rounded_rect(AREA, 4.0, Color::RED);
    paint.draw_buffer_ref(AREA, picture);
    RecordedPaint::draw_display_list(
        &mut paint,
        Point::new(3.0, 4.0),
        RecordedPaint::into_display_list(listed),
    );
    paint.pop_clip();
    paint
}

// Everything goes through the trait, as `PaintContext` still has the methods too.
fn read<'a>(paint: &impl RecordedPaint<'a>, picture: &Buffer) {
    assert!(matches!(
        paint.commands(),
        [
            PaintCommand::PushClip { .. },
            PaintCommand::FillRoundedRect {
                color: Color::RED,
                ..
            },
            PaintCommand::DrawBuffer { buffer_idx: 0, .. },
            PaintCommand::DrawDisplayList { .. },
            PaintCommand::PopClip,
        ]
    ));
    assert_eq!(paint.buffers().len(), 1);
    let buffer = paint.buffer(backend::BufferHandle(0)).unwrap();
    assert_eq!(buffer.identity(), picture.identity());
    assert!(paint.buffer(backend::BufferHandle(1)).is_none());

    let mut shapes = Vec::new();
    paint.visit_commands(&mut |command, origin| {
        if let PaintCommand::FillRoundedRect { color, .. } = command {
            shapes.push((*color, origin));
        }
    });
    assert_eq!(
        shapes,
        [
            (Color::RED, Point::ZERO),
            (Color::GREEN, Point::new(3.0, 4.0))
        ]
    );

    assert_eq!(commands(&paint.command_context(2)), 1);
    assert_eq!(commands(&paint.command_context(9)), 0);
    // With the clip around it.
    assert_eq!(commands(&paint.part(1..2)), 3);
    assert!(!has_lists(&paint.flattened()));
    let tile = (Point::ZERO, Point::ZERO, 1000);
    assert!(!has_lists(
        &paint.raster_tile_context(tile.0, tile.1, tile.2)
    ));

    let footprints = paint.paint_dependencies(1000);
    assert!(footprints.iter().any(|footprint| {
        matches!(footprint.writes, backend::PaintRegion::Rect(rect)
            if rect.left() <= AREA.left() && rect.right() >= AREA.right())
    }));
    let window = Rect::from_xywh(0.0, 0.0, 100.0, 100.0);
    // Nothing here shows what is behind it.
    assert_eq!(paint.dependent_damage(&[AREA], window, 1000), [AREA]);
    assert_eq!(paint.reconstruction_regions(&[AREA], window, 1000), [AREA]);
    assert_eq!(
        paint.local_reconstruction_region(AREA, window, 1000),
        Some(AREA)
    );
}

fn commands<'a>(paint: &impl RecordedPaint<'a>) -> usize {
    paint.commands().len()
}

fn has_lists<'a>(paint: &impl RecordedPaint<'a>) -> bool {
    let is_list = |command: &PaintCommand| matches!(command, PaintCommand::DrawDisplayList { .. });
    paint.commands().iter().any(is_list)
}

fn list<'a>(paint: impl RecordedPaint<'a>) -> Arc<DisplayList> {
    paint.into_display_list()
}

fn layer<'a>(paint: impl RecordedPaint<'a>, previous: Option<&DisplayList>) -> Arc<DisplayList> {
    let bounds = Rect::from_xywh(0.0, 0.0, 50.0, 50.0);
    match previous {
        Some(previous) => paint.into_cached_layer_revision(bounds, previous),
        None => paint.into_cached_layer(bounds),
    }
}

#[test]
fn a_recording_is_read_through_the_trait() {
    let picture = Buffer::new(Size::new(2.0, 1.0));
    read(&sample(&picture), &picture);

    let shape = || {
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(AREA, 4.0, Color::RED);
        paint
    };
    let recorded = list(shape());
    assert_eq!(recorded.raster_cache_bounds(), None);
    fn same<'a>(paint: &impl RecordedPaint<'a>, previous: &DisplayList) -> bool {
        paint.same_recording(previous)
    }
    assert!(same(&shape(), &recorded));
    assert!(!same(&PaintContext::new(), &recorded));

    let first = layer(sample(&picture), None);
    assert!(first.raster_cache_bounds().is_some());
    let next = layer(sample(&picture), Some(&first));
    assert_eq!(next.cache_identity(), first.cache_identity());
    let other = layer(sample(&picture), None);
    assert_ne!(other.cache_identity(), first.cache_identity());
}

#[test]
fn recordings_are_joined_through_the_trait() {
    fn join<'a>(to: &mut impl RecordedPaint<'a>, from: &'a PaintContext<'_>) {
        to.append(from);
        assert!(!has_lists(to));
        to.append_at(from, Point::new(7.0, 0.0));
        assert!(!has_lists(to));
        to.append_retained_at(from, Point::new(0.0, 9.0));
        assert!(has_lists(to));
    }
    let picture = Buffer::new(Size::new(2.0, 1.0));
    let paint = sample(&picture);
    let mut joined = PaintContext::new();
    join(&mut joined, &paint);
    let mut red = Vec::new();
    RecordedPaint::visit_commands(&joined, &mut |command, _| {
        if let PaintCommand::FillRoundedRect {
            rect,
            color: Color::RED,
            ..
        } = command
        {
            red.push(rect.origin);
        }
    });
    let at = |x, y| Point::new(AREA.origin.x + x, AREA.origin.y + y);
    assert_eq!(red, [at(0.0, 0.0), at(7.0, 0.0), at(0.0, 9.0)]);
}

#[test]
fn transformed_lists_and_extensions_are_recorded_through_the_trait() {
    fn record<'a>(paint: &mut impl RecordedPaint<'a>, picture: &Buffer) {
        let map = |scale, degrees| Affine::scale_rotate(scale, scale, degrees, Point::ZERO);
        paint.draw_transformed(map(1.0, 30.0), list(sample(picture)));
        paint.draw_transformed(map(0.0, 0.0), list(sample(picture)));
        let covers = PaintDependencies::new(PaintRegion::Rect(AREA), PaintRegion::Empty);
        paint.draw_extension_with_dependencies(AREA, Arc::new(1u32), covers);
        assert_eq!(paint.paint_dependencies(1000)[1..], [covers]);
        paint.draw_extension(AREA, Arc::new(2u32));
        let unknown = PaintDependencies::UNKNOWN;
        assert_eq!(paint.paint_dependencies(1000)[1..], [covers, unknown]);
    }
    let picture = Buffer::new(Size::new(2.0, 1.0));
    let mut paint = PaintContext::new();
    record(&mut paint, &picture);
    let flat = RecordedPaint::flattened(&paint);
    let origin = Point::ZERO;
    let tile = RecordedPaint::raster_tile_composite_context(&paint, origin, origin, 1000);
    // A list without an inverse is left out, a transformed one is never expanded.
    for paint in [&paint, &flat, &tile] {
        let mut visited = 0;
        RecordedPaint::visit_commands(paint, &mut |_, _| visited += 1);
        assert_eq!(visited, 3);
        assert!(matches!(
            RecordedPaint::commands(paint),
            [
                PaintCommand::DrawTransformed { .. },
                PaintCommand::Extension { .. },
                PaintCommand::Extension { .. },
            ]
        ));
    }
    // The content of an extension can change by itself.
    let again = || RecordedPaint::flattened(&paint);
    assert!(!RecordedPaint::same_recording(&again(), &list(again())));
}

/// A view with a render object of its own.
#[derive(Clone)]
struct Mark(Color);

struct MarkObject {
    color: Color,
    size: Size,
}

impl View for Mark {
    fn create_element(&self) -> Box<dyn Element> {
        let object = MarkObject {
            color: self.0,
            size: Size::ZERO,
        };
        Box::new(RenderElement::new(self.clone(), object))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ElementRenderObject for MarkObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::new(40.0, 30.0));
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        ctx.fill_path(drawing::path_rect(Rect::new(origin, self.size)), self.color);
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A renderer that notes the colors of the paths it was given.
struct Noting(Rc<RefCell<Vec<Color>>>);

impl PaintBackend for Noting {
    fn resize(&mut self, _size: Size, _scale_milli: u32) {}

    fn render<'a>(
        &'a mut self,
        context: &PaintContext<'_>,
        _background_color: Color,
        _logical_damage: Option<&[Rect]>,
        _physical_damage: Option<&[DamageRect]>,
    ) -> scarlet_ui::Result<BackendFrame<'a>> {
        RecordedPaint::visit_commands(context, &mut |command, _| {
            if let PaintCommand::FillPath { color, .. } = command {
                self.0.borrow_mut().push(*color);
            }
        });
        Ok(BackendFrame::External)
    }
}

fn pipeline() -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(Mark(Color::RED).create_element());
    pipeline.resize(Size::new(40.0, 30.0));
    pipeline
}

#[test]
fn a_host_presents_the_frames_of_a_pipeline() {
    let mut pipeline = pipeline();
    let PresentedFrame::Cpu { buffer, damage } = pipeline.render_for_present().unwrap() else {
        panic!("without a backend, the frame is a buffer");
    };
    // What a host hands on to its window.
    let _: Option<&[DamageRect]> = damage;
    assert_eq!((buffer.width(), buffer.height()), (40, 30));
    assert!(buffer.as_slice().contains(&Color::RED.to_bgra()));
}

#[test]
fn a_backend_gets_what_a_view_paints() {
    let colors = Rc::new(RefCell::new(Vec::new()));
    let mut pipeline = pipeline();
    pipeline.set_paint_backend(Box::new(Noting(colors.clone())));
    let frame = pipeline.render_for_present().unwrap();
    assert!(matches!(frame, PresentedFrame::External));
    assert_eq!(*colors.borrow(), [Color::RED]);

    let frame = pipeline.render_for_present().unwrap();
    assert!(matches!(frame, PresentedFrame::Idle));
    assert_eq!(colors.borrow().len(), 1);
}
