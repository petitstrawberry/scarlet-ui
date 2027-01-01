//! GPU pixels of scaled and rotated recordings, compared with the CPU renderer.
#![cfg(not(target_arch = "wasm32"))]
use scarlet_ui_core::backend::RecordedPaint;
use scarlet_ui_core::{
    buffer::Buffer,
    color::Color,
    geometry::{Affine, Offset, Point, Rect, Size},
    backend::{CpuPaintRenderer, DisplayList}, drawing::PaintContext,
};
use scarlet_ui_renderer_sgfx::SgfxPaintEncoder;
use sgfx_core::ir::{TextureFormat, TextureId};
use sgfx_backend_wgpu::{Context, Device, Resources};
use std::sync::Arc;

const SIDE: u32 = 200;

fn context() -> Option<Context> {
    static FONT: std::sync::Once = std::sync::Once::new();
    FONT.call_once(|| {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    });
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: true,
        ..Default::default()
    }))
    .or_else(|| pollster::block_on(instance.request_adapter(&Default::default())))
    .filter(|adapter| {
        adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::VIEW_FORMATS)
    });
    let device = adapter.and_then(|adapter| {
        pollster::block_on(adapter.request_device(&Default::default(), None)).ok()
    });
    if device.is_none() {
        assert!(
            std::env::var_os("SCARLET_REQUIRE_GPU_TESTS").is_none(),
            "GPU comparison requested but no usable WGPU adapter"
        );
        eprintln!("SKIP: no usable WGPU adapter; transformed pixels unverified");
    }
    device.map(|(device, queue)| Device::new(device, queue).create_context())
}

struct Target {
    context: Context,
    encoder: SgfxPaintEncoder,
    resources: Resources,
    texture: TextureId,
    scale: u32,
}

impl Target {
    fn new(context: &Context, scale: u32) -> Self {
        let side = SIDE * scale / 1000;
        let encoder = SgfxPaintEncoder::new(side, side, false).unwrap();
        let texture = encoder.target_texture(0).unwrap();
        let mut resources = context.create_resources(encoder.resource_table());
        let image = context
            .create_image(side, side, TextureFormat::Bgra8Unorm)
            .unwrap();
        resources.map_image(texture, image).unwrap();
        Self {
            context: context.clone(),
            encoder,
            resources,
            texture,
            scale,
        }
    }

    fn draw(&mut self, paint: &PaintContext<'_>, area: Option<(u32, u32, u32, u32)>) -> Vec<u8> {
        let side = SIDE * self.scale / 1000;
        self.draw_areas(paint, &[area.unwrap_or((0, 0, side, side))])
    }

    fn draw_areas(&mut self, paint: &PaintContext<'_>, areas: &[(u32, u32, u32, u32)]) -> Vec<u8> {
        self.encoder
            .encode_frame(
                &mut self.context.create_queue().executor(&mut self.resources),
                0,
                None,
                paint,
                Color::WHITE,
                self.scale,
                areas,
            )
            .unwrap();
        self.resources.read_texture(self.texture).unwrap()
    }
}

