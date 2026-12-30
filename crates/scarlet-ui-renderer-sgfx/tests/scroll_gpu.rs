//! A scrolled list looks the same however it was drawn in the frames before:
//! with tiles, parts of tiles or without any, and with text that is kept.
#![cfg(not(target_arch = "wasm32"))]
use scarlet_ui_core::{
    color::Color,
    geometry::{Point, Rect},
    icon::{ALL_ICONS, IconStyle},
    renderer::{DisplayList, PaintContext},
};
use scarlet_ui_renderer_sgfx::SgfxPaintEncoder;
use sgfx::ir::{TextureFormat, TextureId};
use sgfx_backend_wgpu::{Context, Device, Resources};
use std::{ops::Range, sync::Arc};

/// More than a raster tile.
const SIDE: u32 = 600;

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
        eprintln!("SKIP: no usable WGPU adapter; scrolled pixels unverified");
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

    fn draw(&mut self, paint: &PaintContext<'_>) -> Vec<u8> {
        let side = SIDE * self.scale / 1000;
        self.encoder
            .encode_frame(
                &mut self.context.create_queue().executor(&mut self.resources),
                0,
                None,
                paint,
                Color::WHITE,
                self.scale,
                &[(0, 0, side, side)],
            )
            .unwrap();
        self.resources.read_texture(self.texture).unwrap()
    }
}

const ROW: f32 = 26.;
const ROWS: usize = 400;

fn row(index: usize, revision: usize) -> Arc<DisplayList> {
    let mut paint = PaintContext::new();
    let hue = ((index * 7 + revision * 3) % 10) as f32 / 10.;
    paint.fill_rounded_rect(
        Rect::from_xywh(4., 1., 570., ROW - 2.),
        6.,
        Color::rgb(0.9, 0.7 + 0.3 * hue, 1. - 0.3 * hue),
    );
    paint.push_clip(Rect::from_xywh(8., 0., 540., ROW));
    let text = format!("Row {index}, seen {revision} times");
    paint.draw_text(Point::new(12., 5.), &text, Color::BLACK, 13.);
    paint.draw_text(Point::new(420.5, 5.), "the same", Color::BLUE, 12.);
    paint.pop_clip();
    paint.draw_icon(
        Rect::from_xywh(552.5, 4.5, 16., 16.),
        ALL_ICONS[20],
        IconStyle::default(),
        Color::rgb(0.7, 0.1, 0.3),
    );
    paint.stroke_rounded_rect(Rect::from_xywh(2., 2., 12., 12.), 3., 1., Color::RED);
    paint.into_display_list()
}

struct Random(u32);
impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 16) as usize % end
    }
}

