//! Image View - Displays an image
//!
//! Image view renders pixel data from various sources.

mod loading;
mod pixels;
#[cfg(feature = "svg")]
#[path = "svg.rs"]
mod svg;

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::fmt;

use crate::buffer::Buffer;
use crate::color::{AdaptiveColor, Color};
use crate::element::{Element, ElementRenderObject, RenderElement};
use crate::geometry::{Point, Rect, Size};
use crate::os::Mutex;
use crate::renderer::PaintContext;
use crate::view::View;
use std::fs::File;
use std::io::Read;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;
use zune_png::PngDecoder;

pub use loading::{ImagePhase, ImagePhases};

/// Why an image could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageError(String);

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for ImageError {}

/// Image source
#[derive(Clone)]
pub enum ImageSource {
    /// From decoded bitmap image data
    Bitmap(BitmapImage),
    /// From runtime-rendered vector image data.
    Vector(VectorImageData),
    /// Solid color placeholder
    Placeholder { width: u32, height: u32 },
}

impl ImageSource {
    // Immutable shared sources can be compared without scanning their pixels
    // during every parent rebuild. A new allocation still requests repaint.
    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bitmap(a), Self::Bitmap(b)) => {
                a.width == b.width && a.height == b.height && Arc::ptr_eq(&a.data, &b.data)
            }
            (Self::Vector(a), Self::Vector(b)) => {
                a.width == b.width
                    && a.height == b.height
                    && Arc::ptr_eq(&a.triangles, &b.triangles)
                    && a.same_svg(b)
            }
            (
                Self::Placeholder {
                    width: aw,
                    height: ah,
                },
                Self::Placeholder {
                    width: bw,
                    height: bh,
                },
            ) => aw == bw && ah == bh,
            _ => false,
        }
    }
}

/// Decoded bitmap image data.
#[derive(Clone)]
pub struct BitmapImage {
    data: Arc<Buffer>,
    width: u32,
    height: u32,
    derived: Arc<Mutex<Derived>>,
}

/// What clones of a bitmap share besides its own pixels.
#[derive(Default)]
struct Derived {
    /// Each half as large as the one before, starting with half the bitmap.
    halves: Vec<Arc<Buffer>>,
    /// The level (0 is the bitmap itself) that was drawn last in one color.
    tinted: Option<(usize, u32, Arc<Buffer>)>,
}

impl BitmapImage {
    /// Create a decoded bitmap from shared BGRA pixel data.
    pub fn from_bgra(data: Vec<u32>, width: u32, height: u32) -> Self {
        Self {
            data: Arc::new(Buffer::from_pixel_data(data, width, height)),
            width,
            height,
            derived: Arc::new(Mutex::new(Derived::default())),
        }
    }

    /// Decode a JPEG or PNG file from a path.
    pub fn from_path(path: &str) -> Option<Self> {
        Self::from_bytes(&read_file(path)?).ok()
    }