/// A 100 by 100 card with every kind of paint.
fn card() -> Arc<DisplayList> {
    let mut paint = PaintContext::new();
    paint.draw_rounded_rect_shadow(
        Rect::from_xywh(5., 5., 90., 90.),
        10.,
        Offset::new(0., 3.),
        8.,
        0.,
        Color::BLACK.with_opacity(0.4),
    );
    paint.fill_rounded_rect(
        Rect::from_xywh(5., 5., 90., 90.),
        10.,
        Color::rgb(0.85, 0.9, 1.),
    );
    paint.stroke_rounded_rect(
        Rect::from_xywh(5., 5., 90., 90.),
        10.,
        2.,
        Color::rgb(0.1, 0.3, 0.8),
    );
    paint.fill_vertical_gradient_rounded_rect(
        Rect::from_xywh(12., 12., 40., 20.),
        5.,
        Color::RED,
        Color::BLUE,
    );
    paint.draw_text(Point::new(12., 36.), "Rotate", Color::BLACK, 14.);
    let mut image = Buffer::new(Size::new(20., 20.));
    image.clear(Color::rgb(0., 0.6, 0.2));
    paint.draw_temporary_buffer(Rect::from_xywh(60., 12., 20., 20.), image);
    paint.push_clip(Rect::from_xywh(12., 56., 30., 14.));
    paint.fill_rect(
        Rect::from_xywh(0., 50., 100., 100.),
        Color::rgb(1., 0.6, 0.),
    );
    paint.pop_clip();
    paint.push_rounded_clip(Rect::from_xywh(50., 56., 36., 30.), 12.);
    paint.set_opacity(0.5);
    paint.fill_rect(Rect::from_xywh(50., 56., 36., 30.), Color::BLACK);
    paint.set_opacity(1.);
    paint.pop_clip();
    paint.stroke_rect(Rect::from_xywh(12., 76., 30., 12.), 1., Color::BLACK);
    paint.into_display_list()
}

fn scene(transform: Affine, list: &Arc<DisplayList>) -> PaintContext<'static> {
    let mut paint = PaintContext::new();
    paint.fill_rect(
        Rect::from_xywh(0., 90., 200., 20.),
        Color::rgb(0.8, 0.8, 0.8),
    );
    paint.push_rounded_clip(Rect::from_xywh(4., 4., 192., 192.), 30.);
    paint.draw_transformed(transform, Arc::clone(list));
    paint.pop_clip();
    paint.fill_rect(Rect::from_xywh(98., 0., 4., 12.), Color::BLACK);
    paint
}

fn placed(scale_x: f32, scale_y: f32, degrees: f32) -> Affine {
    Affine::scale_rotate(scale_x, scale_y, degrees, Point::new(50., 50.))
        .placed_at(Point::new(50., 50.))
}

fn difference(a: &[u8], b: &[u8]) -> (f32, u8) {
    assert_eq!(a.len(), b.len());
    let differences = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    let max = differences.clone().max().unwrap();
    let sum: u32 = differences.map(u32::from).sum();
    (sum as f32 / a.len() as f32, max)
}

fn cpu(paint: &PaintContext<'_>, scale: u32) -> Vec<u8> {
    let mut renderer =
        CpuPaintRenderer::new(Size::new(SIDE as f32, SIDE as f32), scale, Color::WHITE);
    renderer.execute(paint);
    renderer.buffer().data().to_vec()
}

#[test]
fn transformed_content_matches_the_cpu_renderer() {
    let Some(context) = context() else { return };
    let list = card();
    for scale in [1000, 1500, 2000] {
        let mut target = Target::new(&context, scale);
        for (index, transform) in [
            placed(1., 1., 0.01),
            placed(1., 1., 30.),
            placed(1.5, 1.5, 0.),
            placed(0.4, 0.4, -20.),
            placed(-1.3, 0.8, 100.),
            placed(3., 3., 45.),
        ]
        .into_iter()
        .enumerate()
        {
            let paint = scene(transform, &list);
            let (gpu, cpu) = (target.draw(&paint, None), cpu(&paint, scale));
            let (mean, _) = difference(&gpu, &cpu);
            assert!(mean < 0.75, "scale {scale}, case {index}: mean {mean}");
        }
    }
}