#[test]
fn a_list_looks_the_same_after_any_frames_before() {
    let Some(context) = context() else {
        return;
    };
    for scale in [1000, 2000, 1250, 1500, 1750] {
        let mut random = Random(scale);
        let mut target = Target::new(&context, scale);
        let mut rows = (0..ROWS).map(|i| row(i, 0)).collect::<Vec<_>>();
        let mut revisions = [0; ROWS];
        let mut offset = 0.;
        let mut previous: Option<(Range<usize>, Arc<DisplayList>)> = None;
        let steps = if scale == 1000 { 120 } else { 50 };
        for step in 0..steps {
            let first = (offset / ROW) as usize;
            let shown = first..(first + (SIDE as f32 / ROW) as usize + 2).min(ROWS);
            let mut changed = 0..0;
            match step / 10 % 6 {
                // Slowly, by whole and by half pixels, and fast.
                0 => offset += 12.,
                1 => offset += [0.5, 7.5][step % 2],
                2 => offset += 300.,
                // Everything visible changes, or one row, or nothing.
                3 => changed = shown.clone(),
                4 => {
                    let one = shown.start + random.below(shown.len());
                    changed = one..one + 1;
                    offset -= 9.;
                }
                _ => offset -= 160.,
            }
            offset = f32::clamp(offset, 0., (ROWS - 30) as f32 * ROW);
            let is_same = changed.is_empty();
            for index in changed {
                revisions[index] += 1;
                rows[index] = row(index, revisions[index]);
            }
            // Only the rows around the visible ones exist.
            let first = (offset / ROW) as usize;
            let around = first.saturating_sub(3) / 4 * 4..(first + 32).next_multiple_of(4);
            let around = around.start..around.end.min(ROWS);
            let bounds = Rect::from_xywh(0., 0., SIDE as f32, ROWS as f32 * ROW);
            let list = match &previous {
                // Scrolling alone leaves the recording as it is.
                Some((rows, list)) if is_same && *rows == around => Arc::clone(list),
                _ => {
                    let mut paint = PaintContext::new();
                    for index in around.clone() {
                        let origin = Point::new(0., index as f32 * ROW);
                        paint.draw_display_list(origin, rows[index].clone());
                    }
                    match &previous {
                        Some((_, list)) => paint.into_cached_layer_revision(bounds, list),
                        None => paint.into_cached_layer(bounds),
                    }
                }
            };
            previous = Some((around, Arc::clone(&list)));
            let mut scene = PaintContext::new();
            scene.fill_rect(
                Rect::from_xywh(0., 0., 600., 600.),
                Color::rgb(0.95, 1., 0.9),
            );
            scene.push_clip(Rect::from_xywh(0., 10., SIDE as f32, 560.));
            scene.draw_display_list(Point::new(0., 10. - offset), list);
            scene.pop_clip();
            scene.draw_text(Point::new(10., 575.), "Below", Color::BLACK, 14.);
            let pixels = target.draw(&scene);
            let alone = Target::new(&context, scale).draw(&scene);
            let worst = (pixels.iter().zip(&alone).enumerate())
                .max_by_key(|(_, (a, b))| a.abs_diff(**b))
                .unwrap();
            let (at, (a, b)) = worst;
            let side = (SIDE * scale / 1000) as usize;
            assert!(
                a.abs_diff(*b) <= 2,
                "step {step} at {scale}: {a} is not {b} at {}, {}",
                at / 4 % side,
                at / 4 / side
            );
        }
    }
}

#[test]
fn a_short_layer_shows_nothing_of_what_its_texture_held_before() {
    let Some(context) = context() else {
        return;
    };
    let height = SIDE as f32;
    let mut target = Target::new(&context, 1000);
    // More pages than there are textures, so that they are used again.
    for page in 0..80 {
        let mut paint = PaintContext::new();
        let shade = page as f32 / 100.;
        paint.fill_rect(
            Rect::from_xywh(0., 0., height, height),
            Color::rgb(1., shade, 0.),
        );
        let page = paint.into_cached_layer(Rect::from_xywh(0., 0., height, height));
        let mut paint = PaintContext::new();
        paint.draw_display_list(Point::ZERO, page);
        target.draw(&paint);
    }
    let mut paint = PaintContext::new();
    for index in 0..3 {
        let mut content = PaintContext::new();
        content.fill_rect(Rect::from_xywh(10., 10., 80., 20.), Color::BLUE);
        let short = content.into_cached_layer(Rect::from_xywh(0., 0., 300., 40.));
        paint.draw_display_list(Point::new(0., index as f32 * 60.), short);
    }
    let used = target.draw(&paint);
    let fresh = Target::new(&context, 1000).draw(&paint);
    let wrong = (used.chunks(4).zip(fresh.chunks(4)))
        .filter(|(used, fresh)| used != fresh)
        .count();
    assert_eq!(wrong, 0, "pixels of earlier pages are left");
}

