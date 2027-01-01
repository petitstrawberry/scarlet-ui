//! Headless execution/readback coverage for the portable fixed-pipeline blur.
#![cfg(not(target_arch = "wasm32"))]
use scarlet_ui_core::backend::RecordedPaint;
use scarlet_ui_core::{color::Color, geometry::Rect, drawing::PaintContext};
use scarlet_ui_renderer_sgfx::SgfxPaintEncoder;
use sgfx_core::ir::TextureFormat;
use sgfx_backend_wgpu::{Context, Device};
use std::time::Instant;

fn context() -> Option<Context> {
    // Parallel GPU fixtures must not change the global font after another
    // fixture has retained text pixels. Install one deterministic font first.
    static FONT: std::sync::Once = std::sync::Once::new();
    FONT.call_once(|| {
        scarlet_ui_core::graphics::set_default_font(include_bytes!(
            "../../../examples/web-counter/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    });
    let context = try_context();
    if context.is_none() {
        assert!(
            std::env::var_os("SCARLET_REQUIRE_GPU_TESTS").is_none(),
            "GPU comparison requested but no usable WGPU adapter"
        );
        eprintln!("SKIP: no usable WGPU adapter; backdrop GPU pixels unverified");
    }
    context
}

fn try_context() -> Option<Context> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: true,
        ..Default::default()
    }))
    .or_else(|| pollster::block_on(instance.request_adapter(&Default::default())))?;
    eprintln!("backdrop pixel-test adapter: {:?}", adapter.get_info());
    if !adapter
        .get_downlevel_capabilities()
        .flags
        .contains(wgpu::DownlevelFlags::VIEW_FORMATS)
    {
        eprintln!("SKIP: adapter lacks VIEW_FORMATS required by the existing SGFX backend");
        return None;
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).ok()?;
    Some(Device::new(device, queue).create_context())
}

fn scene(edge: f32, transparent: bool) -> PaintContext<'static> {
    let mut paint = PaintContext::new();
    paint.fill_rounded_rect(
        Rect::from_xywh(0., 0., edge, 96.),
        0.,
        if transparent {
            Color::rgba(1., 0., 0., 0.5)
        } else {
            Color::WHITE
        },
    );
    paint.push_rounded_clip(Rect::from_xywh(16., 16., 96., 64.), 8.);
    paint.backdrop_filter_rounded_rect(
        Rect::from_xywh(16., 16., 96., 64.),
        8.,
        12.,
        Color::rgba(0., 0., 0., 0.),
    );
    paint.pop_clip();
    // Later foreground must not be sampled or softened.
    paint.fill_rounded_rect(
        Rect::from_xywh(90., 28., 2., 40.),
        0.,
        Color::rgb(0., 1., 0.),
    );
    paint
}
fn rgba(bytes: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [bytes[at + 2], bytes[at + 1], bytes[at], bytes[at + 3]]
}

#[derive(Debug)]
struct PixelDifference {
    max: u8,
    mean: f64,
    alpha_max: u8,
    channels_over_two: usize,
}

impl PixelDifference {
    fn between(actual: &[u8], expected: &[u8]) -> Self {
        assert_eq!(actual.len(), expected.len());
        assert!(!actual.is_empty() && actual.len() % 4 == 0);
        let mut result = Self {
            max: 0,
            mean: 0.,
            alpha_max: 0,
            channels_over_two: 0,
        };
        let mut total = 0_u64;
        for (index, (a, b)) in actual.iter().zip(expected).enumerate() {
            let error = a.abs_diff(*b);
            result.max = result.max.max(error);
            total += u64::from(error);
            result.channels_over_two += usize::from(error > 2);
            if index % 4 == 3 {
                result.alpha_max = result.alpha_max.max(error);
            }
        }
        // Mean absolute error in 8-bit channel units, including alpha.
        result.mean = total as f64 / actual.len() as f64;
        result
    }

    fn within_retained_budget(&self, portable_glass: bool) -> bool {
        // Fixed-pipeline glass accumulates each blur tap into UNORM8 scratch.
        // Tile and window textures have different dimensions/UV interpolation;
        // DX12 can round a few channels one unit farther apart after both passes.
        // Keep analytic/no-glass coverage strict and reject widespread changes
        // or larger alpha errors instead of allowing a larger per-channel error alone.
        let max = if portable_glass { 3 } else { 2 };
        self.max <= max && self.mean <= 0.05 && self.alpha_max <= 2
    }
}

#[test]
fn retained_pixel_budget_only_allows_sparse_portable_blur_rounding() {
    let expected = vec![128; 400];
    let mut actual = expected.clone();
    actual[0] += 3;
    let sparse = PixelDifference::between(&actual, &expected);
    assert!(sparse.within_retained_budget(true));
    assert!(!sparse.within_retained_budget(false));
    actual[0] += 1;
    assert!(!PixelDifference::between(&actual, &expected).within_retained_budget(true));
    actual.copy_from_slice(&expected);
    for pixel in actual.chunks_exact_mut(4) {
        pixel[0] += 1;
    }
    assert!(!PixelDifference::between(&actual, &expected).within_retained_budget(true));
    actual.copy_from_slice(&expected);
    actual[3] += 1;
    assert!(PixelDifference::between(&actual, &expected).within_retained_budget(true));
    actual[3] += 2;
    assert!(!PixelDifference::between(&actual, &expected).within_retained_budget(true));
    assert!(PixelDifference::between(&expected, &expected).within_retained_budget(false));
}

#[test]
fn fractional_text_mesh_replay_matches_full_frames_at_all_output_scales() {
    use scarlet_ui_core::{geometry::Point, graphics::FontStack};
    use std::sync::Arc;
    let Some(context) = context() else { return };
    let font = Arc::new(
        FontStack::new(include_bytes!(
            "../../scarlet-ui-core/src/testing/fonts/metrics-primary.ttf"
        ))
        .unwrap()
        .with_fallback(include_bytes!(
            "../../scarlet-ui-core/src/testing/fonts/metrics-fallback.ttf"
        ))
        .unwrap(),
    );
    let queue = context.create_queue();
    for scale in [1000, 1250, 2000, 3000] {
        let (width, height) = (240 * scale / 1000, 100 * scale / 1000);
        let mut encoders = [
            SgfxPaintEncoder::new(width, height, false).unwrap(),
            SgfxPaintEncoder::new(width, height, false).unwrap(),
        ];
        let targets = encoders.each_ref().map(|e| e.target_texture(0).unwrap());
        let mut resources = encoders
            .each_ref()
            .map(|e| context.create_resources(e.resource_table()));
        for (resource, target) in resources.iter_mut().zip(targets) {
            resource
                .map_image(
                    target,
                    context
                        .create_image(width, height, TextureFormat::Bgra8Unorm)
                        .unwrap(),
                )
                .unwrap();
        }
        let mut text = PaintContext::new();
        text.draw_text(Point::new(6.5, 9.5), "Overview", Color::BLACK, 14.);
        text.draw_text_with_font_stack(
            Point::new(100.25, 9.5),
            "日☃",
            Color::BLACK,
            14.,
            font.clone(),
        );
        let list = text.into_display_list();
        for origin in [
            Point::ZERO,
            Point::new(10.25, 20.25),
            Point::new(-10.75, -2.5),
            Point::new(-20.5, -10.25),
            Point::new(0.25, 0.75),
        ] {
            let mut frame = PaintContext::new();
            frame.draw_display_list(origin, list.clone());
            let flat = frame.flattened();
            for mode in 0..2 {
                encoders[mode]
                    .encode_frame(
                        &mut queue.executor(&mut resources[mode]),
                        0,
                        None,
                        if mode == 0 { &frame } else { &flat },
                        Color::WHITE,
                        scale,
                        &[(0, 0, width, height)],
                    )
                    .unwrap();
            }
            let retained = resources[0].read_texture(targets[0]).unwrap();
            let direct = resources[1].read_texture(targets[1]).unwrap();
            let max = retained
                .iter()
                .zip(&direct)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(max <= 1, "scale={scale} origin={origin:?} max={max}");
        }
    }
}