#[test]
fn partial_and_retained_frames_match_a_direct_one() {
    let Some(context) = context() else { return };
    let list = card();
    for scale in [1000, 1250, 2000] {
        let mut warm = Target::new(&context, scale);
        let mut direct = Target::new(&context, scale);
        for (index, transform) in [placed(1.4, 1.4, 25.), placed(0.7, 1.2, -70.)]
            .into_iter()
            .enumerate()
        {
            let paint = scene(transform, &list);
            let full = direct.draw(&paint, None);
            warm.draw(&paint, None);
            let part = 60 * scale / 1000;
            let partial = warm.draw(&paint, Some((part, part, part, part)));
            assert!(
                difference(&partial, &full).1 <= 2,
                "partial, scale {scale}, case {index}: {:?}",
                difference(&partial, &full)
            );
            // Below a scrolling page, which is cached in tiles.
            for y in [0., -3., -10.5] {
                let mut page = PaintContext::new();
                page.append(&paint);
                page.draw_text(Point::new(10., 180.), "page", Color::BLACK, 12.);
                let page =
                    page.into_cached_layer(Rect::from_xywh(0., 0., SIDE as f32, SIDE as f32));
                let mut frame = PaintContext::new();
                frame.draw_display_list(Point::new(0., y), page);
                warm.draw(&frame, None);
                let cached = warm.draw(&frame, None);
                let flat = direct.draw(&frame.flattened(), None);
                let (mean, max) = difference(&cached, &flat);
                assert!(
                    mean < 0.05,
                    "page at {y}, scale {scale}, case {index}: mean {mean}, max {max}"
                );
            }
        }
    }
}

#[test]
fn backdrop_filters_scale_with_their_recording() {
    let Some(context) = context() else { return };
    let glass = |rect: Rect, blur: f32, radius: f32| {
        let mut paint = PaintContext::new();
        paint.backdrop_filter_rounded_rect(rect, radius, blur, Color::WHITE.with_opacity(0.2));
        paint.into_display_list()
    };
    let stripes = || {
        let mut paint = PaintContext::new();
        for x in 0..10 {
            paint.fill_rect(Rect::from_xywh(x as f32 * 20., 0., 10., 200.), Color::RED);
        }
        paint
    };
    let mut target = Target::new(&context, 1000);
    let mut scaled = stripes();
    scaled.draw_transformed(
        Affine::scale_rotate(2., 2., 0., Point::ZERO),
        glass(Rect::from_xywh(20., 20., 60., 60.), 6., 8.),
    );
    let scaled = target.draw(&scaled, None);
    let mut direct = stripes();
    direct.draw_display_list(
        Point::ZERO,
        glass(Rect::from_xywh(40., 40., 120., 120.), 12., 16.),
    );
    assert_eq!(scaled, target.draw(&direct, None));
}

#[test]
fn canvases_follow_the_transform_and_its_opacity() {
    use scarlet_ui_core::view::View;
    use scarlet_ui_renderer_sgfx::{SgfxCanvas, SgfxCanvasFrame, SgfxCanvasHandle};
    let Some(context) = context() else { return };
    let canvas = SgfxCanvas::new(
        SgfxCanvasHandle::new(),
        80.,
        40.,
        Arc::new(SgfxCanvasFrame::new(1, Color::BLUE)),
    );
    let mut element = canvas.create_element();
    element.layout(scarlet_ui_core::element::LayoutConstraints::tight(80., 40.));
    let mut inner = PaintContext::new();
    element
        .render_object()
        .unwrap()
        .paint(&mut inner, Point::new(10., 30.));
    let inner = inner.into_display_list();
    let mut upright = PaintContext::new();
    upright.set_opacity(0.5);
    upright.append(inner.context());
    let mut turned = PaintContext::new();
    turned.set_opacity(0.5);
    turned.draw_transformed(placed(1.5, 1.5, 90.), Arc::clone(&inner));
    for scale in [1000, 2000] {
        let mut target = Target::new(&context, scale);
        let at = |pixels: &[u8], x: u32, y: u32| {
            let (x, y) = (x * scale / 1000, y * scale / 1000);
            let index = ((y * SIDE * scale / 1000 + x) * 4) as usize;
            [pixels[index + 2], pixels[index + 1], pixels[index]]
        };
        let color = at(&target.draw(&upright, None), 50, 50);
        assert_ne!(color, [255; 3]);
        let pixels = target.draw(&turned, None);
        // Drawn as 60 by 120 around the middle.
        for (x, y) in [(100, 100), (72, 42), (128, 158)] {
            assert_eq!(at(&pixels, x, y), color, "at {x},{y}, scale {scale}");
        }
        for (x, y) in [(67, 100), (133, 100), (100, 37), (100, 163)] {
            assert_eq!(at(&pixels, x, y), [255; 3], "at {x},{y}, scale {scale}");
        }
    }
}