#[test]
fn a_page_looks_the_same_with_and_without_tiles_at_each_pixel() {
    let Some(context) = context() else {
        return;
    };
    let page = |height: f32, glass: bool| {
        let mut paint = PaintContext::new();
        // Glass on something opaque can be in tiles.
        let ground = Rect::from_xywh(0., 0., SIDE as f32, 60. * height);
        paint.fill_rect(ground, Color::rgb(0.95, 1., 0.9));
        for index in 0..60 {
            let origin = Point::new(0., index as f32 * height);
            paint.draw_display_list(origin, row(index, 0));
        }
        if glass {
            let rect = Rect::from_xywh(60.25, 200.5, 200., 60.);
            paint.backdrop_filter_rounded_rect(rect, 12., 6., Color::WHITE.with_opacity(0.3));
        }
        paint
    };
    for (scale, glass) in [
        (1000, false),
        (2000, false),
        (2000, true),
        (3000, true),
        (1250, false),
        (1250, true),
        (1500, false),
        (1500, true),
        (1750, false),
        (1750, true),
    ] {
        let mut target = Target::new(&context, scale);
        // At 1x and 2x also at fractions of a pixel.
        let height = if scale == 3000 { ROW } else { ROW + 0.25 };
        let bounds = Rect::from_xywh(0., 0., SIDE as f32, 60. * height);
        let list = page(height, glass).into_cached_layer(bounds);
        assert!(list.raster_cache_bounds().is_some());
        // The later steps are even, so that the next tiles are drawn ahead.
        for pixels in [0, 1, 2, 3, 35, 120, 200, 280, 360, 440, 520, 1500] {
            let origin = Point::new(0., -(pixels as f32) * 1000. / scale as f32);
            let worst = |a: &[u8], b: &[u8]| (a.iter().zip(b)).map(|(a, b)| a.abs_diff(*b)).max();
            let mut tiles = PaintContext::new();
            tiles.draw_display_list(origin, list.clone());
            let used = target.draw(&tiles);
            let fresh = Target::new(&context, scale).draw(&tiles);
            let worst_used = worst(&used, &fresh);
            assert!(
                worst_used <= Some(2),
                "{worst_used:?} at {pixels} of {scale}"
            );
            let mut flat = PaintContext::new();
            flat.draw_display_list(origin, page(height, glass).into_display_list());
            let flat = Target::new(&context, scale).draw(&flat);
            let worst_flat = worst(&used, &flat);
            // Blurred in a tile, colors are rounded once more.
            let limit = if glass { 12 } else { 3 };
            assert!(
                worst_flat <= Some(limit),
                "{worst_flat:?} at {pixels} of {scale}, {glass}"
            );
        }
    }
}

#[test]
fn what_is_halfway_between_pixels_moves_with_the_page() {
    let Some(context) = context() else {
        return;
    };
    // At 1.25 and 1.5, a whole distance from the origin can be on half a pixel.
    let page = || {
        let mut paint = PaintContext::new();
        paint.fill_rect(
            Rect::from_xywh(0., 0., 900., 900.),
            Color::rgb(0.95, 1., 0.9),
        );
        for index in 0..60 {
            let (x, y) = (index as f32 * 14., index as f32 * 15.);
            for column in 0..3 {
                let x = (x + column as f32 * 301.) % 860.;
                let label = format!("Item {index}");
                paint.draw_text(Point::new(x, y), &label, Color::BLACK, 13.);
                paint.push_clip(Rect::from_xywh(x + 50., y + 1., 7., 11.));
                paint.fill_rect(Rect::from_xywh(x, y, 90., 15.), Color::BLUE);
                paint.pop_clip();
                paint.draw_icon(
                    Rect::from_xywh(x + 62., y + 1., 13., 13.),
                    ALL_ICONS[20],
                    IconStyle::default(),
                    Color::RED,
                );
            }
        }
        paint
    };
    for scale in [1000, 1250, 1500, 1750, 2000] {
        let mut target = Target::new(&context, scale);
        let side = (SIDE * scale / 1000) as usize;
        let list = page().into_cached_layer(Rect::from_xywh(0., 0., 900., 900.));
        let mut first: Option<Vec<u8>> = None;
        for pixels in [0usize, 1, 2, 3, 4, 5, 7, 61, 122, 183, 244] {
            let by = -(pixels as f32) * 1000. / scale as f32;
            let origin = Point::new(by, by);
            let mut tiles = PaintContext::new();
            tiles.draw_display_list(origin, list.clone());
            let used = target.draw(&tiles);
            let mut flat = PaintContext::new();
            flat.draw_display_list(origin, page().into_display_list());
            let flat = Target::new(&context, scale).draw(&flat);
            let different = |a: &[u8], b: &[u8]| {
                (a.iter().zip(b))
                    .filter(|(a, b)| a.abs_diff(**b) > 3)
                    .count()
            };
            assert_eq!(different(&used, &flat), 0, "tiles, {pixels} of {scale}");
            // The same picture as in the beginning, but for where it is. Icons
            // that begin outside of the window are rounded to the other side.
            let first = first.get_or_insert_with(|| flat.clone());
            let edge = 40;
            for y in edge..side - pixels {
                let row = |picture: &[u8], x: usize, y: usize| {
                    picture[(y * side + x) * 4..][..(side - pixels - edge) * 4].to_vec()
                };
                let (now, then) = (row(&flat, edge, y), row(first, pixels + edge, y + pixels));
                assert_eq!(different(&now, &then), 0, "line {y}, {pixels} of {scale}");
            }
        }
    }
}
