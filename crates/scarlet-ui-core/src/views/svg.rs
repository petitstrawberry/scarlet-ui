//! Pictures in SVG files, drawn at the resolution of the screen.

use super::pixels::{color_edges, recolored};
use crate::buffer::Buffer;
use crate::color::Color;
use crate::element::LayoutConstraints;
use crate::geometry::{Point, Rect, Size};
use crate::os::Mutex;
use crate::renderer::PaintContext;
use crate::views::ImageFit;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use resvg::{tiny_skia, usvg};

/// Longest side of the pixels drawn for a picture. Beyond it, they are enlarged.
const MAX_SIDE: u32 = 4096;
/// Pixels kept for a picture besides the ones drawn last.
const MAX_KEPT_PIXELS: usize = 4 << 20;
const MAX_KEPT: usize = 8;

/// A parsed picture and the pixels drawn for it.
pub(super) struct Picture {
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

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("size", &self.size())
            .finish_non_exhaustive()
    }
}

impl Picture {
    pub(super) fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut options = usvg::Options::default();
        // The default opens files that the picture names.
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_data(bytes, &options).map_err(|error| error.to_string())?;
        Ok(Self {
            tree,
            drawn: Mutex::new(Vec::new()),
        })
    }

    /// The size that the picture gives itself.
    pub(super) fn size(&self) -> Size {
        let size = self.tree.size();
        Size::new(size.width(), size.height())
    }

    /// The pixels of a part of the picture, drawn unless they still are there.
    fn pixels(&self, drawing: Drawing) -> Option<Arc<Buffer>> {
        let mut drawn = self.drawn.lock();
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
        resvg::render(&self.tree, transform, &mut pixmap.as_mut());
        let mut pixels = pixmap
            .pixels()
            .iter()
            .map(|pixel| {
                let pixel = pixel.demultiply();
                u32::from_be_bytes([pixel.alpha(), pixel.red(), pixel.green(), pixel.blue()])
            })
            .collect::<Vec<_>>();
        color_edges(&mut pixels, drawing.width as usize);
        Some(pixels)
    }
}

/// Where a picture is painted within a view, and what part of it.
fn placement(picture: Size, size: Size, fit_mode: ImageFit) -> (Rect, Rect) {
    let all = Rect::new(Point::ZERO, picture);
    let (x, y) = (size.width / picture.width, size.height / picture.height);
    let scale = match fit_mode {
        ImageFit::Fill => return (Rect::new(Point::ZERO, size), all),
        ImageFit::Contain => x.min(y),
        ImageFit::Cover => x.max(y),
        ImageFit::None => 1.0,
    };
    // Along each side, what is shown is centered in the view and in the picture.
    let (width, height) = (
        (picture.width * scale).min(size.width),
        (picture.height * scale).min(size.height),
    );
    let part = Size::new(width / scale, height / scale);
    (
        Rect::from_xywh(
            (size.width - width) * 0.5,
            (size.height - height) * 0.5,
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

/// A picture is sharp at every size, so unlike a bitmap it also grows into the
/// room that it has to fill.
pub(super) fn layout(picture: Size, fit_mode: ImageFit, constraints: LayoutConstraints) -> Size {
    let size = match fit_mode {
        ImageFit::None => picture,
        ImageFit::Contain => {
            let scale = (constraints.min_width / picture.width)
                .max(constraints.min_height / picture.height)
                .max(1.0)
                .min(constraints.max_width / picture.width)
                .min(constraints.max_height / picture.height);
            Size::new(picture.width * scale, picture.height * scale)
        }
        ImageFit::Cover | ImageFit::Fill => {
            let (width, height) = (constraints.max_width, constraints.max_height);
            match (width.is_finite(), height.is_finite()) {
                (true, true) => Size::new(width, height),
                (true, false) => Size::new(width, width * picture.height / picture.width),
                (false, true) => Size::new(height * picture.width / picture.height, height),
                (false, false) => picture,
            }
        }
    };
    Size::new(
        size.width
            .min(constraints.max_width)
            .max(constraints.min_width),
        size.height
            .min(constraints.max_height)
            .max(constraints.min_height),
    )
}

impl Picture {
    pub(super) fn paint(
        &self,
        ctx: &mut PaintContext<'_>,
        origin: Point,
        size: Size,
        fit_mode: ImageFit,
        tint: Option<Color>,
    ) -> bool {
        if size.width <= 0.0 || size.height <= 0.0 {
            return false;
        }
        let (mut target, part) = placement(self.size(), size, fit_mode);
        // Whole pixels for whole pixels, so that nothing is resampled.
        let scale = crate::graphics::current_scale_milli() as f32 / 1000.0;
        let pixels = |length: f32| ((length * scale) as u32).max(1);
        let (width, height) = (pixels(target.size.width), pixels(target.size.height));
        let shrink = (MAX_SIDE as f32 / width.max(height) as f32).min(1.0);
        let Some(buffer) = self.pixels(Drawing {
            width: ((width as f32 * shrink) as u32).max(1),
            height: ((height as f32 * shrink) as u32).max(1),
            part,
            tint: tint.map(|tint| tint.with_opacity(1.0)),
        }) else {
            return false;
        };
        target.origin = Point::new(origin.x + target.left(), origin.y + target.top());
        let source = Rect::from_xywh(0.0, 0.0, buffer.width() as f32, buffer.height() as f32);
        let opacity = tint.map_or(1.0, |tint| tint.a);
        ctx.draw_buffer_rect_shared(target, source, buffer, opacity);
        true
    }
}

#[cfg(test)]
#[path = "svg_tests.rs"]
mod tests;