#[test]
fn rotated_glass_keeps_its_rim() {
    let Some(context) = context() else { return };
    let draw = |blur: f32, tint: Color, degrees: f32| {
        let mut inner = PaintContext::new();
        inner.refractive_glass_rounded_rect(
            Rect::from_xywh(10., 20., 80., 60.),
            16.,
            blur,
            tint,
            1.,
        );
        let mut paint = PaintContext::new();
        paint.draw_transformed(placed(1.5, 1.5, degrees), inner.into_display_list());
        paint
    };
    let tint = Color::rgb(0.6, 0.7, 0.9);
    for scale in [1000, 2000] {
        let mut target = Target::new(&context, scale);
        for degrees in [90., 30.] {
            let paint = draw(6., tint.with_opacity(0.5), degrees);
            let gpu = target.draw(&paint, None);
            let software = cpu(&paint, scale);
            let (mean, _) = difference(&gpu, &software);
            assert!(mean < 0.6, "scale {scale}, {degrees} degrees: mean {mean}");
            // Nothing is behind it to blur, but it has more than one color.
            let mut plain = PaintContext::new();
            let mut inner = PaintContext::new();
            inner.fill_rounded_rect(Rect::from_xywh(10., 20., 80., 60.), 16., tint);
            plain.draw_transformed(placed(1.5, 1.5, degrees), inner.into_display_list());
            assert!(difference(&gpu, &target.draw(&plain, None)).1 > 25);
            assert!(difference(&software, &cpu(&plain, scale)).1 > 25);
        }
    }
}

/// Enough text for a mesh with its own vertex buffer.
fn paragraph(line: &str) -> Arc<DisplayList> {
    let mut paint = PaintContext::new();
    paint.fill_rounded_rect(
        Rect::from_xywh(0., 0., 100., 100.),
        12.,
        Color::rgb(0.9, 0.95, 0.8),
    );
    for row in 0..12 {
        paint.draw_text(Point::new(4., 4. + row as f32 * 8.), line, Color::BLACK, 7.);
    }
    paint.into_display_list()
}

#[test]
fn an_animation_draws_the_same_pixels_as_its_single_frames() {
    let Some(context) = context() else { return };
    let lists = [
        card(),
        paragraph("The quick brown fox jumps"),
        paragraph("over the lazy dog 0123456"),
    ];
    for scale in [1000, 2000] {
        let mut animated = Target::new(&context, scale);
        for frame in 0..12 {
            let step = frame as f32;
            let mut paint = PaintContext::new();
            paint.fill_rect(Rect::from_xywh(0., 90., 200., 20.), Color::RED);
            for (index, list) in lists.iter().chain(&lists[1..2]).enumerate() {
                let around = Point::new(50. + index as f32 * 25., 50. + step);
                paint.set_opacity(1. - step * 0.05 * index as f32);
                paint.draw_transformed(
                    Affine::scale_rotate(
                        0.5 + step * 0.04,
                        0.6 + step * 0.06,
                        step * 9. + 4.,
                        Point::new(50., 50.),
                    )
                    .placed_at(around),
                    Arc::clone(list),
                );
            }
            let kept = animated.draw(&paint, None);
            let single = Target::new(&context, scale).draw(&paint, None);
            let (mean, max) = difference(&kept, &single);
            // The GPU and the CPU round mapped positions differently.
            assert!(
                mean < 0.02 && max <= 24,
                "scale {scale}, frame {frame}: mean {mean}, max {max}"
            );
        }
    }
}

