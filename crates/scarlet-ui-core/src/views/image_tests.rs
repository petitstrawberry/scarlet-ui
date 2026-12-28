//! Reading files of every kind, colors, and drawing bitmaps smaller.
use super::*;
use crate::element::LayoutConstraints;
use crate::renderer::PaintCommand;

const WIDTH: usize = 9;
const HEIGHT: usize = 7;

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("image/testdata/", $name, ".png"))
    };
}

fn bitmap(bytes: &[u8]) -> BitmapImage {
    BitmapImage::from_bytes(bytes).unwrap()
}

/// Compare with a formula for the red, green, blue and alpha of a pixel.
/// The color of invisible pixels is not of interest.
fn check(name: &str, bytes: &[u8], expected: impl Fn(usize, usize) -> [usize; 4]) {
    let image = bitmap(bytes);
    assert_eq!((image.width(), image.height()), (9, 7), "{name}");
    for (index, pixel) in image.pixels().iter().enumerate() {
        let (x, y) = (index % WIDTH, index / WIDTH);
        let [alpha, red, green, blue] = pixel.to_be_bytes().map(usize::from);
        let expected = expected(x, y);
        if alpha == 0 {
            assert_eq!(expected[3], 0, "{name} {x},{y}");
        } else {
            assert_eq!([red, green, blue, alpha], expected, "{name} {x},{y}");
        }
    }
}

#[test]
fn every_kind_of_png_has_the_right_pixels() {
    let alpha = |x: usize, y: usize| [0, 128, 255][(x + y) % 3];
    let rgb = |x, y| [x * 28, y * 40, 255 - x * 28, 255];
    let rgba = |x, y| [x * 28, y * 40, 255 - x * 28, alpha(x, y)];
    let gray = |x, y| [(x + y) * 17, (x + y) * 17, (x + y) * 17, 255];
    let bits = |x, y| [[0, 0, 0, 255], [255; 4]][(x + y) % 2];
    check("rgba8", file!("rgba8"), rgba);
    check("rgba16", file!("rgba16"), rgba);
    check("rgba8 interlaced", file!("rgba8_interlaced"), rgba);
    check("rgb8", file!("rgb8"), rgb);
    check("rgb16", file!("rgb16"), rgb);
    check("rgb8 key", file!("rgb8_key"), |x, y| {
        let [red, green, blue, _] = rgb(x, y);
        [red, green, blue, if (x, y) == (2, 3) { 0 } else { 255 }]
    });
    check("gray8", file!("gray8"), gray);
    check("gray4", file!("gray4"), gray);
    check("gray1", file!("gray1"), bits);
    check("gray1 interlaced", file!("gray1_interlaced"), bits);
    check("gray alpha", file!("gray_alpha8"), |x, y| {
        let [red, green, blue, _] = gray(x, y);
        [red, green, blue, alpha(x, y)]
    });
    let palette = |alphas: [usize; 3]| {
        move |x: usize, y: usize| {
            let index = (x + y) % 3;
            let mut color = [0; 4];
            color[index] = 255;
            color[3] = alphas[index];
            color
        }
    };
    check("palette8", file!("palette8"), palette([255; 3]));
    check("palette2", file!("palette2"), palette([0, 128, 255]));
}

#[test]
fn broken_files_are_errors_and_placeholders() {
    let file = file!("rgba8");
    // A file that ends too early or is damaged must not panic.
    for length in 0..file.len() {
        let _ = Image::from_bytes(&file[..length]);
        let mut damaged = file.to_vec();
        damaged[length] ^= 0x55;
        let _ = Image::from_bytes(&damaged);
    }
    assert!(Image::try_from_bytes(&file[..40]).is_err());
    assert!(Image::try_from_bytes(b"GIF89a").is_err());
    assert!(BitmapImage::from_jpeg_bytes(file).is_none());
    assert!(Image::try_from_path("/nowhere/at-all.png").is_err());
    assert!(matches!(
        Image::from_bytes(b"").source(),
        ImageSource::Placeholder { .. }
    ));
}