    /// Decode the bytes of a JPEG or PNG file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ImageError> {
        match Format::of(bytes) {
            Format::Jpeg => {
                decode_jpeg(bytes).ok_or_else(|| ImageError("the JPEG file is broken".to_string()))
            }
            Format::Png => decode_png(bytes),
            Format::Other => Err(ImageError("neither a JPEG nor a PNG file".to_string())),
        }
    }

    /// Decode a JPEG image from memory.
    pub fn from_jpeg_bytes(bytes: &[u8]) -> Option<Self> {
        decode_jpeg(bytes)
    }

    /// Decode a PNG image from memory.
    pub fn from_png_bytes(bytes: &[u8]) -> Option<Self> {
        decode_png(bytes).ok()
    }

    /// The pixels for drawing the bitmap `shrink` times smaller.
    ///
    /// A sampler reads only the pixels next to a point, so leaving out more
    /// than every other one would make edges jagged. Halving the bitmap first
    /// averages them. This is done once for all sizes, and what is uploaded for
    /// drawing a large photo as a thumbnail is small.
    fn pixels_for(&self, shrink: f32, tint: Option<Color>) -> Arc<Buffer> {
        let mut level = 0;
        let mut rest = shrink;
        while rest >= 2.0 && self.width.max(self.height) >> level > 1 {
            rest *= 0.5;
            level += 1;
        }
        if level == 0 && tint.is_none() {
            return Arc::clone(&self.data);
        }
        let mut derived = self.derived.lock();
        self.halve(&mut derived, level);
        let buffer = match level {
            0 => &self.data,
            level => &derived.halves[level - 1],
        };
        let Some(tint) = tint else {
            return Arc::clone(buffer);
        };
        let color = tint.with_opacity(1.0).to_bgra();
        if let Some((at, of, tinted)) = &derived.tinted
            && (*at, *of) == (level, color)
        {
            return Arc::clone(tinted);
        }
        let tinted = Arc::new(Buffer::from_pixel_data(
            pixels::recolored(buffer.as_slice(), tint),
            buffer.width(),
            buffer.height(),
        ));
        derived.tinted = Some((level, color, Arc::clone(&tinted)));
        tinted
    }

    fn halve(&self, derived: &mut Derived, levels: usize) {
        while derived.halves.len() < levels {
            let half = pixels::halved(derived.halves.last().unwrap_or(&self.data));
            derived.halves.push(Arc::new(half));
        }
    }

    /// Halve the bitmap now until its longer side has at most `side` pixels.
    fn prepare(&self, side: u32) {
        let mut levels = 0;
        while self.width.max(self.height) >> levels > side {
            levels += 1;
        }
        self.halve(&mut self.derived.lock(), levels);
    }

    /// Get the image width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Get the image height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Get BGRA pixels.
    pub fn pixels(&self) -> &[u32] {
        self.data.as_slice()
    }
}

/// A colored triangle in a vector image mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorTriangle {
    /// First vertex in source coordinates.
    pub a: [f32; 2],
    /// Second vertex in source coordinates.
    pub b: [f32; 2],
    /// Third vertex in source coordinates.
    pub c: [f32; 2],
    /// Fill color for the triangle.
    pub color: Color,
}

/// Source data for a runtime-rendered vector image.
#[derive(Clone, Debug)]
pub struct VectorImageData {
    width: f32,
    height: f32,
    triangles: Arc<[VectorTriangle]>,
    #[cfg(feature = "svg")]
    svg: Option<Arc<svg::Picture>>,
}

impl VectorImageData {
    /// Create vector image data from source dimensions and a triangle mesh.
    ///
    /// # Arguments
    ///
    /// * `width` - Source coordinate width.
    /// * `height` - Source coordinate height.
    /// * `triangles` - Colored triangles in source coordinates.
    ///
    /// # Returns
    ///
    /// Shared vector image data suitable for use by one or more images.
    pub fn new(width: f32, height: f32, triangles: Vec<VectorTriangle>) -> Self {
        Self {
            width: width.max(0.0),
            height: height.max(0.0),
            triangles: Arc::from(triangles.into_boxed_slice()),
            #[cfg(feature = "svg")]
            svg: None,
        }
    }

    /// Read the bytes of an `.svg` or `.svgz` file.
    ///
    /// Text and embedded bitmaps are left out, and files that the picture
    /// refers to are not opened. The picture has no triangles; it is drawn at
    /// the resolution of the screen. Clones share what is drawn.
    #[cfg(feature = "svg")]
    pub fn from_svg_bytes(bytes: &[u8]) -> Result<Self, ImageError> {
        let picture = svg::Picture::from_bytes(bytes).map_err(ImageError)?;
        let size = picture.size();
        Ok(Self {
            svg: Some(Arc::new(picture)),
            ..Self::new(size.width, size.height, Vec::new())
        })
    }