#[test]
fn clips_inside_a_rotation_have_soft_edges() {
    let Some(context) = context() else { return };
    let clipped = |radius: f32| {
        let mut paint = PaintContext::new();
        paint.push_rounded_clip(Rect::from_xywh(20., 20., 60., 60.), radius);
        paint.fill_rect(Rect::from_xywh(0., 0., 100., 100.), Color::BLACK);
        paint.pop_clip();
        paint.into_display_list()
    };
    let filled = |radius: f32| {
        let mut paint = PaintContext::new();
        paint.fill_rounded_rect(Rect::from_xywh(20., 20., 60., 60.), radius, Color::BLACK);
        paint.into_display_list()
    };
    let mut target = Target::new(&context, 1000);
    for radius in [0., 16.] {
        for degrees in [0.01, 12., 45.] {
            let mut draw = |list| {
                let mut paint = PaintContext::new();
                paint.draw_transformed(placed(1.5, 1.5, degrees), list);
                target.draw(&paint, None)
            };
            // The edge of a clip looks like the edge of a shape.
            let (mean, max) = difference(&draw(clipped(radius)), &draw(filled(radius)));
            assert!(
                mean < 0.1 && max <= 40,
                "radius {radius}, {degrees} degrees: mean {mean}, max {max}"
            );
        }
    }
}

/// A fading and moving group between content that stays.
fn faded(opacity: f32, x: f32, list: &Arc<DisplayList>) -> Arc<DisplayList> {
    let mut group = PaintContext::new();
    if opacity != 1.0 {
        group.set_opacity(opacity);
    }
    group.draw_display_list(Point::new(x, 60.), list.clone());
    if opacity != 1.0 {
        group.set_opacity(1.0);
    }
    let mut row = PaintContext::new();
    row.fill_rounded_rect(Rect::from_xywh(4., 4., 180., 24.), 6., Color::BLUE);
    row.draw_text(Point::new(10., 8.), "Stays", Color::WHITE, 13.);
    let row = row.into_display_list();
    let mut scene = PaintContext::new();
    scene.draw_display_list(Point::ZERO, row.clone());
    scene.draw_display_list(Point::new(0., 90.), row.clone());
    scene.draw_display_list(Point::ZERO, group.into_display_list());
    scene.draw_display_list(Point::new(0., 165.), row);
    scene.into_display_list()
}