#[test]
fn clipped_fractional_text_mesh_replay_matches_full_frames_at_all_output_scales() {
    use scarlet_ui_core::{geometry::Point, graphics::FontStack};
    use std::sync::Arc;
    let Some(context) = context() else { return };
    let font = Arc::new(
        FontStack::new(include_bytes!(
            "../../scarlet-ui-core/src/testing/fonts/metrics-primary.ttf"
        ))
        .unwrap()
        .with_fallback(include_bytes!(
            "../../scarlet-ui-core/src/testing/fonts/metrics-fallback.ttf"
        ))
        .unwrap(),
    );
    let queue = context.create_queue();
    for scale in [1000, 1250, 2000, 3000] {
        let (width, height) = (240 * scale / 1000, 100 * scale / 1000);
        let mut encoders = [
            SgfxPaintEncoder::new(width, height, false).unwrap(),
            SgfxPaintEncoder::new(width, height, false).unwrap(),
        ];
        let targets = encoders.each_ref().map(|e| e.target_texture(0).unwrap());
        let mut resources = encoders
            .each_ref()
            .map(|e| context.create_resources(e.resource_table()));
        for (resource, target) in resources.iter_mut().zip(targets) {
            resource
                .map_image(
                    target,
                    context
                        .create_image(width, height, TextureFormat::Bgra8Unorm)
                        .unwrap(),
                )
                .unwrap();
        }
        let mut text = PaintContext::new();
        text.push_clip(Rect::from_xywh(4., 12., 148., 12.));
        text.draw_text(Point::new(6.5, 9.5), "Overview", Color::BLACK, 14.);
        text.draw_text_with_font_stack(
            Point::new(100.25, 9.5),
            "日☃",
            Color::BLACK,
            14.,
            font.clone(),
        );
        text.pop_clip();
        let list = text.into_display_list();
        for origin in [
            Point::ZERO,
            Point::new(8., 12.),
            Point::new(-8., -12.),
            Point::new(10.25, 20.25),
            Point::new(-10.75, -2.5),
            Point::new(-20.5, -10.25),
            Point::new(0.25, 0.75),
        ] {
            let mut frame = PaintContext::new();
            frame.draw_display_list(origin, list.clone());
            let flat = frame.flattened();
            for mode in 0..2 {
                encoders[mode]
                    .encode_frame(
                        &mut queue.executor(&mut resources[mode]),
                        0,
                        None,
                        if mode == 0 { &frame } else { &flat },
                        Color::WHITE,
                        scale,
                        &[(0, 0, width, height)],
                    )
                    .unwrap();
            }
            let retained = resources[0].read_texture(targets[0]).unwrap();
            let direct = resources[1].read_texture(targets[1]).unwrap();
            let max = retained
                .iter()
                .zip(&direct)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(max <= 1, "scale={scale} origin={origin:?} max={max}");
        }
    }
}

#[test]
fn real_backdrop_pixels_clips_foreground_updates_and_alpha_at_1x_2x() {
    let Some(context) = context() else {
        return;
    };
    for scale in [1, 2] {
        let (width, height) = (128 * scale, 96 * scale);
        let mut renderer = SgfxPaintEncoder::new(width, height, false).unwrap();
        renderer.set_analytic_glass(true);
        let target = renderer.target_texture(0).unwrap();
        let mut resources = context.create_resources(renderer.resource_table());
        let image = context
            .create_image(width, height, TextureFormat::Bgra8Unorm)
            .unwrap();
        resources.map_image(target, image).unwrap();
        let queue = context.create_queue();
        let mut render = |paint: &PaintContext<'_>, background: Color| {
            renderer
                .encode_frame(
                    &mut queue.executor(&mut resources),
                    0,
                    None,
                    paint,
                    background,
                    scale * 1000,
                    &[(40 * scale, 40 * scale, scale, scale)],
                )
                .unwrap();
            assert_eq!(renderer.backdrop_fallback_count(), 0);
            resources.read_texture(target).unwrap()
        };
        let started = Instant::now();
        let pixels = render(&scene(64., false), Color::BLACK);
        let cold = started.elapsed();
        let p = |x, y| rgba(&pixels, width, x * scale, y * scale);
        assert!(
            p(61, 45)[0] > 100 && p(61, 45)[0] < 245,
            "edge should be blurred: {:?}",
            p(61, 45)
        );
        assert_eq!(
            p(10, 45),
            [255, 255, 255, 255],
            "outside material is unchanged"
        );
        assert_eq!(p(90, 45), [0, 255, 0, 255], "foreground remains sharp");
        assert_eq!(p(92, 45), [0, 0, 0, 255], "foreground does not bleed");
        assert_eq!(
            p(16, 16),
            [255, 255, 255, 255],
            "rounded corner preserves backdrop"
        );
        let updated = render(&scene(40., false), Color::BLACK);
        assert!(
            rgba(&updated, width, 61 * scale, 45 * scale)[0] < 8,
            "blur must sample current frame, not retained pixels"
        );
        let alpha = render(&scene(64., true), Color::TRANSPARENT);
        let red = rgba(&alpha, width, 40 * scale, 45 * scale);
        assert!(
            (red[0] as i32 - 128).abs() <= 5 && (red[3] as i32 - 128).abs() <= 5,
            "premultiplied backdrop must not darken again: {red:?}"
        );
        assert_eq!(red[1], 0);
        assert_eq!(red[2], 0);

        let mut translucent = PaintContext::new();
        translucent.fill_rounded_rect(
            Rect::from_xywh(0., 0., 128., 96.),
            0.,
            Color::rgba(1., 0., 0., 0.5),
        );
        translucent.set_opacity(0.5);
        translucent.backdrop_filter_rounded_rect(
            Rect::from_xywh(16., 16., 96., 64.),
            8.,
            12.,
            Color::rgba(0., 0., 1., 0.25),
        );
        let tinted = render(&translucent, Color::TRANSPARENT);
        let tinted = rgba(&tinted, width, 64 * scale, 48 * scale);
        for (actual, expected) in tinted.into_iter().zip([112, 0, 32, 143]) {
            assert!(
                (actual as i32 - expected).abs() <= 5,
                "tint and opacity must compose in premultiplied space: {tinted:?}"
            );
        }

        let mut overlap = PaintContext::new();
        overlap.backdrop_filter_rounded_rect(
            Rect::from_xywh(16., 16., 96., 64.),
            8.,
            12.,
            Color::rgba(1., 0., 0., 0.5),
        );
        overlap.backdrop_filter_rounded_rect(
            Rect::from_xywh(40., 20., 60., 56.),
            8.,
            12.,
            Color::rgba(0., 0., 1., 0.5),
        );
        let overlap = render(&overlap, Color::WHITE);
        let overlap = rgba(&overlap, width, 70 * scale, 48 * scale);
        for (actual, expected) in overlap.into_iter().zip([128, 64, 191, 255]) {
            assert!(
                (actual as i32 - expected).abs() <= 5,
                "second material must sample the first material: {overlap:?}"
            );
        }
        let started = Instant::now();
        for _ in 0..6 {
            render(&scene(64., false), Color::BLACK);
        }
        eprintln!(
            "backdrop {scale}x: cold {:?}; warm frame+readback average {:?}",
            cold,
            started.elapsed() / 6
        );
    }
}

