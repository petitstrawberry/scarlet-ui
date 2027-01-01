//! What a backend that cannot import an external image shows instead.
#![cfg(not(target_arch = "wasm32"))]
use scarlet_ui_core::{
    color::Color,
    element::LayoutConstraints,
    geometry::{Point, Rect},
    renderer::PaintContext,
    view::View,
};
use scarlet_ui_renderer_sgfx::{
    ExternalGpuSurface, SgfxCanvas, SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasHandle,
    SgfxCanvasVertex, SgfxMesh, SgfxPaintEncoder, SgfxTexture,
};
use sgfx_core::ir::TextureFormat;
use sgfx_backend_wgpu::{Context, Device};
use std::sync::Arc;

const SIDE: u32 = 64;
const IDENTITY: [f32; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

#[derive(Debug)]
struct Image;

fn context() -> Option<Context> {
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
            "GPU pixels requested but no usable WGPU adapter"
        );
        eprintln!("SKIP: no usable WGPU adapter; placeholder pixels unverified");
    }
    device.map(|(device, queue)| Device::new(device, queue).create_context())
}

/// Draw one frame as a window without imports does, and read its BGRA pixels.
fn draw(context: &Context, paint: &PaintContext<'_>) -> Vec<u8> {
    let mut encoder = SgfxPaintEncoder::new(SIDE, SIDE, false).unwrap();
    let texture = encoder.target_texture(0).unwrap();
    let mut resources = context.create_resources(encoder.resource_table());
    let image = context
        .create_image(SIDE, SIDE, TextureFormat::Bgra8Unorm)
        .unwrap();
    resources.map_image(texture, image).unwrap();
    encoder
        .encode_frame(
            &mut context.create_queue().executor(&mut resources),
            0,
            None,
            paint,
            Color::WHITE,
            1_000,
            &[(0, 0, SIDE, SIDE)],
        )
        .expect("an image that is not bound must not reject the frame");
    resources.read_texture(texture).unwrap()
}

fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    let start = ((y * SIDE + x) * 4) as usize;
    pixels[start..start + 4].try_into().unwrap()
}

const BLUE: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const RED: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255; 4];

#[test]
fn an_unbound_surface_shows_its_placeholder_and_the_rest_of_the_frame() {
    let Some(context) = context() else { return };
    for texture in [
        SgfxTexture::external_bgra8(16, 16, Arc::new(Image)),
        SgfxTexture::external_nv12(16, 16, Arc::new(Image)),
    ] {
        let mut surface = ExternalGpuSurface::new(32., 32., texture)
            .placeholder(Color::GREEN)
            .create_element();
        surface.layout(LayoutConstraints::loose(32., 32.));
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(0., 0., 8., 64.), Color::RED);
        surface
            .render_object()
            .unwrap()
            .paint(&mut paint, Point::new(16., 16.));
        paint.fill_rect(Rect::from_xywh(40., 40., 24., 24.), Color::BLUE);
        let pixels = draw(&context, &paint);
        assert_eq!(pixel(&pixels, 4, 32), RED, "painted before");
        assert_eq!(pixel(&pixels, 20, 20), GREEN, "placeholder");
        assert_eq!(pixel(&pixels, 44, 44), BLUE, "painted above");
        assert_eq!(pixel(&pixels, 60, 4), WHITE, "background");
    }
}

#[test]
fn a_canvas_leaves_out_only_the_draws_with_an_unbound_texture() {
    let Some(context) = context() else { return };
    // One half of the canvas for each mesh.
    let half = |left: f32, color: [f32; 4]| {
        SgfxMesh::new(
            [
                (left, -1.),
                (left + 1., -1.),
                (left + 1., 1.),
                (left, -1.),
                (left + 1., 1.),
                (left, 1.),
            ]
            .map(|(x, y)| SgfxCanvasVertex::new([x, y, 0., 1.], color))
            .to_vec(),
        )
    };
    let external = SgfxTexture::external_bgra8(16, 16, Arc::new(Image));
    let left_out =
        || SgfxCanvasDraw::new(half(-1., [1.; 4]), IDENTITY).texture(Arc::clone(&external));
    let green = SgfxCanvasDraw::new(half(0., [0., 1., 0., 1.]), IDENTITY);
    for (frame, right) in [
        (
            SgfxCanvasFrame::new(1, Color::RED)
                .draw(left_out())
                .draw(green)
                .draw(left_out()),
            GREEN,
        ),
        (SgfxCanvasFrame::new(1, Color::RED).draw(left_out()), RED),
    ] {
        let mut canvas =
            SgfxCanvas::new(SgfxCanvasHandle::new(), 64., 64., Arc::new(frame)).create_element();
        canvas.layout(LayoutConstraints::loose(64., 64.));
        let mut paint = PaintContext::new();
        canvas
            .render_object()
            .unwrap()
            .paint(&mut paint, Point::ZERO);
        let pixels = draw(&context, &paint);
        assert_eq!(pixel(&pixels, 16, 32), RED, "cleared, not drawn");
        assert_eq!(pixel(&pixels, 48, 32), right);
    }
}