#[test]
fn repainting_the_damage_of_a_fade_matches_a_full_frame() {
    let Some(context) = context() else { return };
    let mut tile = PaintContext::new();
    tile.draw_rounded_rect_shadow(
        Rect::from_xywh(5., 5., 90., 40.),
        10.,
        Offset::new(0., 3.),
        8.,
        0.,
        Color::BLACK.with_opacity(0.4),
    );
    tile.fill_rounded_rect(Rect::from_xywh(5., 5., 90., 40.), 10., Color::GREEN);
    tile.push_rounded_clip(Rect::from_xywh(10., 10., 60., 25.), 8.);
    tile.fill_rect(Rect::from_xywh(0., 0., 80., 40.), Color::YELLOW);
    tile.draw_text(Point::new(12., 14.), "Fades", Color::BLACK, 14.);
    tile.pop_clip();
    let list = tile.into_display_list();
    let steps = [
        (0.85, 10.),
        (0.85, 14.),
        (0.85, 60.),
        (0.4, 60.),
        (1.0, 60.),
        (0.2, 30.),
    ];
    for scale in [1000, 1500] {
        let mut partial = Target::new(&context, scale);
        let mut full = Target::new(&context, scale);
        let viewport = Rect::from_xywh(0., 0., SIDE as f32, SIDE as f32);
        let factor = scale as f32 / 1000.;
        let mut last: Option<Arc<DisplayList>> = None;
        for (step, (opacity, x)) in steps.into_iter().enumerate() {
            let scene = faded(opacity, x, &list);
            let pixels = if let Some(last) = &last {
                let damage = scene.damage_since(last, scale).expect("known damage");
                let damage = scene.context().dependent_damage(&damage, viewport, scale);
                let bounds = damage
                    .into_iter()
                    .reduce(|a, b| {
                        let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
                        let right = a.right().max(b.right());
                        Rect::from_xywh(left, top, right - left, a.bottom().max(b.bottom()) - top)
                    })
                    .unwrap();
                assert!(
                    bounds.top() > 30.,
                    "the first row is left alone: {bounds:?}"
                );
                let (left, top) = (bounds.left() * factor, bounds.top() * factor);
                let (left, top) = (left.floor() as u32, top.floor() as u32);
                let side = SIDE * scale / 1000;
                let right = ((bounds.right() * factor).ceil() as u32).min(side);
                let bottom = ((bounds.bottom() * factor).ceil() as u32).min(side);
                partial.draw(
                    scene.context(),
                    Some((left, top, right - left, bottom - top)),
                )
            } else {
                partial.draw(scene.context(), None)
            };
            let expected = full.draw(scene.context(), None);
            let side = (SIDE * scale / 1000) as usize;
            let differing = (0..side * side)
                .filter_map(|index| {
                    let at = index * 4..index * 4 + 4;
                    let difference = pixels[at.clone()]
                        .iter()
                        .zip(&expected[at])
                        .map(|(a, b)| a.abs_diff(*b))
                        .max()?;
                    // Recordings that are replayed round soft edges differently.
                    (difference > 1).then_some((index % side, index / side, difference))
                })
                .collect::<Vec<_>>();
            assert_eq!(differing, [], "step {step} at {scale}");
            last = Some(scene);
        }
    }
}

/// Two materials over one another, with content behind, between and above them.
fn glazed(radius: f32, blur: f32, places: &[Point; 3]) -> Arc<DisplayList> {
    let mut scene = PaintContext::new();
    for i in 0..20 {
        let color = if i % 2 == 0 {
            Color::BLUE
        } else {
            Color::YELLOW
        };
        scene.fill_rect(Rect::from_xywh(i as f32 * 10., 0., 10., 200.), color);
        let row = Rect::from_xywh(0., i as f32 * 10. + 3., 200., 2.);
        scene.fill_rect(row, Color::BLACK);
    }
    let item = |scene: &mut PaintContext<'_>, place: Point| {
        scene.fill_rect(Rect::new(place, Size::new(14., 9.)), Color::RED);
    };
    let tint = Color::WHITE.with_opacity(0.3);
    item(&mut scene, places[0]);
    let first = Rect::from_xywh(6., 8., 180., 170.);
    scene.refractive_glass_rounded_rect(first, radius, blur, tint, 1.);
    item(&mut scene, places[1]);
    let second = Rect::from_xywh(50., 40., 140., 90.);
    scene.refractive_glass_rounded_rect(second, radius, blur, tint, 1.);
    item(&mut scene, places[2]);
    scene.into_display_list()
}