#[test]
fn refractive_edges_bend_live_pixels_keep_centers_and_foreground_stable() {
    use scarlet_ui_core::{geometry::Size, backend::CpuPaintRenderer};
    let Some(context) = context() else {
        return;
    };
    for scale in [1, 2] {
        let (width, height) = (128 * scale, 96 * scale);
        let mut renderer = SgfxPaintEncoder::new(width, height, false).unwrap();
        renderer.set_analytic_glass(true);
        let target = renderer.target_texture(0).unwrap();
        let mut resources = context.create_resources(renderer.resource_table());
        resources
            .map_image(
                target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        let queue = context.create_queue();
        let scene = |strength, edge| {
            let mut p = PaintContext::new();
            p.fill_rect(Rect::from_xywh(0., 0., 128., edge), Color::WHITE);
            p.refractive_glass_rounded_rect(
                Rect::from_xywh(16., 16., 96., 64.),
                12.,
                3.,
                Color::rgba(1., 1., 1., 0.1),
                strength,
            );
            p.fill_rect(Rect::from_xywh(90., 28., 2., 40.), Color::rgb(0., 1., 0.));
            p
        };
        let mut render = |paint: &PaintContext<'_>| {
            renderer
                .encode_frame(
                    &mut queue.executor(&mut resources),
                    0,
                    None,
                    paint,
                    Color::BLACK,
                    scale * 1000,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            resources.read_texture(target).unwrap()
        };
        let frosted = render(&scene(0., 20.));
        let optical = render(&scene(1., 20.));
        let at = |bytes: &[u8], x, y| rgba(bytes, width, x * scale, y * scale);
        assert!(
            at(&optical, 64, 18)[0] + 20 < at(&frosted, 64, 18)[0],
            "refraction must move the backdrop, not just tint it"
        );
        assert_eq!(at(&optical, 64, 48), at(&frosted, 64, 48), "flat center");
        assert_eq!(
            at(&optical, 90, 45),
            [0, 255, 0, 255],
            "foreground remains sharp"
        );
        assert_eq!(at(&optical, 8, 18), [255; 4], "outside material");
        let updated = render(&scene(1., 26.));
        assert!(
            at(&updated, 64, 18)[0] > at(&optical, 64, 18)[0] + 20,
            "samples current backdrop"
        );
        let mut cpu = CpuPaintRenderer::new(Size::new(128., 96.), scale * 1000, Color::BLACK);
        cpu.execute(&scene(1., 20.));
        let cpu: Vec<u8> = cpu
            .buffer()
            .as_slice()
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect();
        for (x, y) in [(64, 18), (64, 48), (90, 45)] {
            for (a, b) in at(&cpu, x, y).into_iter().zip(at(&optical, x, y)) {
                assert!(
                    a.abs_diff(b) <= 24,
                    "CPU/GPU optical mismatch at {x},{y}: {a} vs {b}"
                );
            }
        }
        let started = Instant::now();
        for _ in 0..6 {
            render(&scene(1., 20.));
        }
        eprintln!(
            "refractive {scale}x warm frame+readback average {:?}",
            started.elapsed() / 6
        );
    }
}

#[test]
fn batched_materials_keep_independent_capture_and_work_buffer_contents() {
    let Some(context) = context() else {
        return;
    };
    let mut renderer = SgfxPaintEncoder::new(240, 100, false).unwrap();
    renderer.set_analytic_glass(true);
    let target = renderer.target_texture(0).unwrap();
    let mut resources = context.create_resources(renderer.resource_table());
    resources
        .map_image(
            target,
            context
                .create_image(240, 100, TextureFormat::Bgra8Unorm)
                .unwrap(),
        )
        .unwrap();
    let queue = context.create_queue();
    for swapped in [false, true] {
        let colors = if swapped {
            [Color::rgb(0., 0., 1.), Color::rgb(1., 0., 0.)]
        } else {
            [Color::rgb(1., 0., 0.), Color::rgb(0., 0., 1.)]
        };
        let mut paint = PaintContext::new();
        for (i, color) in colors.into_iter().enumerate() {
            paint.fill_rounded_rect(Rect::from_xywh(i as f32 * 120., 0., 120., 100.), 0., color);
        }
        for (rect, blur) in [
            (Rect::from_xywh(20., 20., 70., 60.), 4.),
            (Rect::from_xywh(145., 25., 80., 50.), 8.),
        ] {
            paint.refractive_glass_rounded_rect(rect, 12., blur, Color::TRANSPARENT, 1.);
        }
        renderer
            .encode_frame(
                &mut queue.executor(&mut resources),
                0,
                None,
                &paint,
                Color::BLACK,
                1000,
                &[(0, 0, 240, 100)],
            )
            .unwrap();
        let pixels = resources.read_texture(target).unwrap();
        let expected = if swapped {
            [[0, 0, 255, 255], [255, 0, 0, 255]]
        } else {
            [[255, 0, 0, 255], [0, 0, 255, 255]]
        };
        assert_eq!(rgba(&pixels, 240, 55, 50), expected[0]);
        assert_eq!(rgba(&pixels, 240, 180, 50), expected[1]);
        assert_eq!(renderer.backdrop_fallback_count(), 0);
    }
}

/// Wide blurs are done in smaller images, from the same copies as the others.
#[test]
fn a_wide_blur_between_narrow_ones_keeps_what_is_behind_it() {
    let Some(context) = context() else {
        return;
    };
    for wide in [20., 40.] {
        let mut renderer = SgfxPaintEncoder::new(400, 100, false).unwrap();
        renderer.set_analytic_glass(true);
        let target = renderer.target_texture(0).unwrap();
        let mut resources = context.create_resources(renderer.resource_table());
        let image = context.create_image(400, 100, TextureFormat::Bgra8Unorm);
        resources.map_image(target, image.unwrap()).unwrap();
        let mut paint = PaintContext::new();
        for (rect, blur) in [
            (Rect::from_xywh(10., 20., 40., 60.), 4.),
            (Rect::from_xywh(350., 20., 40., 60.), 4.),
            (Rect::from_xywh(160., 20., 80., 60.), wide),
        ] {
            paint.refractive_glass_rounded_rect(rect, 12., blur, Color::TRANSPARENT, 1.);
        }
        renderer
            .encode_frame(
                &mut context.create_queue().executor(&mut resources),
                0,
                None,
                &paint,
                Color::rgb(0., 1., 0.),
                1000,
                &[(0, 0, 400, 100)],
            )
            .unwrap();
        let pixels = resources.read_texture(target).unwrap();
        for x in [30, 200, 370] {
            assert_eq!(rgba(&pixels, 400, x, 50), [0, 255, 0, 255], "{wide} at {x}");
        }
    }
}

#[test]
fn retained_scroll_tiles_match_direct_pixels_including_local_glass() {
    use scarlet_ui_core::geometry::Point;
    let Some(context) = context() else {
        return;
    };
    for (scale, analytic) in [
        (1, false),
        (2, false),
        (3, false),
        (1, true),
        (2, true),
        (3, true),
    ] {
        let (width, height) = (240 * scale, 180 * scale);
        let mut cached = SgfxPaintEncoder::new(width, height, false).unwrap();
        cached.set_analytic_glass(analytic);
        let mut direct = SgfxPaintEncoder::new(width, height, false).unwrap();
        direct.set_analytic_glass(analytic);
        let cached_target = cached.target_texture(0).unwrap();
        let direct_target = direct.target_texture(0).unwrap();
        let mut cached_resources = context.create_resources(cached.resource_table());
        let mut direct_resources = context.create_resources(direct.resource_table());
        cached_resources
            .map_image(
                cached_target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        direct_resources
            .map_image(
                direct_target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        let queue = context.create_queue();
        for glass_height in [0., 70., 1100., -1.] {
            if glass_height < 0. && !analytic {
                continue;
            }
            let mut content = PaintContext::new();
            content.fill_rect(Rect::from_xywh(-100., -100., 440., 1400.), Color::WHITE);
            for row in 0..60 {
                content.fill_rounded_rect(
                    Rect::from_xywh(10.5, row as f32 * 20., 190., 12.),
                    4.,
                    Color::rgba(0.7, 0.1, 0.25, 0.65),
                );
                content.draw_text(
                    Point::new(16.5, row as f32 * 20. + 2.5),
                    "Layer text",
                    Color::BLACK,
                    12.,
                );
            }
            content.draw_icon(
                Rect::from_xywh(16.25, 102.5, 18., 18.),
                scarlet_ui_core::icon::Icon::Home,
                scarlet_ui_core::icon::IconStyle::outline(),
                Color::BLACK,
            );
            if glass_height > 0. {
                content.refractive_glass_rounded_rect(
                    Rect::from_xywh(12., 12., 216., glass_height),
                    20.,
                    2.52,
                    Color::WHITE.with_opacity(0.35),
                    1.,
                );
            }
            if glass_height > 0. {
                // At offset -20 the first lens crosses the scrollport and
                // its capture overlaps this otherwise interior lens. Later
                // foreground must never leak from a cached final image into
                // either lens's earlier backdrop sample.
                content.refractive_glass_rounded_rect(
                    Rect::from_xywh(32., 84., 160., 40.),
                    12.,
                    2.52,
                    Color::WHITE.with_opacity(0.35),
                    1.,
                );
                content.refractive_glass_rounded_rect(
                    Rect::from_xywh(20., 170., 100., 30.),
                    12.,
                    2.52,
                    Color::WHITE.with_opacity(0.35),
                    1.,
                );
                content.fill_rect(Rect::from_xywh(48., 90., 60., 4.), Color::rgb(0., 0., 1.));
            }
            if glass_height < 0. {
                // More than 64 lenses fit a cold 512px tile, while fewer than
                // 64 are visible. Splitting the raster grid must preserve the
                // direct image, including its clipping and fractional phases.
                for row in 0..30 {
                    for col in 0..9 {
                        content.refractive_glass_rounded_rect(
                            Rect::from_xywh(
                                10. + col as f32 * 36.,
                                row as f32 * 40. + 8.,
                                28.,
                                20.,
                            ),
                            5.,
                            2.52,
                            Color::WHITE.with_opacity(0.35),
                            1.,
                        );
                    }
                }
            }
            let layer = content.into_cached_layer(Rect::from_xywh(-100., -100., 440., 1400.));
            assert!(
                layer.raster_cache_bounds().is_some(),
                "glass and its opaque backing form one retained layer"
            );
            for offset in [
                0., -0.5, -1.5, -1., -211., -425., -630., -20., -20.25, -31.25, -51.25, -91.25,
            ] {
                let mut paint = PaintContext::new();
                paint.push_rounded_clip(
                    Rect::from_xywh(0., 0., 240., 180.),
                    if glass_height == 70. { 0. } else { 9. },
                );
                paint.draw_display_list(Point::new(0., offset), layer.clone());
                paint.pop_clip();
                cached
                    .encode_frame(
                        &mut queue.executor(&mut cached_resources),
                        0,
                        None,
                        &paint,
                        Color::rgb(0.2, 0.3, 0.5),
                        scale * 1000,
                        &[(0, 0, width, height)],
                    )
                    .unwrap();
                direct
                    .encode_frame(
                        &mut queue.executor(&mut direct_resources),
                        0,
                        None,
                        &paint.flattened(),
                        Color::rgb(0.2, 0.3, 0.5),
                        scale * 1000,
                        &[(0, 0, width, height)],
                    )
                    .unwrap();
                let a = cached_resources.read_texture(cached_target).unwrap();
                let b = direct_resources.read_texture(direct_target).unwrap();
                let difference = PixelDifference::between(&a, &b);
                if difference.max > 2 {
                    eprintln!(
                        "retained pixel difference: analytic={analytic}, scale={scale}, glass_height={glass_height}, offset={offset}, {difference:?}"
                    );
                }
                assert!(
                    difference.within_retained_budget(!analytic && glass_height > 0.),
                    "tile seam or changed paint: analytic={analytic}, scale={scale}, glass_height={glass_height}, offset={offset}, {difference:?}"
                );
            }
        }
    }
}

#[test]
fn large_refractive_dock_preserves_detail_without_grid_seams() {
    use std::io::Write;
    let Some(context) = context() else {
        return;
    };
    let (width, height) = (960, 600);
    let mut renderer = SgfxPaintEncoder::new(width, height, false).unwrap();

    let target = renderer.target_texture(0).unwrap();
    let mut resources = context.create_resources(renderer.resource_table());
    resources
        .map_image(
            target,
            context
                .create_image(width, height, TextureFormat::Bgra8Unorm)
                .unwrap(),
        )
        .unwrap();
    let queue = context.create_queue();
    for analytic in [false, true] {
        renderer.set_analytic_glass(analytic);
        for shift in [0., 0.25, 0.5] {
            let mut paint = PaintContext::new();
            // The user's failure case: thin progress tracks passing behind a wide
            // floating capsule, especially its rounded upper-left edge.
            for y in [224., 233., 242.] {
                paint.fill_rounded_rect(
                    Rect::from_xywh(16., y + shift, 300., 2.),
                    1.,
                    Color::rgb(0.75, 0.1, 0.2),
                );
            }
            // Fine stripes expose a silent 256px working-image downgrade.
            for x in (330..450).step_by(8) {
                paint.fill_rounded_rect(Rect::from_xywh(x as f32, 224., 4., 46.), 0., Color::BLACK);
            }
            paint.refractive_glass_rounded_rect(
                Rect::from_xywh(12., 220., 456., 56.),
                28.,
                2.52,
                Color::WHITE.with_opacity(0.35),
                1.,
            );
            renderer
                .encode_frame(
                    &mut queue.executor(&mut resources),
                    0,
                    None,
                    &paint,
                    Color::WHITE,
                    2000,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            assert_eq!(renderer.backdrop_fallback_count(), 0);
            let pixels = resources.read_texture(target).unwrap();
            let dark = rgba(&pixels, width, 664, 500)[0];
            let bright = rgba(&pixels, width, 672, 500)[0];
            assert!(
                bright > dark + 60,
                "fine background structure must survive: {dark} vs {bright}"
            );
            if let Some(dir) = std::env::var_os("SCARLET_GLASS_PROOF_DIR") {
                std::fs::create_dir_all(&dir).unwrap();
                let mut file = std::fs::File::create(
                    std::path::Path::new(&dir).join(format!("dock-{analytic}-{shift}.ppm")),
                )
                .unwrap();
                write!(file, "P6\n{width} {height}\n255\n").unwrap();
                for p in pixels.chunks_exact(4) {
                    file.write_all(&[p[2], p[1], p[0]]).unwrap();
                }
            }
        }
    }
}

#[test]
#[ignore]
fn warm_scroll_layer_costs() {
    use scarlet_ui_core::geometry::Point;
    let context = context().expect("GPU benchmark requires an adapter");
    let mut content = PaintContext::new();
    for row in 0..1000 {
        content.fill_rounded_rect(
            Rect::from_xywh(12., row as f32 * 24., 560., 20.),
            6.,
            Color::rgb(0.75, 0.8, 0.9),
        );
        content.fill_rounded_rect(
            Rect::from_xywh(24., row as f32 * 24. + 6., 280., 5.),
            2.,
            Color::rgb(0.4, 0.45, 0.55),
        );
    }
    let content = content.into_cached_layer(Rect::from_xywh(0., 0., 600., 24000.));
    for cache in [false, true] {
        let mut renderer = SgfxPaintEncoder::new(600, 400, false).unwrap();
        let target = renderer.target_texture(0).unwrap();
        let mut resources = context.create_resources(renderer.resource_table());
        resources
            .map_image(
                target,
                context
                    .create_image(600, 400, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        let queue = context.create_queue();
        let mut encode = std::time::Duration::ZERO;
        let mut total = std::time::Duration::ZERO;
        for frame in 0..40 {
            let mut p = PaintContext::new();
            p.push_rounded_clip(Rect::from_xywh(0., 0., 600., 400.), 0.);
            p.draw_display_list(Point::new(0., -(frame as f32)), content.clone());
            p.pop_clip();
            let flat;
            let paint = if cache {
                &p
            } else {
                flat = p.flattened();
                &flat
            };
            let start = Instant::now();
            renderer
                .encode_frame(
                    &mut queue.executor(&mut resources),
                    0,
                    None,
                    paint,
                    Color::WHITE,
                    1000,
                    &[(0, 0, 600, 400)],
                )
                .unwrap();
            let encoded = start.elapsed();
            resources.read_texture(target).unwrap();
            if frame >= 8 {
                encode += encoded;
                total += start.elapsed();
            }
        }
        eprintln!(
            "1000 rows, GPU tiles={cache}: warm encode {:?}, frame+readback {:?}",
            encode / 32,
            total / 32
        );
    }
}

/// Run explicitly with --ignored --nocapture. Reports synchronized GPU cost;
/// timing is diagnostic, never a machine-dependent pass/fail threshold.
#[test]
#[ignore]
fn warm_glass_scene_costs() {
    use scarlet_ui_core::geometry::{Offset, Point};
    let context = context().expect("GPU benchmark requires an adapter");
    let analytic = std::env::var("SCARLET_BENCH_ANALYTIC").as_deref() != Ok("0");
    eprintln!("analytic glass: {analytic}");
    let glass_count: usize = std::env::var("SCARLET_BENCH_GLASS_COUNT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .clamp(1, 16);
    let mut items = Vec::new();
    for i in 0..24 {
        let mut p = PaintContext::new();
        p.fill_rounded_rect(
            Rect::from_xywh(0., 0., 96., 24.),
            8.,
            Color::rgb(180 + i, 170, 190),
        );
        items.push(p.into_display_list());
    }
    let mut shadow = PaintContext::new();
    shadow.draw_rounded_rect_shadow(
        Rect::from_xywh(12., 330., 576., 56.),
        28.,
        Offset::new(0., 2.),
        10.,
        0.,
        Color::BLACK.with_opacity(0.10),
    );
    let shadow = shadow.into_display_list();
    for (mode, blur, refraction) in [
        ("tint", 0., 0.),
        ("frosted", 18., 0.),
        ("refractive", 10., 1.),
    ] {
        for retained in [false, true] {
            let mut renderer = SgfxPaintEncoder::new(600, 400, false).unwrap();
            renderer.set_analytic_glass(analytic);
            let target = renderer.target_texture(0).unwrap();
            let mut resources = context.create_resources(renderer.resource_table());
            resources
                .map_image(
                    target,
                    context
                        .create_image(600, 400, TextureFormat::Bgra8Unorm)
                        .unwrap(),
                )
                .unwrap();
            let queue = context.create_queue();
            let mut elapsed = std::time::Duration::ZERO;
            let mut encode_time = std::time::Duration::ZERO;
            for frame in 0..12 {
                let mut p = PaintContext::new();
                for (i, item) in items.iter().enumerate() {
                    p.draw_display_list(
                        Point::new(
                            16. + (i % 4) as f32 * 145.,
                            20. + (i / 4) as f32 * 60. - frame as f32,
                        ),
                        item.clone(),
                    );
                }
                p.draw_display_list(Point::ZERO, shadow.clone());
                let rect = Rect::from_xywh(12., 330., 576., 56.);
                if blur == 0. {
                    p.fill_rounded_rect(rect, 28., Color::WHITE.with_opacity(0.88));
                } else {
                    p.refractive_glass_rounded_rect(
                        rect,
                        28.,
                        blur,
                        Color::WHITE.with_opacity(0.52),
                        refraction,
                    );
                }
                for i in 1..glass_count {
                    let rect = Rect::from_xywh(
                        16. + (i % 4) as f32 * 145.,
                        20. + (i / 4) as f32 * 60. - frame as f32,
                        96.,
                        24.,
                    );
                    if blur == 0. {
                        p.fill_rounded_rect(rect, 12., Color::WHITE.with_opacity(0.88));
                    } else {
                        p.refractive_glass_rounded_rect(
                            rect,
                            12.,
                            blur,
                            Color::WHITE.with_opacity(0.52),
                            refraction,
                        );
                    }
                }
                let flat;
                let paint = if retained {
                    &p
                } else {
                    flat = p.flattened();
                    &flat
                };
                let start = Instant::now();
                renderer
                    .encode_frame(
                        &mut queue.executor(&mut resources),
                        0,
                        None,
                        paint,
                        Color::WHITE,
                        1000,
                        &[(0, 0, 600, 400)],
                    )
                    .unwrap();
                let encoded = start.elapsed();
                let pixels = resources.read_texture(target).unwrap();
                assert_eq!(pixels.len(), 600 * 400 * 4);
                if frame >= 4 {
                    elapsed += start.elapsed();
                    encode_time += encoded;
                }
            }
            eprintln!(
                "{mode} retained={retained}: warm encode {:?}, frame+GPU readback {:?} (600x400, 24 moving objects, shadow, {glass_count} glass panels)",
                encode_time / 8,
                elapsed / 8
            );
        }
    }
}

#[test]
fn wide_blur_does_not_alias_fine_background_stripes() {
    let Some(context) = context() else {
        return;
    };
    let queue = context.create_queue();
    let (width, height) = (320, 160);
    for analytic in [false, true] {
        let mut renderer = SgfxPaintEncoder::new(width, height, false).unwrap();
        renderer.set_analytic_glass(analytic);
        let target = renderer.target_texture(0).unwrap();
        let mut resources = context.create_resources(renderer.resource_table());
        resources
            .map_image(
                target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        for period in [3, 4, 5, 9] {
            let mut paint = PaintContext::new();
            for x in (0..width).step_by(period) {
                paint.fill_rect(
                    Rect::from_xywh(x as f32, 0., (period / 2) as f32, height as f32),
                    Color::BLACK,
                );
            }
            // Use the stock navigation material: the assertion bounds visible
            // residual contrast, including portable UNORM8 accumulation.
            paint.refractive_glass_rounded_rect(
                Rect::from_xywh(16., 16., 288., 128.),
                16.,
                18.,
                scarlet_ui_core::prelude::GlassMaterial::regular().tint,
                1.,
            );
            renderer
                .encode_frame(
                    &mut queue.executor(&mut resources),
                    0,
                    None,
                    &paint,
                    Color::WHITE,
                    1000,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            let pixels = resources.read_texture(target).unwrap();
            let samples: Vec<_> = (80..240).map(|x| rgba(&pixels, width, x, 80)[0]).collect();
            let contrast = samples.iter().max().unwrap() - samples.iter().min().unwrap();
            assert!(
                contrast <= 4,
                "sparse blur leaves periodic stripes: analytic={analytic}, period={period}, contrast={contrast}"
            );
        }
    }
}

#[test]
fn retained_revisions_and_partial_backdrop_reconstruction_match_full_frames() {
    use scarlet_ui_core::{geometry::Point, backend::DisplayList};
    use std::sync::Arc;
    let Some(context) = context() else {
        return;
    };
    for (scale, analytic) in [(1, false), (2, false), (3, false), (2, true)] {
        let (width, height) = (200 * scale, 720 * scale);
        let mut cached = SgfxPaintEncoder::new(width, height, false).unwrap();
        cached.set_analytic_glass(analytic);
        let mut direct = SgfxPaintEncoder::new(width, height, false).unwrap();
        direct.set_analytic_glass(analytic);
        let a_target = cached.target_texture(0).unwrap();
        let b_target = direct.target_texture(0).unwrap();
        let mut a_resources = context.create_resources(cached.resource_table());
        let mut b_resources = context.create_resources(direct.resource_table());
        a_resources
            .map_image(
                a_target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        b_resources
            .map_image(
                b_target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        let queue = context.create_queue();
        let mut bg = PaintContext::new();
        bg.fill_rect(Rect::from_xywh(-50., -50., 300., 900.), Color::WHITE);
        for row in 0..80 {
            bg.fill_rect(
                Rect::from_xywh(12., row as f32 * 10., 176., 2.),
                Color::rgba(0.1, 0.2, 0.8, 0.6),
            );
        }
        let bg = bg.into_display_list();
        let mut glass = PaintContext::new();
        for y in [40., 100., 540.] {
            glass.refractive_glass_rounded_rect(
                Rect::from_xywh(20., y, 160., 70.),
                16.,
                6.,
                Color::WHITE.with_opacity(0.3),
                1.,
            );
        }
        let glass = glass.into_display_list();
        let mut foreground = PaintContext::new();
        foreground.fill_rect(Rect::from_xywh(50., 80., 100., 3.), Color::BLACK);
        let foreground = foreground.into_display_list();
        let mut previous: Option<Arc<DisplayList>> = None;
        for step in 0..7 {
            let mut changing = PaintContext::new();
            // The changed strip reaches the first lens through its blur halo,
            // then the overlapping second lens; the distant lens is unchanged.
            changing.fill_rect(
                Rect::from_xywh(30., 32., 50. + step as f32 * 5., 5.),
                Color::rgba(0.8, step as f32 * 0.15, 0.2, 0.7),
            );
            // Changing kernel support changes the tile grid/padding. A prior
            // revision's texture must not be interpreted using the new grid.
            let glass = if step >= 5 {
                let mut glass = PaintContext::new();
                for y in [40., 100., 540.] {
                    glass.refractive_glass_rounded_rect(
                        Rect::from_xywh(20., y, 160., 70.),
                        16.,
                        if step == 5 { 10. } else { 2. },
                        Color::WHITE.with_opacity(0.3),
                        1.,
                    );
                }
                glass.into_display_list()
            } else {
                glass.clone()
            };
            let mut content = PaintContext::new();
            content.draw_display_list(Point::ZERO, bg.clone());
            content.draw_display_list(Point::ZERO, changing.into_display_list());
            content.draw_display_list(Point::ZERO, glass.clone());
            content.draw_display_list(Point::ZERO, foreground.clone());
            let bounds = Rect::from_xywh(-50., -50., 300., 900.);
            let layer = if let Some(old) = &previous {
                content.into_cached_layer_revision(bounds, old)
            } else {
                content.into_cached_layer(bounds)
            };
            assert!(layer.raster_cache_bounds().is_some());
            let mut paint = PaintContext::new();
            paint.push_rounded_clip(Rect::from_xywh(0., 0., 200., 720.), 9.);
            paint.draw_display_list(Point::new(0., -0.25), layer.clone());
            paint.pop_clip();
            let areas = if step == 0 || step >= 5 {
                vec![(0, 0, width, height)]
            } else {
                vec![(28 * scale, 29 * scale, 90 * scale, 12 * scale)]
            };
            cached
                .encode_frame(
                    &mut queue.executor(&mut a_resources),
                    0,
                    None,
                    &paint,
                    Color::WHITE,
                    scale * 1000,
                    &areas,
                )
                .unwrap();
            direct
                .encode_frame(
                    &mut queue.executor(&mut b_resources),
                    0,
                    None,
                    &paint.flattened(),
                    Color::WHITE,
                    scale * 1000,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            let a = a_resources.read_texture(a_target).unwrap();
            let b = b_resources.read_texture(b_target).unwrap();
            // The whole frame is glass, so small blur rounding is widespread.
            // Fixed-pipeline blur may round a few channels 3 apart (Mesa 26.2
            // lavapipe does when the radius changes). A revision read with a
            // stale tile grid changes many channels by more than 2.
            let difference = PixelDifference::between(&a, &b);
            let max = if analytic { 2 } else { 3 };
            assert!(
                difference.max <= max
                    && difference.alpha_max <= 2
                    && difference.channels_over_two * 1000 <= a.len(),
                "revision or partial replay changed pixels: scale={scale} analytic={analytic} step={step} {difference:?}"
            );
            previous = Some(layer);
        }
    }
}

#[test]
fn nested_cached_scroll_pictures_match_full_frames_in_window_space() {
    use scarlet_ui_core::{geometry::Point, backend::DisplayList};
    use std::sync::Arc;
    let font = Arc::new(
        scarlet_ui_core::graphics::FontStack::new(include_bytes!(
            "../../scarlet-ui-core/src/testing/fonts/metrics-primary.ttf"
        ))
        .unwrap()
        .with_fallback(include_bytes!(
            "../../scarlet-ui-core/src/testing/fonts/metrics-fallback.ttf"
        ))
        .unwrap(),
    );
    let Some(context) = context() else {
        return;
    };
    for (scale, analytic) in [(1, false), (2, false), (3, false), (2, true)] {
        let (width, height) = (240 * scale, 480 * scale);
        let mut cached = SgfxPaintEncoder::new(width, height, false).unwrap();
        cached.set_analytic_glass(analytic);
        let mut direct = SgfxPaintEncoder::new(width, height, false).unwrap();
        direct.set_analytic_glass(analytic);
        let a_target = cached.target_texture(0).unwrap();
        let b_target = direct.target_texture(0).unwrap();
        let mut a_resources = context.create_resources(cached.resource_table());
        let mut b_resources = context.create_resources(direct.resource_table());
        a_resources
            .map_image(
                a_target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        b_resources
            .map_image(
                b_target,
                context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap(),
            )
            .unwrap();
        let queue = context.create_queue();
        let backdrop = |ctx: &mut PaintContext<'_>, bounds: Rect| {
            ctx.fill_rect(bounds, Color::WHITE);
            for row in 0..70 {
                ctx.fill_rect(
                    Rect::from_xywh(4., row as f32 * 10., 210., 2.),
                    Color::rgba(0.2, 0.3, 0.8, 0.5),
                );
            }
        };
        let bounds = Rect::from_xywh(-50., -50., 340., 850.);
        let mut inner = PaintContext::new();
        backdrop(&mut inner, bounds);
        for row in 0..16 {
            inner.draw_text(
                Point::new(12.25, row as f32 * 35. + 2.5),
                format!("Track {row}"),
                Color::BLACK,
                15.,
            );
            // Explicit editor fonts must follow the same window-space snap and
            // nested tile rules as default UI text, including fallback ink.
            inner.draw_text_with_font_stack(
                Point::new(95.25, row as f32 * 35. + 2.5),
                "日☃",
                Color::BLACK,
                15.25,
                font.clone(),
            );
        }
        inner.refractive_glass_rounded_rect(
            Rect::from_xywh(20., 90., 160., 60.),
            12.,
            5.,
            Color::WHITE.with_opacity(0.3),
            1.,
        );
        let inner = inner.into_cached_layer(bounds);
        let mut old_middle: Option<Arc<DisplayList>> = None;
        let mut old_outer: Option<Arc<DisplayList>> = None;
        for (step, (inside_x, inside, middle_offset, outer_offset)) in [
            (0., 0.25, 0.25, 0.25),
            (0., 8.25, 0.25, 0.25),
            (64., 20.25, 0.25, 0.25),
            (64., 20.25, 14.25, 0.25),
            (64., 20.25, 14.25, 28.25),
            (0., 4.25, 2.25, 0.25),
        ]
        .into_iter()
        .enumerate()
        {
            let mut middle = PaintContext::new();
            backdrop(&mut middle, bounds);
            middle.push_rounded_clip(Rect::from_xywh(18., 24., 150., 130.), 7.);
            middle.draw_display_list(Point::new(18. - inside_x, 24. - inside), inner.clone());
            middle.pop_clip();
            middle.fill_rect(Rect::from_xywh(8., 30., 175., 2.), Color::BLACK);
            middle.refractive_glass_rounded_rect(
                Rect::from_xywh(20., 170., 150., 60.),
                12.,
                4.,
                Color::WHITE.with_opacity(0.3),
                1.,
            );
            let middle = if let Some(old) = &old_middle {
                middle.into_cached_layer_revision(bounds, old)
            } else {
                middle.into_cached_layer(bounds)
            };
            let mut outer = PaintContext::new();
            backdrop(&mut outer, bounds);
            outer.push_rounded_clip(Rect::from_xywh(10., 30., 190., 240.), 9.);
            outer.draw_display_list(Point::new(10., 30. - middle_offset), middle.clone());
            outer.pop_clip();
            outer.refractive_glass_rounded_rect(
                Rect::from_xywh(20., 400., 180., 60.),
                16.,
                5.,
                Color::WHITE.with_opacity(0.3),
                1.,
            );
            let outer = if let Some(old) = &old_outer {
                outer.into_cached_layer_revision(bounds, old)
            } else {
                outer.into_cached_layer(bounds)
            };
            assert!(
                inner.raster_cache_bounds().is_some()
                    && middle.raster_cache_bounds().is_some()
                    && outer.raster_cache_bounds().is_some()
            );
            let mut paint = PaintContext::new();
            paint.push_rounded_clip(Rect::from_xywh(0., 0., 240., 480.), 10.);
            paint.draw_display_list(Point::new(-0.25, -outer_offset), outer.clone());
            paint.pop_clip();
            cached
                .encode_frame(
                    &mut queue.executor(&mut a_resources),
                    0,
                    None,
                    &paint,
                    Color::WHITE,
                    scale * 1000,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            direct
                .encode_frame(
                    &mut queue.executor(&mut b_resources),
                    0,
                    None,
                    &paint.flattened(),
                    Color::WHITE,
                    scale * 1000,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            let a = a_resources.read_texture(a_target).unwrap();
            let b = b_resources.read_texture(b_target).unwrap();
            // A picture is blended before a clip fades its edge, and flat paint
            // is faded first. Only pixels on the edge of a clip may show that.
            let clips = [
                (Rect::from_xywh(0., 0., 240., 480.), 10.),
                (Rect::from_xywh(9.75, 30. - outer_offset, 190., 240.), 9.),
                (
                    Rect::from_xywh(27.75, 54. - outer_offset - middle_offset, 150., 130.),
                    7.,
                ),
            ];
            let on_edge = |index: usize| {
                let scale = scale as f32;
                let pixel = index as u32 / 4;
                let x = ((pixel % width) as f32 + 0.5) / scale;
                let y = ((pixel / width) as f32 + 0.5) / scale;
                clips.iter().any(|(rect, radius)| {
                    let half = (rect.size.width * 0.5, rect.size.height * 0.5);
                    let x = (x - rect.origin.x - half.0).abs() - half.0 + radius;
                    let y = (y - rect.origin.y - half.1).abs() - half.1 + radius;
                    let distance = x.max(0.).hypot(y.max(0.)) + x.max(y).min(0.) - radius;
                    distance.abs() * scale <= 1.
                })
            };
            for (index, (a, b)) in a.iter().zip(&b).enumerate() {
                let limit = if on_edge(index) { 32 } else { 3 };
                assert!(
                    a.abs_diff(*b) <= limit,
                    "nested cached pixels diverged: scale={scale} analytic={analytic} step={step} index={index}: {a} and {b}"
                );
            }
            old_middle = Some(middle);
            old_outer = Some(outer);
        }
    }
}

#[test]
fn nested_cache_depth_fallback_preserves_window_space_text() {
    use scarlet_ui_core::geometry::Point;
    let Some(context) = context() else { return };
    let (width, height, scale) = (240, 200, 2000);
    let mut cached = SgfxPaintEncoder::new(width, height, false).unwrap();
    let mut direct = SgfxPaintEncoder::new(width, height, false).unwrap();
    let a_target = cached.target_texture(0).unwrap();
    let b_target = direct.target_texture(0).unwrap();
    let mut a_resources = context.create_resources(cached.resource_table());
    let mut b_resources = context.create_resources(direct.resource_table());
    a_resources
        .map_image(
            a_target,
            context
                .create_image(width, height, TextureFormat::Bgra8Unorm)
                .unwrap(),
        )
        .unwrap();
    b_resources
        .map_image(
            b_target,
            context
                .create_image(width, height, TextureFormat::Bgra8Unorm)
                .unwrap(),
        )
        .unwrap();
    let queue = context.create_queue();
    let bounds = Rect::from_xywh(0., 0., 180., 180.);
    let mut leaf = PaintContext::new();
    leaf.fill_rect(bounds, Color::WHITE);
    for row in 0..5 {
        leaf.draw_text(
            Point::new(10.25, 10.25 + row as f32 * 20.),
            "Nested fallback",
            Color::BLACK,
            15.,
        );
    }
    let mut picture = leaf.into_cached_layer(bounds);
    // The ninth picture crosses the encoder's eight-target recursion limit.
    // Its raw text would otherwise enter the mesh fallback in tile coordinates.
    for _ in 0..8 {
        let mut parent = PaintContext::new();
        parent.draw_display_list(Point::ZERO, picture);
        picture = parent.into_cached_layer(bounds);
    }
    for origin in [
        Point::new(-20.5, -25.5),
        Point::new(-20.25, -25.25),
        Point::new(0.25, 0.25),
    ] {
        let mut paint = PaintContext::new();
        paint.draw_display_list(origin, picture.clone());
        cached
            .encode_frame(
                &mut queue.executor(&mut a_resources),
                0,
                None,
                &paint,
                Color::WHITE,
                scale,
                &[(0, 0, width, height)],
            )
            .unwrap();
        direct
            .encode_frame(
                &mut queue.executor(&mut b_resources),
                0,
                None,
                &paint.flattened(),
                Color::WHITE,
                scale,
                &[(0, 0, width, height)],
            )
            .unwrap();
        let a = a_resources.read_texture(a_target).unwrap();
        let b = b_resources.read_texture(b_target).unwrap();
        assert!(
            b.chunks_exact(4)
                .any(|pixel| pixel[..3].iter().all(|c| *c < 200)),
            "the depth-fallback fixture must contain visible text"
        );
        let max = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert_eq!(max, 0, "depth fallback shifted text at {origin:?}");
    }
}

/// Content that moves on glass is drawn on kept pixels of the glass. No frame
/// may look different for it, whatever else changes.
#[test]
fn content_moving_on_glass_matches_full_frames() {
    use scarlet_ui_core::{geometry::Point, backend::DisplayList};
    use std::sync::Arc;
    let Some(context) = context() else {
        return;
    };
    for (scale, analytic) in [(1000, false), (1250, false), (2000, false), (2000, true)] {
        let size = |points: u32| points * scale / 1000;
        let (width, height) = (size(320), size(240));
        let encoder = |targets| {
            let mut encoder =
                SgfxPaintEncoder::with_target_count(width, height, false, targets).unwrap();
            encoder.set_analytic_glass(analytic);
            let mut resources = context.create_resources(encoder.resource_table());
            for slot in 0..targets {
                let image = context
                    .create_image(width, height, TextureFormat::Bgra8Unorm)
                    .unwrap();
                resources
                    .map_image(encoder.target_texture(slot).unwrap(), image)
                    .unwrap();
            }
            (encoder, resources)
        };
        let (mut kept, mut kept_resources) = encoder(2);
        let queue = context.create_queue();
        let glass = |paint: &mut PaintContext<'_>, rect: Rect, radius: f32| {
            paint.refractive_glass_rounded_rect(
                rect,
                radius,
                6.,
                Color::WHITE.with_opacity(0.3),
                1.,
            );
        };
        let mut row = PaintContext::new();
        row.fill_rect(Rect::from_xywh(0., 6., 70., 3.), Color::BLACK);
        glass(&mut row, Rect::from_xywh(90., 0., 60., 18.), 9.);
        row.draw_text(Point::new(98., 3.), "More", Color::BLACK, 10.);
        let row = row.into_display_list();
        let mut previous: Option<Arc<DisplayList>> = None;
        for step in 0..14 {
            let mut paint = PaintContext::new();
            let mut behind = PaintContext::new();
            for stripe in 0..12 {
                let color = Color::rgb(stripe as f32 / 12., 0.4, if step < 9 { 0.8 } else { 0.1 });
                behind.fill_rect(Rect::from_xywh(stripe as f32 * 26., 10., 13., 200.), color);
            }
            paint.draw_display_list(Point::ZERO, behind.into_display_list());
            paint.push_rounded_clip(Rect::from_xywh(20., 20., 260., 190.), 14.);
            glass(&mut paint, Rect::from_xywh(20., 20., 260., 190.), 14.);
            paint.push_clip(Rect::from_xywh(30., 30., 200., 170.));
            for index in 0..12 {
                let y = 30. + index as f32 * 24. - step as f32 * 7.;
                paint.draw_display_list(Point::new(40., y), row.clone());
            }
            paint.pop_clip();
            // Something beside it that changes now and then.
            if step % 5 == 4 {
                paint.fill_rect(Rect::from_xywh(250., 60., 20., 20.), Color::RED);
            }
            paint.pop_clip();
            // And glass above all of it.
            glass(&mut paint, Rect::from_xywh(150., 170., 120., 40.), 12.);
            let scene = paint.into_display_list();
            let viewport = Rect::from_xywh(0., 0., 320., 240.);
            let areas = match &previous {
                None => vec![(0, 0, width, height)],
                Some(previous) => {
                    let changes = scene.damage_since(previous, scale).unwrap();
                    let damage = scene.context().dependent_damage(&changes, viewport, scale);
                    let factor = scale as f32 / 1000.;
                    damage
                        .iter()
                        .map(|rect| {
                            let x = (rect.left() * factor).floor() as u32;
                            let y = (rect.top() * factor).floor() as u32;
                            let right = (rect.right() * factor).ceil() as u32;
                            let bottom = (rect.bottom() * factor).ceil() as u32;
                            (x, y, right - x, bottom - y)
                        })
                        .collect()
                }
            };
            let slot = step % 2;
            kept.encode_frame(
                &mut queue.executor(&mut kept_resources),
                slot,
                previous.as_ref().map(|_| 1 - slot),
                scene.context(),
                Color::WHITE,
                scale,
                &areas,
            )
            .unwrap();
            let (mut direct, mut direct_resources) = encoder(1);
            direct
                .encode_frame(
                    &mut queue.executor(&mut direct_resources),
                    0,
                    None,
                    scene.context(),
                    Color::WHITE,
                    scale,
                    &[(0, 0, width, height)],
                )
                .unwrap();
            let actual = kept_resources
                .read_texture(kept.target_texture(slot).unwrap())
                .unwrap();
            let expected = direct_resources
                .read_texture(direct.target_texture(0).unwrap())
                .unwrap();
            let difference = PixelDifference::between(&actual, &expected);
            assert!(
                difference.max <= 3 && difference.channels_over_two * 1000 <= actual.len(),
                "scale={scale} analytic={analytic} step={step} {difference:?}"
            );
            previous = Some(scene);
        }
    }
}
