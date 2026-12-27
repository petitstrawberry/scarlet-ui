//! SVG pictures, drawn at the resolution of the screen.

use crate::buffer::Buffer;
use crate::color::Color;
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::os::Mutex;
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::ImageFit;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::fmt;
use resvg::{tiny_skia, usvg};

/// Longest side of the pixels drawn for a picture. Beyond it, they are enlarged.
const MAX_SIDE: u32 = 4096;
/// Pixels kept for a picture besides the ones drawn last.
const MAX_KEPT_PIXELS: usize = 4 << 20;
const MAX_KEPT: usize = 8;

/// Why a file could not be read as an SVG picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgError(String);

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for SvgError {}

/// A parsed SVG picture.
///
/// Clones share the picture and the pixels drawn for it. Reading a picture
/// again for every build would draw it again as well, so keep it in a state, a
/// field or a static:
///
/// ```
/// use scarlet_ui_core::{Svg, SvgImage, View};
/// use std::sync::LazyLock;
///
/// static LOGO: LazyLock<SvgImage> = LazyLock::new(|| {
///     SvgImage::from_bytes(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8">
///         <circle cx="4" cy="4" r="4" fill="teal"/>
///     </svg>"#)
///     .expect("the logo is a valid picture")
/// });
///
/// fn logo() -> impl View + Clone {
///     Svg::new(LOGO.clone())
/// }
/// ```
#[derive(Clone)]
pub struct SvgImage(Arc<Picture>);

struct Picture {
    tree: usvg::Tree,
    drawn: Mutex<Vec<(Drawing, Arc<Buffer>)>>,
}

/// What of a picture is drawn onto how many pixels.
#[derive(Clone, Copy, PartialEq)]
struct Drawing {
    width: u32,
    height: u32,
    /// In the coordinates of the picture.
    part: Rect,
    tint: Option<Color>,
}

impl fmt::Debug for SvgImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SvgImage")
            .field("size", &self.size())
            .finish_non_exhaustive()
    }
}

impl SvgImage {
    /// Read a picture from the bytes of an `.svg` or `.svgz` file.
    ///
    /// Text and embedded bitmaps are left out, and files that the picture
    /// refers to are not opened.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SvgError> {
        let mut options = usvg::Options::default();
        // The default opens files that the picture names.
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree =
            usvg::Tree::from_data(bytes, &options).map_err(|error| SvgError(error.to_string()))?;
        Ok(Self(Arc::new(Picture {
            tree,
            drawn: Mutex::new(Vec::new()),
        })))
    }

    /// Read a picture from a file.
    pub fn from_path(path: impl AsRef<std::path::Path>) -> Result<Self, SvgError> {
        let bytes = std::fs::read(path).map_err(|error| SvgError(error.to_string()))?;
        Self::from_bytes(&bytes)
    }

    /// The size that the picture gives itself.
    pub fn size(&self) -> Size {
        let size = self.0.tree.size();
        Size::new(size.width(), size.height())
    }

    /// The pixels of a part of the picture, drawn unless they still are there.
    fn pixels(&self, drawing: Drawing) -> Option<Arc<Buffer>> {
        let mut drawn = self.0.drawn.lock();
        if let Some(index) = drawn.iter().position(|(other, _)| *other == drawing) {
            let entry = drawn.remove(index);
            let buffer = Arc::clone(&entry.1);
            drawn.push(entry);
            return Some(buffer);
        }
        // Another color needs only the coverage of what is there already.
        let shape = Drawing {
            tint: None,
            ..drawing
        };
        let same_shape = drawn.iter().find(|(other, _)| {
            Drawing {
                tint: None,
                ..*other
            } == shape
        });
        let pixels = match (drawing.tint, same_shape) {
            (Some(tint), Some((_, buffer))) => recolored(buffer.as_slice(), tint),
            _ => {
                let pixels = self.draw(drawing)?;
                match drawing.tint {
                    Some(tint) => recolored(&pixels, tint),
                    None => pixels,
                }
            }
        };
        let buffer = Arc::new(Buffer::from_pixel_data(
            pixels,
            drawing.width,
            drawing.height,
        ));
        drawn.push((drawing, Arc::clone(&buffer)));
        let kept = |drawn: &[(Drawing, Arc<Buffer>)]| {
            let older = &drawn[..drawn.len() - 1];
            older
                .iter()
                .map(|(drawing, _)| drawing.width as usize * drawing.height as usize)
                .sum::<usize>()
        };
        while drawn.len() > MAX_KEPT || kept(&drawn) > MAX_KEPT_PIXELS {
            drawn.remove(0);
        }
        Some(buffer)
    }

    fn draw(&self, drawing: Drawing) -> Option<Vec<u32>> {
        let mut pixmap = tiny_skia::Pixmap::new(drawing.width, drawing.height)?;
        let part = drawing.part;
        let transform = tiny_skia::Transform::from_translate(-part.left(), -part.top()).post_scale(
            drawing.width as f32 / part.size.width,
            drawing.height as f32 / part.size.height,
        );
        resvg::render(&self.0.tree, transform, &mut pixmap.as_mut());
        Some(
            pixmap
                .pixels()
                .iter()
                .map(|pixel| {
                    let pixel = pixel.demultiply();
                    u32::from_be_bytes([pixel.alpha(), pixel.red(), pixel.green(), pixel.blue()])
                })
                .collect(),
        )
    }
}