#[test]
fn repairing_a_part_of_glass_matches_a_full_frame() {
    let Some(context) = context() else { return };
    let mut seed = 5u32;
    let mut random = |limit: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % limit
    };
    let viewport = Rect::from_xywh(0., 0., SIDE as f32, SIDE as f32);
    for (analytic, scale, radius, blur) in [
        (true, 1000, 8., 1.2),
        (true, 1500, 30., 6.),
        (true, 2000, 0., 3.),
        (false, 1000, 8., 1.2),
        (false, 1500, 30., 6.),
        (false, 2000, 0., 3.),
    ] {
        let mut targets = [Target::new(&context, scale), Target::new(&context, scale)];
        for target in &mut targets {
            target.encoder.set_analytic_glass(analytic);
        }
        let [partial, full] = &mut targets;
        let factor = scale as f32 / 1000.;
        let side = SIDE * scale / 1000;
        let mut places = [Point::new(20., 20.); 3];
        let mut last = glazed(radius, blur, &places);
        partial.draw(last.context(), None);
        for step in 0..24 {
            let place = Point::new(random(190) as f32, random(190) as f32);
            places[step % 3] = place;
            let scene = glazed(radius, blur, &places);
            let changes = scene.damage_since(&last, scale).expect("known damage");
            // A host may leave it to the encoder what else a change reaches.
            let damage = match step % 2 {
                0 => scene.context().dependent_damage(&changes, viewport, scale),
                _ => changes,
            };
            let areas = damage
                .iter()
                .filter_map(|rect| {
                    let left = (rect.left() * factor).floor().max(0.) as u32;
                    let top = (rect.top() * factor).floor().max(0.) as u32;
                    let right = ((rect.right() * factor).ceil() as u32).min(side);
                    let bottom = ((rect.bottom() * factor).ceil() as u32).min(side);
                    (right > left && bottom > top).then(|| (left, top, right - left, bottom - top))
                })
                .collect::<Vec<_>>();
            let pixels = partial.draw_areas(scene.context(), &areas);
            let expected = full.draw(scene.context(), None);
            let differing = (pixels.chunks(4).zip(expected.chunks(4)))
                .enumerate()
                .filter(|(_, (a, b))| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1))
                .map(|(i, (a, b))| (i as u32 % side, i as u32 / side, a.to_vec(), b.to_vec()))
                .collect::<Vec<_>>();
            assert!(
                differing.is_empty(),
                "analytic {analytic}, scale {scale}, step {step}: {} pixels, first {:?}",
                differing.len(),
                differing[0]
            );
            last = scene;
        }
    }
}

/// Free shapes and lines, with translucent ones that bend and cross.
fn drawing() -> Arc<DisplayList> {
    let points = |list: &[(f32, f32)]| -> Vec<Point> {
        list.iter().map(|&(x, y)| Point::new(x, y)).collect()
    };
    let mut paint = PaintContext::new();
    paint.fill_circle(Point::new(20.3, 20.7), 14.2, Color::BLACK);
    paint.fill_path(
        points(&[(40., 5.), (70., 12.), (52., 18.), (60., 38.), (38., 30.)]),
        Color::BLUE,
    );
    // Crosses itself, so that its middle is open.
    paint.fill_path(
        points(&[(84., 4.), (93., 36.), (70., 15.), (98., 14.), (74., 36.)]),
        Color::RED,
    );
    paint.stroke_line(
        points(&[(8., 60.), (25., 90.), (42., 46.), (45., 92.)]),
        6.,
        Color::BLACK.with_opacity(0.5),
    );
    paint.stroke_arc(
        Point::new(72., 68.),
        18.,
        2.4,
        4.6,
        5.,
        Color::rgb(0., 0.5, 0.2).with_opacity(0.6),
    );
    paint.draw_line(Point::new(5., 97.), Point::new(95., 92.), 1., Color::BLACK);
    paint.into_display_list()
}