    #[cfg(feature = "svg")]
    fn same_svg(&self, other: &Self) -> bool {
        match (&self.svg, &other.svg) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    #[cfg(not(feature = "svg"))]
    fn same_svg(&self, _: &Self) -> bool {
        true
    }

    /// Return the source coordinate width.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Return the source coordinate height.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Return the colored triangle mesh.
    pub fn triangles(&self) -> &[VectorTriangle] {
        &self.triangles
    }
}

/// Shows a JPEG, PNG or SVG picture, pixels, a triangle mesh, or a placeholder.
///
/// SVG pictures need the feature `svg`. Clones share the picture and what was
/// prepared for drawing it. Reading a file is not free, so read it once and
/// keep the image in a static, a state or a field. [`Image::load`] reads a file in
/// the background instead, and can be used in every build.
///
/// ```
/// use scarlet_ui_core::{Image, View, ViewExt};
/// use std::sync::LazyLock;
///
/// # const FILE: &[u8] = b"";
/// static LOGO: LazyLock<Image> = LazyLock::new(|| Image::from_bytes(FILE));
///
/// fn logo() -> impl View + Clone {
///     LOGO.clone().frame(64.0, 64.0)
/// }
/// ```
#[derive(Clone)]
pub struct Image {
    source: ImageSource,
    fit_mode: ImageFit,
    tint: Option<AdaptiveColor>,
    /// Set for a picture that is read in the background, instead of `source`.
    load: Option<Arc<loading::Load>>,
}

impl Image {
    /// Create an image view from an image source.
    ///
    /// # Arguments
    ///
    /// * `source` - Bitmap or placeholder source to display.
    ///
    /// # Returns
    ///
    /// An image view using [`ImageFit::Contain`] by default.
    pub fn new(source: ImageSource) -> Self {
        Self {
            source,
            fit_mode: ImageFit::Contain,
            tint: None,
            load: None,
        }
    }

    /// Read the bytes of a JPEG, PNG or SVG file, whatever it is.
    ///
    /// What cannot be read is shown as a placeholder.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::try_from_bytes(bytes).unwrap_or_else(|_| Self::placeholder(1, 1))
    }

    /// Read the bytes of a JPEG, PNG or SVG file, whatever it is.
    pub fn try_from_bytes(bytes: &[u8]) -> Result<Self, ImageError> {
        if Format::of(bytes) != Format::Other {
            return BitmapImage::from_bytes(bytes).map(Self::from_bitmap);
        }
        #[cfg(feature = "svg")]
        return VectorImageData::from_svg_bytes(bytes).map(Self::from_vector);
        #[cfg(not(feature = "svg"))]
        Err(ImageError(
            "neither a JPEG nor a PNG file; SVG files need the feature \"svg\"".to_string(),
        ))
    }

    /// Read a JPEG, PNG or SVG file.
    pub fn try_from_path(path: &str) -> Result<Self, ImageError> {
        let bytes =
            read_file(path).ok_or_else(|| ImageError("the file cannot be read".to_string()))?;
        Self::try_from_bytes(&bytes)
    }

    /// Create an image view from a JPEG, PNG or SVG file.
    ///
    /// Unsupported or unreadable files render as a placeholder.
    pub fn from_path(path: impl Into<String>) -> Self {
        Self::from_path_with_placeholder_size(path, 1, 1)
    }

    /// Create a new Image from a path with a placeholder size for failed loads.
    ///
    /// Unsupported or unreadable files render as a placeholder of the supplied
    /// size.
    pub fn from_path_with_placeholder_size(
        path: impl Into<String>,
        placeholder_width: u32,
        placeholder_height: u32,
    ) -> Self {
        let path = path.into();
        Self::try_from_path(&path)
            .unwrap_or_else(|_| Self::placeholder(placeholder_width, placeholder_height))
    }

    /// Create an image view from decoded bitmap data.
    pub fn from_bitmap(image: BitmapImage) -> Self {
        Self::new(ImageSource::Bitmap(image))
    }

    /// Create an image view from runtime-rendered vector data.
    ///
    /// The vector mesh is kept as source data and emitted during painting; it
    /// is not converted to a bitmap during the build.
    pub fn from_vector(data: VectorImageData) -> Self {
        Self::new(ImageSource::Vector(data))
    }

