use super::*;
use crate::color::AdaptiveColor;
use crate::element::{ElementRenderObject, UpdateResult};
use crate::renderer::PaintCommand;
use crate::views::image::{Image, ImageRenderObject, ImageSource, VectorImageData};

const HALVES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10">
    <rect width="10" height="10" fill="#f00"/>
    <rect x="10" width="10" height="10" fill="#00f" fill-opacity="0.5"/>
</svg>"##;

fn halves() -> Image {
    Image::try_from_bytes(HALVES).unwrap()
}

fn object(view: Image, constraints: LayoutConstraints) -> ImageRenderObject {
    let mut object = ImageRenderObject {
        tint: view.tint.map(AdaptiveColor::current),
        ..ImageRenderObject::new(view.source, view.fit_mode)
    };
    object.layout(constraints);
    object
}

fn picture(source: &ImageSource) -> &Picture {
    let ImageSource::Vector(VectorImageData { svg: Some(svg), .. }) = source else {
        panic!("not a picture");
    };
    svg
}

/// Where the picture is painted, its pixels, and its opacity.
fn painted(object: &ImageRenderObject) -> (Rect, Arc<Buffer>, f32) {
    let mut ctx = PaintContext::new();
    assert!(object.paint(&mut ctx, Point::new(3.0, 4.0)));
    let [PaintCommand::DrawBufferRect { dst, opacity, .. }] = ctx.commands() else {
        panic!("one picture");
    };
    let buffer = picture(&object.source)
        .drawn
        .lock()
        .last()
        .unwrap()
        .1
        .clone();
    assert_eq!(ctx.buffers()[0].as_buffer().identity(), buffer.identity());
    (*dst, buffer, *opacity)
}

fn loose(width: f32, height: f32) -> LayoutConstraints {
    LayoutConstraints::loose(width, height)
}

#[test]
fn pixels_follow_the_scale_of_the_screen() {
    let object = object(halves(), LayoutConstraints::tight(40.0, 20.0));
    for (scale, width) in [(1000, 40), (1500, 60), (2000, 80)] {
        crate::graphics::set_current_scale_milli(scale);
        let (target, buffer, _) = painted(&object);
        assert_eq!(target, Rect::from_xywh(3.0, 4.0, 40.0, 20.0));
        assert_eq!((buffer.width(), buffer.height()), (width, width / 2));
        let row = &buffer.as_slice()[..width as usize];
        // Straight alpha, and no soft edge between whole pixels.
        assert!(row[..row.len() / 2].iter().all(|p| *p == 0xffff_0000));
        assert!(
            row[row.len() / 2..]
                .iter()
                .all(|p| *p & 0xff_ffff == 0xff && (127..=128).contains(&(p >> 24)))
        );
    }
    crate::graphics::set_current_scale_milli(1000);
}

#[test]
fn a_picture_has_its_own_size_unless_asked_for_another() {
    let size = |mode, constraints| object(halves().fit_mode(mode), constraints).size;
    let infinite = f32::INFINITY;
    for (mode, constraints, expected) in [
        (ImageFit::Contain, loose(500.0, 500.0), (20.0, 10.0)),
        (ImageFit::Contain, loose(infinite, infinite), (20.0, 10.0)),
        (ImageFit::Contain, loose(500.0, 5.0), (10.0, 5.0)),
        (
            ImageFit::Contain,
            LayoutConstraints::tight(50.0, 50.0),
            (50.0, 50.0),
        ),
        // A frame with only a width.
        (
            ImageFit::Contain,
            LayoutConstraints::new(100.0, 100.0, 0.0, infinite),
            (100.0, 50.0),
        ),
        (ImageFit::Cover, loose(60.0, infinite), (60.0, 30.0)),
        (ImageFit::Fill, loose(60.0, 40.0), (60.0, 40.0)),
        (ImageFit::None, loose(500.0, 6.0), (20.0, 6.0)),
    ] {
        assert_eq!(
            size(mode, constraints),
            Size::new(expected.0, expected.1),
            "{mode:?} {constraints:?}"
        );
    }
}