#[test]
fn drawings_have_soft_edges_and_even_strokes() {
    let Some(context) = context() else { return };
    let mut target = Target::new(&context, 1000);
    let gray = |paint: &PaintContext<'_>, target: &mut Target| -> Vec<u8> {
        let pixels = target.draw(paint, None);
        pixels.chunks(4).map(|pixel| pixel[0]).collect()
    };
    let mut circle = PaintContext::new();
    circle.fill_circle(Point::new(100., 100.), 60., Color::BLACK);
    let mut line = PaintContext::new();
    line.draw_line(
        Point::new(20., 30.),
        Point::new(180., 90.),
        3.,
        Color::BLACK,
    );
    for (name, paint) in [("circle", circle), ("line", line)] {
        let pixels = gray(&paint, &mut target);
        let between = pixels.iter().filter(|&&value| value > 20 && value < 235);
        assert!(between.count() > 100, "{name}");
    }
    let mut bent = PaintContext::new();
    bent.stroke_line(
        vec![
            Point::new(30., 30.),
            Point::new(160., 60.),
            Point::new(40., 150.),
            Point::new(120., 20.),
        ],
        12.,
        Color::BLACK.with_opacity(0.5),
    );
    let pixels = gray(&bent, &mut target);
    let darkest = *pixels.iter().min().unwrap();
    assert!(darkest.abs_diff(128) <= 1, "{darkest}");
    let even = pixels.iter().filter(|&&value| value.abs_diff(darkest) <= 1);
    assert!(even.count() > 3500);
}

#[test]
fn drawings_match_the_cpu_renderer_and_their_parts() {
    let Some(context) = context() else { return };
    let list = drawing();
    for scale in [1000, 1500, 2000] {
        let mut target = Target::new(&context, scale);
        for (index, transform) in [
            None,
            Some(placed(1., 1., 30.)),
            Some(placed(1.7, 1.7, -75.)),
            Some(placed(0.4, 0.4, 10.)),
            Some(placed(-1.3, 0.8, 100.)),
        ]
        .into_iter()
        .enumerate()
        {
            let paint = match transform {
                Some(transform) => scene(transform, &list),
                None => {
                    let mut paint = PaintContext::new();
                    paint.push_rounded_clip(Rect::from_xywh(0., 0., 180., 180.), 40.);
                    paint.draw_display_list(Point::new(60.3, 50.6), Arc::clone(&list));
                    paint.pop_clip();
                    paint
                }
            };
            let full = target.draw(&paint, None);
            let (mean, most) = difference(&full, &cpu(&paint, scale));
            println!("scale {scale}, case {index}: mean {mean}, most {most}");
            assert!(
                mean < if index == 0 { 0.2 } else { 1. },
                "scale {scale}, case {index}: mean {mean}"
            );
            // Repainting a part of the frame leaves no trace at its border.
            let part = 73 * scale / 1000;
            for area in [(part, part, part, part), (0, 0, part, 2 * part)] {
                let partial = target.draw(&paint, Some(area));
                let (_, most) = difference(&partial, &full);
                assert!(most <= 2, "scale {scale}, case {index}, {area:?}: {most}");
            }
        }
    }
}

#[test]
fn moving_drawings_leave_nothing_behind() {
    let Some(context) = context() else { return };
    let list = drawing();
    let frame = |step: usize| {
        let mut paint = PaintContext::new();
        let origin = Point::new(10. + 3.3 * step as f32, 20. + 2.7 * step as f32);
        paint.draw_display_list(origin, Arc::clone(&list));
        paint.flattened().into_display_list()
    };
    for scale in [1000, 1500] {
        let mut warm = Target::new(&context, scale);
        let mut direct = Target::new(&context, scale);
        let mut last = frame(0);
        warm.draw(last.context(), None);
        for step in 1..5 {
            let next = frame(step);
            let factor = scale as f32 / 1000.;
            let side = SIDE * scale / 1000;
            let areas: Vec<_> = next
                .damage_since(&last, scale)
                .expect("known damage")
                .iter()
                .map(|area| {
                    let low = |v: f32| (v * factor).floor().max(0.) as u32;
                    let high = |v: f32| ((v * factor).ceil() as u32).min(side);
                    let (x, y) = (low(area.left()), low(area.top()));
                    (x, y, high(area.right()) - x, high(area.bottom()) - y)
                })
                .collect();
            let moved = warm.draw_areas(next.context(), &areas);
            let (_, most) = difference(&moved, &direct.draw(next.context(), None));
            assert!(most <= 2, "scale {scale}, step {step}: {most}");
            last = next;
        }
    }
}