    /// Create an image view from raw BGRA pixel data.
    pub fn from_raw(data: Vec<u32>, width: u32, height: u32) -> Self {
        Self::from_bitmap(BitmapImage::from_bgra(data, width, height))
    }

    /// Create an image view from optional raw pixel data, falling back to a placeholder.
    pub fn from_optional_raw(data: Option<Vec<u32>>, width: u32, height: u32) -> Self {
        match data {
            Some(data) => Self::from_raw(data, width, height),
            None => Self::placeholder(width, height),
        }
    }

    /// Create a placeholder image view with specified dimensions.
    pub fn placeholder(width: u32, height: u32) -> Self {
        Self::new(ImageSource::Placeholder { width, height })
    }

    /// Set how the image should fit within its frame
    pub fn fit_mode(mut self, mode: ImageFit) -> Self {
        self.fit_mode = mode;
        self
    }

    /// Draw everything in one color and keep only the shapes, as for icons.
    pub fn tint(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.tint = Some(color.into());
        self
    }

    /// Return the configured image source.
    ///
    /// For an image that is read in the background, this is the placeholder.
    pub fn source(&self) -> &ImageSource {
        &self.source
    }

    /// Return the configured fit mode.
    pub fn get_fit_mode(&self) -> ImageFit {
        self.fit_mode
    }

    /// What can be shown now.
    fn current_source(&self) -> ImageSource {
        self.load
            .as_ref()
            .and_then(|load| load.source())
            .unwrap_or_else(|| self.source.clone())
    }
}

impl View for Image {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            ImageRenderObject {
                tint: self.tint.map(AdaptiveColor::current),
                ..ImageRenderObject::new(self.current_source(), self.fit_mode)
            },
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.load.iter().map(|load| load.listenable()).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// How the image should fit within its frame
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImageFit {
    /// Scale the image to fit within the frame while preserving aspect ratio
    Contain,
    /// Scale the image to fill the frame while preserving aspect ratio
    Cover,
    /// Stretch the image to fill the frame
    Fill,
    /// Display the image at its intrinsic size
    None,
}

/// Image RenderObject - handles image rendering
pub struct ImageRenderObject {
    source: ImageSource,
    fit_mode: ImageFit,
    tint: Option<Color>,
    size: Size,
    buffer: Option<Buffer>,
}

impl ImageRenderObject {
    /// Create a new ImageRenderObject
    pub fn new(source: ImageSource, fit_mode: ImageFit) -> Self {
        Self {
            source,
            fit_mode,
            tint: None,
            size: Size::ZERO,
            buffer: None,
        }
    }

    /// Get the intrinsic size of the image
    fn intrinsic_size(&self) -> Size {
        match &self.source {
            ImageSource::Bitmap(image) => Size {
                width: image.width() as f32,
                height: image.height() as f32,
            },
            ImageSource::Vector(image) => Size::new(image.width(), image.height()),
            ImageSource::Placeholder { width, height } => Size {
                width: *width as f32,
                height: *height as f32,
            },
        }
    }

