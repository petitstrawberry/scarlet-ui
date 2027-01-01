//! The masks of glyphs, for renderers.

use alloc::sync::Arc;
use alloc::vec::Vec;

use ab_glyph::{Font, ScaleFont};

use super::{
    DEFAULT_FONT, FontStack, TEXT_RUN_CACHE, default_font_stack_for_text, em_scale,
    glyph_cache_get_or_rasterize, provided, provided_glyph, shaping,
};

/// Stable cache key for a rasterized glyph mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphRasterKey {
    /// Glyph selected by the font shaper (including substitutions).
    pub glyph_id: u16,
    /// Horizontal quarter-pixel raster phase, independent of color.
    pub subpixel_x: u8,
    /// Exact physical ab_glyph scale, encoded with `f32::to_bits`.
    /// Fractional font sizes and output scales must not share a raster mask.
    pub scale_bits: u32,
    /// Identity of the primary and fallback font sequence.
    pub font_stack_id: usize,
    /// Selected font index, where zero identifies the primary font.
    pub font_slot: u8,
}

impl GlyphRasterKey {
    #[doc(hidden)]
    pub const fn new(
        glyph_id: u16,
        subpixel_x: u8,
        scale_bits: u32,
        font_stack_id: usize,
        font_slot: u8,
    ) -> Self {
        Self {
            glyph_id,
            subpixel_x,
            scale_bits,
            font_stack_id,
            font_slot,
        }
    }
}

/// Positioned rasterized glyph owned independently of the global glyph cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterizedGlyph {
    /// Stable identity for texture-cache reuse.
    pub key: GlyphRasterKey,
    /// Physical x offset from the text origin.
    pub x: i32,
    /// Physical y offset from the text origin.
    pub y: i32,
    /// Mask width in physical pixels.
    pub width: u32,
    /// Mask height in physical pixels.
    pub height: u32,
    /// Row-major 8-bit glyph coverage mask.
    pub mask: Arc<[u8]>,
}

impl RasterizedGlyph {
    #[doc(hidden)]
    pub const fn new(
        key: GlyphRasterKey,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        mask: Arc<[u8]>,
    ) -> Self {
        Self {
            key,
            x,
            y,
            width,
            height,
            mask,
        }
    }
}

/// Rasterize text with the global default font stack.
///
/// Glyph positions and mask dimensions are expressed in physical pixels
/// relative to the top-left text origin. Missing default fonts produce an
/// empty layout.
///
/// # Arguments
///
/// * `text` - Text to lay out and rasterize.
/// * `font_size_px` - Logical pixels per em; each fallback face uses the same em size.
/// * `scale_milli` - Physical output scale in milli-units.
///
/// # Returns
///
/// Owned positioned glyph masks in drawing order.
pub fn rasterize_text(text: &str, font_size_px: f32, scale_milli: u32) -> Vec<RasterizedGlyph> {
    let Some(font_stack) = default_font_stack_for_text(text) else {
        return Vec::new();
    };
    rasterize_text_with_font_stack(text, font_size_px, scale_milli, &font_stack)
}

/// Return shared positioned glyphs for the default font stack.
///
/// Repeated painting of unchanged text reuses its layout and masks even after
/// individual glyphs are evicted. The cache is bounded to 512 runs and 4 MiB;
/// larger runs are returned without retention. Font identity, exact font size,
/// output scale and text are part of the key. The owned rasterization APIs
/// remain available for callers that need to modify individual glyphs.
pub fn rasterize_text_cached(
    text: &str,
    font_size_px: f32,
    scale_milli: u32,
) -> Arc<[RasterizedGlyph]> {
    let font_stack_id = DEFAULT_FONT.lock().cache_id;
    let cached = (TEXT_RUN_CACHE.lock().as_ref())
        .and_then(|cache| cache.get(text, font_size_px, scale_milli, font_stack_id));
    if let Some(glyphs) = cached {
        return glyphs;
    }
    let Some(font_stack) = default_font_stack_for_text(text) else {
        return Arc::from([]);
    };
    rasterize_text_cached_with_font_stack(text, font_size_px, scale_milli, &font_stack)
}