#[test]
fn fit_modes_place_and_crop_the_picture() {
    let paint = |mode| {
        let view = halves().fit_mode(mode);
        painted(&object(view, LayoutConstraints::tight(20.0, 20.0)))
    };
    let (target, buffer, _) = paint(ImageFit::Contain);
    assert_eq!(target, Rect::from_xywh(3.0, 9.0, 20.0, 10.0));
    assert_eq!((buffer.width(), buffer.height()), (20, 10));
    let (target, buffer, _) = paint(ImageFit::None);
    assert_eq!(target, Rect::from_xywh(3.0, 9.0, 20.0, 10.0));
    assert_eq!((buffer.width(), buffer.height()), (20, 10));
    for mode in [ImageFit::Fill, ImageFit::Cover] {
        // Cover shows the middle, which has as much of either half.
        let (target, buffer, _) = paint(mode);
        assert_eq!(target, Rect::from_xywh(3.0, 4.0, 20.0, 20.0));
        assert_eq!((buffer.width(), buffer.height()), (20, 20));
        assert_eq!(buffer.as_slice()[9], 0xffff_0000);
        assert_eq!(buffer.as_slice()[10] & 0xff_ffff, 0xff);
    }
}

#[test]
fn clones_share_their_pixels_and_a_tint_only_recolors() {
    let image = halves();
    let tight = LayoutConstraints::tight(20.0, 10.0);
    let first = painted(&object(image.clone(), tight)).1;
    let second = painted(&object(image.clone(), tight)).1;
    assert!(Arc::ptr_eq(&first, &second));

    let green = Color::GREEN.with_opacity(0.25);
    let tinted = object(image.clone().tint(green), tight);
    let (_, buffer, opacity) = painted(&tinted);
    assert_eq!(opacity, 0.25);
    for (tinted, plain) in buffer.as_slice().iter().zip(first.as_slice()) {
        assert_eq!(*tinted, (plain & 0xff00_0000) | 0xff00);
    }
    // A fade of the tint keeps the pixels.
    let faded = image.tint(green.with_opacity(0.5));
    assert!(Arc::ptr_eq(&painted(&object(faded, tight)).1, &buffer));
}

#[test]
fn few_pixels_are_kept_while_the_size_changes() {
    let image = halves();
    for width in [2000.0, 2001.0, 2002.0, 2003.0]
        .into_iter()
        .chain((1..20).map(|w| w as f32))
    {
        let tight = LayoutConstraints::tight(width, 1000.0);
        painted(&object(image.clone().fit_mode(ImageFit::Fill), tight));
        let drawn = picture(&image.source).drawn.lock();
        assert!(drawn.len() <= MAX_KEPT);
        let older = &drawn[..drawn.len() - 1];
        let pixels = older.iter().map(|(d, _)| (d.width * d.height) as usize);
        assert!(pixels.sum::<usize>() <= MAX_KEPT_PIXELS);
    }
}

#[test]
fn a_huge_picture_is_drawn_smaller_and_enlarged() {
    let object = object(halves(), LayoutConstraints::tight(20_000.0, 10_000.0));
    let (target, buffer, _) = painted(&object);
    assert_eq!(target.size, Size::new(20_000.0, 10_000.0));
    assert_eq!((buffer.width(), buffer.height()), (4096, 2048));
}

#[test]
fn updates_compare_the_picture_by_identity() {
    let image = halves();
    let mut object = object(image.clone(), loose(100.0, 100.0));
    let view = image.clone();
    assert!(matches!(object.update(&view), UpdateResult::NoChange));
    let view = view.tint(Color::RED);
    assert!(matches!(object.update(&view), UpdateResult::Updated));
    assert!(matches!(
        object.update(&halves().tint(Color::RED)),
        UpdateResult::Updated
    ));
}

#[test]
fn broken_files_are_errors_and_other_files_are_not_opened() {
    assert!(Image::try_from_bytes(b"not a picture").is_err());
    assert!(Image::try_from_bytes(b"").is_err());
    assert!(Image::try_from_path("/nowhere/at-all.svg").is_err());

    let other = std::env::temp_dir().join(alloc::format!("scarlet-{}.svg", std::process::id()));
    std::fs::write(&other, HALVES).unwrap();
    let source = alloc::format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
            viewBox="0 0 20 10"><image width="20" height="10" xlink:href="{}"/></svg>"#,
        other.display()
    );
    let image = Image::try_from_bytes(source.as_bytes()).unwrap();
    std::fs::remove_file(&other).unwrap();
    let (_, buffer, _) = painted(&object(image, loose(100.0, 100.0)));
    assert!(buffer.as_slice().iter().all(|pixel| *pixel == 0));
}

#[test]
fn pictures_can_be_kept_in_statics() {
    fn shared<T: Send + Sync>() {}
    shared::<Image>();
}