    /// Calculate size based on fit mode and constraints
    fn calculate_size(
        &self,
        intrinsic: Size,
        constraints: crate::element::LayoutConstraints,
    ) -> Size {
        match self.fit_mode {
            ImageFit::Contain => {
                // Scale to fit within constraints while preserving aspect ratio
                if constraints.max_width > 0.0 && constraints.max_height > 0.0 {
                    let scale_x = constraints.max_width / intrinsic.width;
                    let scale_y = constraints.max_height / intrinsic.height;
                    let scale = scale_x.min(scale_y).min(1.0);

                    Size {
                        width: (intrinsic.width * scale).max(constraints.min_width),
                        height: (intrinsic.height * scale).max(constraints.min_height),
                    }
                } else {
                    Size {
                        width: intrinsic.width.max(constraints.min_width),
                        height: intrinsic.height.max(constraints.min_height),
                    }
                }
            }
            ImageFit::Cover => {
                // Cover paints into the constrained box and crops the excess.
                // Returning the intrinsic size here lets a bitmap escape a
                // fixed frame (and makes following content overlap it).
                Size {
                    width: if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
                        constraints.max_width.max(constraints.min_width)
                    } else {
                        intrinsic.width.max(constraints.min_width)
                    },
                    height: if constraints.max_height.is_finite() && constraints.max_height > 0.0 {
                        constraints.max_height.max(constraints.min_height)
                    } else {
                        intrinsic.height.max(constraints.min_height)
                    },
                }
            }
            ImageFit::Fill => {
                // Stretch to fill constraints
                Size {
                    width: if constraints.max_width > 0.0 {
                        constraints.max_width.max(constraints.min_width)
                    } else {
                        constraints.min_width.max(intrinsic.width)
                    },
                    height: if constraints.max_height > 0.0 {
                        constraints.max_height.max(constraints.min_height)
                    } else {
                        constraints.min_height.max(intrinsic.height)
                    },
                }
            }
            ImageFit::None => {
                // Use intrinsic size, clamped to constraints
                Size {
                    width: intrinsic.width.max(constraints.min_width).min(
                        if constraints.max_width > 0.0 {
                            constraints.max_width
                        } else {
                            intrinsic.width
                        },
                    ),
                    height: intrinsic.height.max(constraints.min_height).min(
                        if constraints.max_height > 0.0 {
                            constraints.max_height
                        } else {
                            intrinsic.height
                        },
                    ),
                }
            }
        }
    }
}

impl ElementRenderObject for ImageRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: crate::element::LayoutConstraints) -> Size {
        let intrinsic = self.intrinsic_size();
        #[cfg(feature = "svg")]
        if let ImageSource::Vector(VectorImageData { svg: Some(_), .. }) = &self.source {
            self.size = svg::layout(intrinsic, self.fit_mode, constraints);
            return self.size;
        }
        self.size = self.calculate_size(intrinsic, constraints);
        if !matches!(self.source, ImageSource::Bitmap(_)) {
            self.buffer = None;
            return self.size;
        }
        // Paint borrows the shared source. Allocate a scaled destination only
        // when the legacy buffer renderer is explicitly invoked.
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {
        if matches!(self.source, ImageSource::Bitmap(_)) {
            let width = libm::ceilf(self.size.width.max(1.0)) as u32;
            let height = libm::ceilf(self.size.height.max(1.0)) as u32;
            if self
                .buffer
                .as_ref()
                .is_none_or(|b| b.logical_width() != width || b.logical_height() != height)
            {
                self.buffer = Some(Buffer::from_logical_dimensions(width, height));
            }
        }
        if let Some(buffer) = self.buffer.as_mut() {
            match &self.source {
                ImageSource::Bitmap(image) if self.tint.is_some() => render_raw_image(
                    buffer,
                    image.pixels_for(1.0, self.tint).as_slice(),
                    image.width(),
                    image.height(),
                    self.fit_mode,
                ),
                ImageSource::Bitmap(image) => render_raw_image(
                    buffer,
                    image.pixels(),
                    image.width(),
                    image.height(),
                    self.fit_mode,
                ),
                ImageSource::Vector(_) => {}
                ImageSource::Placeholder { .. } => buffer.clear(Color::rgb(226u8, 229u8, 235u8)),
            }
        }
    }