/// Return shared positioned glyphs for an explicit font stack.
///
/// Uses the same bounded run cache as [`rasterize_text_cached`], keyed by the
/// stack identity, text, logical pixels per em, and physical output scale.
pub fn rasterize_text_cached_with_font_stack(
    text: &str,
    font_size_px: f32,
    scale_milli: u32,
    font_stack: &FontStack,
) -> Arc<[RasterizedGlyph]> {
    let cached = (TEXT_RUN_CACHE.lock().as_ref())
        .and_then(|cache| cache.get(text, font_size_px, scale_milli, font_stack.cache_id()));
    if let Some(glyphs) = cached {
        return glyphs;
    }
    let glyphs: Arc<[RasterizedGlyph]> =
        rasterize_text_with_font_stack(text, font_size_px, scale_milli, font_stack).into();
    // The captured stack's identity remains valid if another thread changes
    // the default font while this run is being rasterized.
    TEXT_RUN_CACHE.lock().get_or_insert_default().insert(
        text,
        font_size_px,
        scale_milli,
        font_stack.cache_id(),
        Arc::clone(&glyphs),
    );
    glyphs
}

/// Rasterize text with an explicit font stack.
///
/// Glyph positions and mask dimensions are expressed in physical pixels
/// relative to the top-left text origin.
///
/// # Arguments
///
/// * `text` - Text to lay out and rasterize.
/// * `font_size_px` - Logical font size in pixels.
/// * `scale_milli` - Physical output scale in milli-units.
/// * `font_stack` - Primary and fallback fonts used for glyph selection.
///
/// # Returns
///
/// Owned positioned glyph masks in drawing order.
pub fn rasterize_text_with_font_stack(
    text: &str,
    font_size_px: f32,
    scale_milli: u32,
    font_stack: &FontStack,
) -> Vec<RasterizedGlyph> {
    let ui_scale = scale_milli.max(1) as f32 / 1000.0;
    let physical_em = font_size_px * ui_scale;
    let base_scaled = font_stack
        .primary
        .as_scaled(em_scale(&font_stack.primary, physical_em));
    let layout = shaping::shape_text(text, physical_em, font_stack);
    let mut glyphs = Vec::with_capacity(layout.glyphs.len());
    for positioned in &layout.glyphs {
        let is_provided = positioned.font_slot == provided::SLOT;
        let face = if is_provided || positioned.font_slot == 0 {
            &font_stack.primary
        } else {
            &font_stack.fallbacks[positioned.font_slot as usize - 1]
        };
        let scaled = face.as_scaled(em_scale(face, physical_em));
        // Quantize coverage to quarter-pixel phases, not glyph spacing to whole
        // pixels. Carry the rounded phase into the integer origin at boundaries.
        let quarters = libm::floorf(positioned.x * 4.0 + 0.5) as i32;
        let x = quarters.div_euclid(4);
        let phase = quarters.rem_euclid(4) as u8;
        let glyph = if is_provided {
            provided_glyph(positioned.id, phase, font_stack.cache_id(), physical_em)
        } else {
            glyph_cache_get_or_rasterize(
                &scaled,
                ab_glyph::GlyphId(positioned.id),
                phase,
                font_stack.cache_id(),
                positioned.font_slot,
                face.synthesis,
                physical_em,
            )
        };
        if let Some(glyph) = glyph {
            glyphs.push(RasterizedGlyph {
                key: glyph.key,
                x: x + glyph.origin_x,
                y: libm::floorf(base_scaled.ascent() + positioned.y + 0.5) as i32 + glyph.origin_y,
                width: glyph.width,
                height: glyph.height,
                mask: glyph.mask,
            });
        }
    }

    glyphs
}