/// The coverage of `pixels` in one color.
fn recolored(pixels: &[u32], tint: Color) -> Vec<u32> {
    let [alpha, red, green, blue] = tint.to_bgra().to_be_bytes();
    // The alpha of a tint is applied when the pixels are composited.
    debug_assert_eq!(alpha, 255);
    pixels
        .iter()
        .map(|pixel| (pixel & 0xff00_0000) | u32::from_be_bytes([0, red, green, blue]))
        .collect()
}

/// A view that shows an SVG picture.
///
/// The picture has its own size unless the views around it ask for another,
/// for instance with a [`frame`](crate::ViewExt::frame), and stays sharp at
/// every size. It shrinks to fit into less room.
#[derive(Clone)]
pub struct Svg {
    image: SvgImage,
    fit_mode: ImageFit,
    tint: Option<Color>,
}

impl Svg {
    /// Show a picture, all of it and in its proportions.
    pub fn new(image: SvgImage) -> Self {
        Self {
            image,
            fit_mode: ImageFit::Contain,
            tint: None,
        }
    }

    /// Set how the picture fits into the view.
    pub fn fit_mode(mut self, mode: ImageFit) -> Self {
        self.fit_mode = mode;
        self
    }

    /// Draw everything in one color and keep only the shapes, as for icons.
    pub fn tint(mut self, color: Color) -> Self {
        self.tint = Some(color);
        self
    }
}

impl View for Svg {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            SvgRenderObject {
                view: self.clone(),
                size: Size::ZERO,
            },
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct SvgRenderObject {
    view: Svg,
    size: Size,
}

impl SvgRenderObject {
    /// Where the picture is painted within the view, and what part of it.
    fn placement(&self) -> (Rect, Rect) {
        let picture = self.view.image.size();
        let all = Rect::new(Point::ZERO, picture);
        let (x, y) = (
            self.size.width / picture.width,
            self.size.height / picture.height,
        );
        let scale = match self.view.fit_mode {
            ImageFit::Fill => return (Rect::new(Point::ZERO, self.size), all),
            ImageFit::Contain => x.min(y),
            ImageFit::Cover => x.max(y),
            ImageFit::None => 1.0,
        };
        // Along each side, what is shown is centered in the view and in the picture.
        let (width, height) = (
            (picture.width * scale).min(self.size.width),
            (picture.height * scale).min(self.size.height),
        );
        let part = Size::new(width / scale, height / scale);
        (
            Rect::from_xywh(
                (self.size.width - width) * 0.5,
                (self.size.height - height) * 0.5,
                width,
                height,
            ),
            Rect::from_xywh(
                (picture.width - part.width) * 0.5,
                (picture.height - part.height) * 0.5,
                part.width,
                part.height,
            ),
        )
    }
}

impl ElementRenderObject for SvgRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let picture = self.view.image.size();
        let mut size = picture;
        match self.view.fit_mode {
            ImageFit::None => {}
            ImageFit::Contain => {
                let scale = (constraints.min_width / picture.width)
                    .max(constraints.min_height / picture.height)
                    .max(1.0)
                    .min(constraints.max_width / picture.width)
                    .min(constraints.max_height / picture.height);
                size = Size::new(picture.width * scale, picture.height * scale);
            }
            ImageFit::Cover | ImageFit::Fill => {
                let (width, height) = (constraints.max_width, constraints.max_height);
                size = match (width.is_finite(), height.is_finite()) {
                    (true, true) => Size::new(width, height),
                    (true, false) => Size::new(width, width * picture.height / picture.width),
                    (false, true) => Size::new(height * picture.width / picture.height, height),
                    (false, false) => picture,
                };
            }
        }
        self.size = Size::new(
            size.width
                .min(constraints.max_width)
                .max(constraints.min_width),
            size.height
                .min(constraints.max_height)
                .max(constraints.min_height),
        );
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        if self.size.width <= 0.0 || self.size.height <= 0.0 {
            return false;
        }
        let (mut target, part) = self.placement();
        // Whole pixels for whole pixels, so that nothing is resampled.
        let scale = crate::graphics::current_scale_milli() as f32 / 1000.0;
        let pixels = |length: f32| ((length * scale) as u32).max(1);
        let (width, height) = (pixels(target.size.width), pixels(target.size.height));
        let shrink = (MAX_SIDE as f32 / width.max(height) as f32).min(1.0);
        let Some(buffer) = self.view.image.pixels(Drawing {
            width: ((width as f32 * shrink) as u32).max(1),
            height: ((height as f32 * shrink) as u32).max(1),
            part,
            tint: self.view.tint.map(|tint| tint.with_opacity(1.0)),
        }) else {
            return false;
        };
        target.origin = Point::new(origin.x + target.left(), origin.y + target.top());
        let source = Rect::from_xywh(0.0, 0.0, buffer.width() as f32, buffer.height() as f32);
        let opacity = self.view.tint.map_or(1.0, |tint| tint.a);
        ctx.draw_buffer_rect_shared(target, source, buffer, opacity);
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(view) = new_view.as_any().downcast_ref::<Svg>() else {
            return UpdateResult::Replaced;
        };
        if Arc::ptr_eq(&self.view.image.0, &view.image.0)
            && self.view.fit_mode == view.fit_mode
            && self.view.tint == view.tint
        {
            return UpdateResult::NoChange;
        }
        self.view = view.clone();
        UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}

#[cfg(test)]
#[path = "svg_tests.rs"]
mod tests;