#[test]
fn invisible_pixels_take_the_color_of_the_edge() {
    let mut pixels = vec![0, 0, 0, 0xffff_0000, 0x0000_ff00, 0, 0, 0, 0xff00_00ff];
    pixels::color_edges(&mut pixels, 3);
    assert_eq!(pixels[0], 0x00ff_0000);
    assert_eq!(pixels[3], 0xffff_0000);
    assert_eq!(pixels[4], 0x007f_007f, "between both");
    assert_eq!(pixels[2], 0, "next to no visible one");
}

#[test]
fn halves_weigh_colors_by_their_alpha() {
    let half = |pixels: Vec<u32>, width, height| {
        let half = pixels::halved(&Buffer::from_pixel_data(pixels, width, height));
        (half.width(), half.height(), half.as_slice().to_vec())
    };
    let (red, clear, blue) = (0xffff_0000, 0x0000_ff00, 0xff00_00ff);
    assert_eq!(
        half(vec![red, clear, red, clear], 2, 2),
        (1, 1, vec![0x80ff_0000])
    );
    assert_eq!(
        half(vec![red, red, blue, blue, blue], 5, 1),
        (2, 1, vec![red, blue])
    );
    assert_eq!(half(vec![clear; 4], 2, 2), (1, 1, vec![clear]));
    assert_eq!(half(vec![u32::MAX; 9], 3, 3), (1, 1, vec![u32::MAX]));
}

fn painted(image: &Image, side: f32) -> (Rect, Rect, Arc<Buffer>, f32) {
    let mut object = ImageRenderObject {
        tint: image.tint.map(AdaptiveColor::current),
        ..ImageRenderObject::new(image.source.clone(), image.fit_mode)
    };
    object.layout(LayoutConstraints::tight(side, side));
    let mut ctx = PaintContext::new();
    assert!(object.paint(&mut ctx, Point::ZERO));
    let [
        PaintCommand::DrawBufferRect {
            dst, src, opacity, ..
        },
    ] = ctx.commands()
    else {
        panic!("one bitmap");
    };
    let crate::renderer::PaintBuffer::Shared(buffer) = &ctx.buffers()[0] else {
        panic!("shared pixels");
    };
    (*dst, *src, Arc::clone(buffer), *opacity)
}

#[test]
fn small_drawings_use_the_smallest_half_with_enough_pixels() {
    let image = Image::from_raw(vec![0xff12_3456; 512 * 512], 512, 512);
    for (side, scale, pixels) in [
        (600.0, 1000, 512),
        (257.0, 1000, 512),
        (256.0, 1000, 256),
        (32.0, 1000, 32),
        (20.0, 1000, 32),
        (32.0, 2000, 64),
        (0.1, 1000, 1),
    ] {
        crate::graphics::set_current_scale_milli(scale);
        let (dst, src, buffer, _) = painted(&image, side);
        assert_eq!(dst, Rect::from_xywh(0.0, 0.0, side, side));
        assert_eq!(buffer.width(), pixels, "{side} at {scale}");
        assert_eq!(src.size, Size::new(pixels as f32, pixels as f32));
        assert!(buffer.as_slice().iter().all(|pixel| *pixel == 0xff12_3456));
        assert!(Arc::ptr_eq(&buffer, &painted(&image.clone(), side).2));
    }
    crate::graphics::set_current_scale_milli(1000);
}

#[test]
fn a_tint_keeps_only_the_shape_of_a_bitmap() {
    let image = Image::from_bytes(file!("rgba8"));
    let tinted = image.clone().tint(Color::GREEN.with_opacity(0.5));
    let (_, _, buffer, opacity) = painted(&tinted, 20.0);
    assert_eq!(opacity, 0.5);
    let ImageSource::Bitmap(source) = image.source() else {
        panic!("a bitmap");
    };
    for (tinted, plain) in buffer.as_slice().iter().zip(source.pixels()) {
        assert_eq!(*tinted, (plain & 0xff00_0000) | 0xff00);
    }
    let faded = image.clone().tint(Color::GREEN);
    assert!(Arc::ptr_eq(&buffer, &painted(&faded, 20.0).2));
    assert!(!Arc::ptr_eq(&buffer, &painted(&image, 20.0).2));

    let mut object = ImageRenderObject::new(image.source.clone(), image.fit_mode);
    assert!(matches!(
        object.update(&image),
        crate::element::UpdateResult::NoChange
    ));
    assert!(matches!(
        object.update(&tinted),
        crate::element::UpdateResult::Updated
    ));
}