    fn get_buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    fn clear_buffer(&mut self) {
        self.buffer = None;
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let rect = Rect::new(origin, self.size);
        match &self.source {
            ImageSource::Placeholder { .. } => ctx.fill_rect(rect, Color::rgb(226u8, 229u8, 235u8)),
            #[cfg(feature = "svg")]
            ImageSource::Vector(VectorImageData { svg: Some(svg), .. }) => {
                return svg.paint(ctx, origin, self.size, self.fit_mode, self.tint);
            }
            ImageSource::Vector(image) => {
                paint_vector_image(ctx, origin, self.size, image, self.fit_mode, self.tint)
            }
            ImageSource::Bitmap(image) => {
                let width = image.data.width() as f32;
                let height = image.data.height() as f32;
                if width <= 0.0
                    || height <= 0.0
                    || self.size.width <= 0.0
                    || self.size.height <= 0.0
                {
                    return false;
                }
                let mut dst = rect;
                let mut src = Rect::from_xywh(0.0, 0.0, width, height);
                match self.fit_mode {
                    ImageFit::Contain | ImageFit::None => {
                        let scale = (self.size.width / width).min(self.size.height / height);
                        dst = Rect::from_xywh(
                            origin.x + (self.size.width - width * scale) * 0.5,
                            origin.y + (self.size.height - height * scale) * 0.5,
                            width * scale,
                            height * scale,
                        );
                    }
                    ImageFit::Cover => {
                        let scale = (self.size.width / width).max(self.size.height / height);
                        let crop_width = self.size.width / scale;
                        let crop_height = self.size.height / scale;
                        src = Rect::from_xywh(
                            (width - crop_width) * 0.5,
                            (height - crop_height) * 0.5,
                            crop_width,
                            crop_height,
                        );
                    }
                    ImageFit::Fill => {}
                }
                // How many pixels of the bitmap fall on one of the screen.
                let scale = crate::graphics::current_scale_milli() as f32 / 1000.0;
                let shrink =
                    (src.size.width / dst.size.width).min(src.size.height / dst.size.height);
                let buffer = image.pixels_for(shrink / scale, self.tint);
                let (x, y) = (
                    buffer.width() as f32 / width,
                    buffer.height() as f32 / height,
                );
                let src = Rect::from_xywh(
                    src.left() * x,
                    src.top() * y,
                    src.size.width * x,
                    src.size.height * y,
                );
                let opacity = self.tint.map_or(1.0, |tint| tint.a);
                ctx.draw_buffer_rect_shared(dst, src, buffer, opacity);
            }
        }
        true
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(image) = new_view.as_any().downcast_ref::<Image>() else {
            return crate::element::UpdateResult::Replaced;
        };
        let source = image.current_source();
        if self.fit_mode == image.fit_mode
            && self.tint == image.tint.map(AdaptiveColor::current)
            && self.source.same_source(&source)
        {
            return crate::element::UpdateResult::NoChange;
        }
        self.source = source;
        self.fit_mode = image.fit_mode;
        self.tint = image.tint.map(AdaptiveColor::current);
        crate::element::UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}

fn paint_vector_image(
    ctx: &mut PaintContext,
    origin: Point,
    size: Size,
    image: &VectorImageData,
    fit_mode: ImageFit,
    tint: Option<Color>,
) {
    if image.width() <= 0.0 || image.height() <= 0.0 {
        return;
    }

    let scale_x = size.width / image.width();
    let scale_y = size.height / image.height();
    let (scale_x, scale_y) = match fit_mode {
        ImageFit::Fill => (scale_x, scale_y),
        ImageFit::Contain | ImageFit::Cover | ImageFit::None => {
            let scale = match fit_mode {
                ImageFit::Cover => scale_x.max(scale_y),
                ImageFit::Contain | ImageFit::None => scale_x.min(scale_y),
                ImageFit::Fill => unreachable!(),
            };
            (scale, scale)
        }
    };
    let draw_width = image.width() * scale_x;
    let draw_height = image.height() * scale_y;
    let draw_origin = if matches!(fit_mode, ImageFit::Fill) {
        origin
    } else {
        Point::new(
            origin.x + (size.width - draw_width) * 0.5,
            origin.y + (size.height - draw_height) * 0.5,
        )
    };

    let transform = |point: [f32; 2]| {
        Point::new(
            draw_origin.x + point[0] * scale_x,
            draw_origin.y + point[1] * scale_y,
        )
    };
    for triangle in image.triangles() {
        ctx.fill_triangle(
            transform(triangle.a),
            transform(triangle.b),
            transform(triangle.c),
            tint.map_or(triangle.color, |tint| {
                tint.with_opacity(tint.a * triangle.color.a)
            }),
        );
    }
}

fn render_raw_image(
    buffer: &mut Buffer,
    data: &[u32],
    source_width: u32,
    source_height: u32,
    fit_mode: ImageFit,
) {
    let dest_width = buffer.width();
    let dest_height = buffer.height();
    if source_width == 0 || source_height == 0 || dest_width == 0 || dest_height == 0 {
        buffer.clear(Color::TRANSPARENT);
        return;
    }

    let mut draw_x = 0u32;
    let mut draw_y = 0u32;
    let mut draw_width = dest_width;
    let mut draw_height = dest_height;

    match fit_mode {
        ImageFit::Contain | ImageFit::None => {
            let scale_x = dest_width as f32 / source_width as f32;
            let scale_y = dest_height as f32 / source_height as f32;
            let scale = scale_x.min(scale_y).max(0.001);
            draw_width = ((source_width as f32 * scale) as u32)
                .max(1)
                .min(dest_width);
            draw_height = ((source_height as f32 * scale) as u32)
                .max(1)
                .min(dest_height);
            draw_x = (dest_width - draw_width) / 2;
            draw_y = (dest_height - draw_height) / 2;
        }
        ImageFit::Cover => {
            let scale_x = dest_width as f32 / source_width as f32;
            let scale_y = dest_height as f32 / source_height as f32;
            let scale = scale_x.max(scale_y).max(0.001);
            draw_width = ((source_width as f32 * scale) as u32).max(1);
            draw_height = ((source_height as f32 * scale) as u32).max(1);
        }
        ImageFit::Fill => {}
    }

    buffer.clear(Color::TRANSPARENT);
    let dest = buffer.as_mut_slice();
    for y in 0..dest_height {
        for x in 0..dest_width {
            if x < draw_x || y < draw_y || x >= draw_x + draw_width || y >= draw_y + draw_height {
                continue;
            }
            let local_x = x - draw_x;
            let local_y = y - draw_y;
            let src_x = (local_x as u64 * source_width as u64 / draw_width as u64) as u32;
            let src_y = (local_y as u64 * source_height as u64 / draw_height as u64) as u32;
            let Some(pixel) = data.get((src_y * source_width + src_x) as usize).copied() else {
                continue;
            };
            dest[(y * dest_width + x) as usize] = pixel;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Jpeg,
    Png,
    Other,
}

impl Format {
    fn of(bytes: &[u8]) -> Self {
        if bytes.starts_with(&[0xff, 0xd8]) {
            Self::Jpeg
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Self::Png
        } else {
            Self::Other
        }
    }
}

fn read_file(path: &str) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = Read::read(&mut file, &mut chunk).ok()?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Some(bytes)
}

fn decode_png(bytes: &[u8]) -> Result<BitmapImage, ImageError> {
    let broken = |reason: &dyn fmt::Debug| ImageError(alloc::format!("{reason:?}"));
    let options = DecoderOptions::default()
        .png_set_strip_to_8bit(true)
        .png_set_add_alpha_channel(true);
    let mut decoder = PngDecoder::new_with_options(ZCursor::new(bytes), options);
    let data = decoder.decode_raw().map_err(|error| broken(&error))?;
    let (width, height) = decoder.dimensions().ok_or_else(|| broken(&"no size"))?;
    let pixel = |red: u8, green, blue, alpha| u32::from_be_bytes([alpha, red, green, blue]);
    let mut pixels: Vec<u32> = match decoder.colorspace() {
        Some(ColorSpace::RGBA) => data
            .chunks_exact(4)
            .map(|p| pixel(p[0], p[1], p[2], p[3]))
            .collect(),
        Some(ColorSpace::RGB) => data
            .chunks_exact(3)
            .map(|p| pixel(p[0], p[1], p[2], 255))
            .collect(),
        Some(ColorSpace::LumaA) => data
            .chunks_exact(2)
            .map(|p| pixel(p[0], p[0], p[0], p[1]))
            .collect(),
        Some(ColorSpace::Luma) => data.iter().map(|p| pixel(*p, *p, *p, 255)).collect(),
        other => return Err(broken(&other)),
    };
    if pixels.is_empty() || pixels.len() != width * height {
        return Err(broken(&"too few pixels"));
    }
    pixels::color_edges(&mut pixels, width);
    Ok(BitmapImage::from_bgra(pixels, width as u32, height as u32))
}

fn decode_jpeg(bytes: &[u8]) -> Option<BitmapImage> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.dimensions()?;
    let rgba = decoder.decode().ok()?;
    let mut pixels = Vec::with_capacity(width.checked_mul(height)?);
    for pixel in rgba.chunks_exact(4) {
        pixels.push(
            (u32::from(pixel[3]) << 24)
                | (u32::from(pixel[0]) << 16)
                | (u32::from(pixel[1]) << 8)
                | u32::from(pixel[2]),
        );
    }
    Some(BitmapImage::from_bgra(pixels, width as u32, height as u32))
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::{BitmapImage, ImageFit, ImageRenderObject};
    use crate::element::LayoutConstraints;
    use crate::geometry::Size;
    use crate::testing::alloc_counter::measure_allocations;

    #[test]
    fn bitmap_clone_shares_pixel_storage_without_allocating() {
        let image = BitmapImage::from_bgra(vec![0xff00_0000; 4], 2, 2);
        let mut cloned = None;

        let allocations = measure_allocations(|| {
            cloned = Some(image.clone());
        });
        let cloned = cloned.expect("bitmap clone should be captured");

        assert_eq!(allocations.allocations, 0);
        assert_eq!(allocations.allocated_bytes, 0);
        assert!(core::ptr::eq(image.pixels(), cloned.pixels()));
    }

    #[test]
    fn painting_and_resizing_bitmap_reuses_source_without_cpu_resampling() {
        use crate::element::ElementRenderObject;
        use crate::geometry::Point;
        use crate::renderer::{PaintCommand, PaintContext};
        let bitmap = BitmapImage::from_bgra(vec![0xff12_3456; 320 * 240], 320, 240);
        let identity = bitmap.data.identity();
        let revision = bitmap.data.revision();
        let mut render =
            ImageRenderObject::new(super::ImageSource::Bitmap(bitmap), ImageFit::Cover);
        for side in [96.0, 180.0, 64.0] {
            let mut ctx = PaintContext::new();
            let allocations = measure_allocations(|| {
                render.layout(LayoutConstraints::tight(side, side));
            });
            assert_eq!(
                allocations.allocated_bytes, 0,
                "Image layout allocated a scaled bitmap"
            );
            render.paint(&mut ctx, Point::ZERO);
            assert!(!render.requires_buffer_render_for_paint());
            assert!(render.buffer.is_none());
            let buffer = ctx.buffers()[0].as_buffer();
            if side < 120.0 {
                // Less than half as large is drawn from a half that is kept.
                let mut again = PaintContext::new();
                render.paint(&mut again, Point::ZERO);
                let half = again.buffers()[0].as_buffer();
                assert_eq!(half.identity(), buffer.identity());
                assert_eq!((buffer.width(), buffer.height()), (160, 120));
                continue;
            }
            assert_eq!(buffer.identity(), identity);
            assert_eq!(buffer.revision(), revision);
            assert_eq!(buffer.width(), 320);
            assert_eq!(buffer.height(), 240);
            let PaintCommand::DrawBufferRect { src, dst, .. } = ctx.commands()[0] else {
                panic!("Bitmap did not emit a source texture");
            };
            assert!((src.origin.x - 40.0).abs() < 0.001);
            assert!(src.origin.y.abs() < 0.001);
            assert!((src.size.width - 240.0).abs() < 0.001);
            assert!((src.size.height - 240.0).abs() < 0.001);
            assert_eq!(dst.size, Size::new(side, side));
        }
    }

    #[test]
    fn cover_respects_a_fixed_frame() {
        let render_object = ImageRenderObject::new(
            super::ImageSource::Placeholder {
                width: 320,
                height: 240,
            },
            ImageFit::Cover,
        );
        let size = render_object.calculate_size(
            Size::new(320.0, 240.0),
            LayoutConstraints::tight(96.0, 78.0),
        );
        assert_eq!(size, Size::new(96.0, 78.0));
    }
}
