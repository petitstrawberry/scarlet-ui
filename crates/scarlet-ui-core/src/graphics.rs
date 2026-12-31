//! Graphics primitives and drawing utilities for ScarletUI
//!
//! Provides Canvas for drawing text, shapes, and managing glyph caches.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

mod provided;
#[path = "graphics/shaping.rs"]
mod shaping;
#[path = "graphics/variants.rs"]
mod variants;
mod words;
pub use provided::{GlyphCoverage, GlyphSource, has_glyph_source, set_glyph_source};
pub(crate) use variants::font_variant_stack;
pub use variants::{FontVariant, FontWeight, set_default_font_variant};

use ab_glyph::{Font, FontArc, Glyph, InvalidFont, PxScale, PxScaleFont, ScaleFont, point};

use crate::buffer::Buffer;
use crate::color::Color;
use crate::geometry::{Point, Rect};
use crate::os::Mutex;

#[cfg(not(target_arch = "wasm32"))]
mod font_data;
#[cfg(not(target_arch = "wasm32"))]
mod font_discovery;

#[cfg(not(target_arch = "wasm32"))]
use font_discovery::{DiscoveredFont, FontDiscovery};

// Ambient scale belongs to the rendering thread. Sharing it across pipelines
// on different threads can rasterize a retained buffer at another window's DPI.
std::thread_local! {
    static CURRENT_SCALE_MILLI: core::cell::Cell<u32> = const { core::cell::Cell::new(1000) };
}

/// Return the current rendering thread's UI scale in milli-units.
pub fn current_scale_milli() -> u32 {
    CURRENT_SCALE_MILLI.with(|scale| scale.get())
}

/// Set the current rendering thread's UI scale in milli-units.
pub fn set_current_scale_milli(scale_milli: u32) {
    CURRENT_SCALE_MILLI.with(|scale| scale.set(scale_milli.max(1)));
}

/// Snap a logical text origin once, on the output pixel grid.
/// Half-pixel ties round toward positive infinity so integer translations are
/// invariant even when retained content crosses the window origin.
#[doc(hidden)]
pub fn text_origin_physical(value: f32, scale_milli: u32) -> i32 {
    half_up(value * (scale_milli.max(1) as f32 / 1000.)) as i32
}

/// How far rounding errors, which come from the way through several origins, can
/// move a physical coordinate.
const PIXEL_SLACK: f32 = 1. / 128.;

/// The nearest pixel, and the next one from halfway on. At scales such as 1.25,
/// a distance that is a whole number can be on half a pixel. Where it is drawn
/// must not depend on rounding errors then, which are others after each scroll.
pub(crate) fn half_up(physical: f32) -> f32 {
    libm::floorf(physical + 0.5 + PIXEL_SLACK)
}

/// The pixel that a physical coordinate is on but for rounding errors.
#[doc(hidden)]
pub fn on_pixel(physical: f32) -> Option<f32> {
    let nearest = libm::roundf(physical);
    ((physical - nearest).abs() < PIXEL_SLACK).then_some(nearest)
}

/// The pixel that an image or an icon at a physical coordinate begins at.
#[doc(hidden)]
pub fn pixel_below(physical: f32) -> f32 {
    on_pixel(physical).unwrap_or_else(|| libm::floorf(physical))
}

/// Where to put a picture that is drawn on its own, on the output pixel grid, and
/// the fraction of a pixel that is left to draw in the picture. In logical pixels.
#[doc(hidden)]
pub fn pixel_grid_origin(origin: Point, scale_milli: u32) -> (Point, Point) {
    let scale = scale_milli.max(1) as f32 / 1000.;
    let split = |value: f32| {
        let physical = value * scale;
        match on_pixel(physical) {
            Some(pixel) => (pixel / scale, 0.),
            None => {
                let base = libm::floorf(physical) / scale;
                (base, value - base)
            }
        }
    };
    let ((x, phase_x), (y, phase_y)) = (split(origin.x), split(origin.y));
    (Point::new(x, y), Point::new(phase_x, phase_y))
}

/// Place cached glyph masks by rounding the final baseline once. The masks
/// already contain a rounded primary ascent; compensate it before applying the
/// translated origin, rather than rounding top and ascent independently.
#[doc(hidden)]
pub fn text_origin_y_physical(
    top: f32,
    font_size: f32,
    scale_milli: u32,
    font_stack: Option<&FontStack>,
) -> i32 {
    let scale = scale_milli.max(1) as f32 / 1000.0;
    let metrics = match font_stack {
        Some(stack) => font_metrics_sized_with_font_stack(font_size * scale, stack),
        None => font_metrics_sized(font_size * scale),
    };
    (half_up(top * scale + metrics.ascent) - libm::floorf(metrics.ascent + 0.5)) as i32
}

#[cfg(test)]
mod scale_context_tests {
    #[test]
    fn concurrent_render_threads_keep_their_buffer_scale() {
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let first = barrier.clone();
        let worker = std::thread::spawn(move || {
            super::set_current_scale_milli(2000);
            first.wait();
            first.wait();
            assert_eq!(
                crate::buffer::Buffer::from_logical_dimensions(8, 8).scale_milli(),
                2000
            );
        });
        barrier.wait();
        super::set_current_scale_milli(1500);
        barrier.wait();
        worker.join().unwrap();
        assert_eq!(
            crate::buffer::Buffer::from_logical_dimensions(8, 8).scale_milli(),
            1500
        );
    }
}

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

/// Rasterized glyph mask
#[derive(Clone)]
struct GlyphMask {
    key: GlyphRasterKey,
    width: u32,
    height: u32,
    origin_x: i32,
    origin_y: i32,
    mask: Arc<[u8]>,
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

// Retain positioned text runs, not just isolated glyph masks. A visible page
// can exceed the small glyph-cache capacity, especially with CJK text. Without
// this cache the GPU atlas can be warm while every frame rerasterizes its text.
const TEXT_RUN_CACHE_ENTRIES: usize = 1024;
const TEXT_RUN_CACHE_BYTES: usize = 8 * 1024 * 1024;
#[derive(Clone, Hash, PartialEq, Eq)]
struct TextRunKey {
    text: Arc<str>,
    font_size_bits: u32,
    scale_milli: u32,
    font_stack_id: usize,
}
#[derive(Hash)]
struct TextRunQuery<'a> {
    text: &'a str,
    font_size_bits: u32,
    scale_milli: u32,
    font_stack_id: usize,
}
impl hashbrown::Equivalent<TextRunKey> for TextRunQuery<'_> {
    fn equivalent(&self, key: &TextRunKey) -> bool {
        self.font_size_bits == key.font_size_bits
            && self.scale_milli == key.scale_milli
            && self.font_stack_id == key.font_stack_id
            && *self.text == *key.text
    }
}
struct TextRunEntry {
    glyphs: Arc<[RasterizedGlyph]>,
    bytes: usize,
}
#[derive(Default)]
struct TextRunCache {
    entries: hashbrown::HashMap<TextRunKey, TextRunEntry>,
    /// The keys, the oldest first.
    order: alloc::collections::VecDeque<TextRunKey>,
    bytes: usize,
}
impl TextRunCache {
    fn get(
        &self,
        text: &str,
        font_size: f32,
        scale: u32,
        font_stack_id: usize,
    ) -> Option<Arc<[RasterizedGlyph]>> {
        let query = TextRunQuery {
            text,
            font_size_bits: font_size.to_bits(),
            scale_milli: scale.max(1),
            font_stack_id,
        };
        self.entries
            .get(&query)
            .map(|entry| Arc::clone(&entry.glyphs))
    }
    fn insert(
        &mut self,
        text: &str,
        font_size: f32,
        scale: u32,
        font_stack_id: usize,
        glyphs: Arc<[RasterizedGlyph]>,
    ) {
        // Conservatively count shared masks for every reference. This bounds
        // retained memory even when the glyph cache evicts its original owner.
        let bytes = glyphs.iter().fold(
            text.len()
                .saturating_add(core::mem::size_of::<TextRunEntry>())
                .saturating_add(2 * core::mem::size_of::<TextRunKey>())
                .saturating_add(core::mem::size_of_val(glyphs.as_ref())),
            |sum, glyph| sum.saturating_add(glyph.mask.len()),
        );
        if bytes > TEXT_RUN_CACHE_BYTES {
            return;
        }
        let key = TextRunKey {
            text: text.into(),
            font_size_bits: font_size.to_bits(),
            scale_milli: scale.max(1),
            font_stack_id,
        };
        // Another thread may have been faster.
        if self.entries.contains_key(&key) {
            return;
        }
        while self.entries.len() >= TEXT_RUN_CACHE_ENTRIES
            || self.bytes.saturating_add(bytes) > TEXT_RUN_CACHE_BYTES
        {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&old) {
                self.bytes -= entry.bytes;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, TextRunEntry { glyphs, bytes });
        self.bytes += bytes;
    }
    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}
static TEXT_RUN_CACHE: Mutex<Option<TextRunCache>> = Mutex::new(None);

/// Glyph cache state
#[derive(Default)]
struct GlyphCacheState {
    entries: hashbrown::HashMap<GlyphRasterKey, GlyphMask>,
    /// The keys, the oldest first.
    order: alloc::collections::VecDeque<GlyphRasterKey>,
    bytes: usize,
}

impl GlyphCacheState {
    fn insert(&mut self, mask: GlyphMask) {
        let bytes = mask.mask.len();
        while self.entries.len() >= GLYPH_CACHE_CAP
            || !self.entries.is_empty() && self.bytes + bytes > GLYPH_CACHE_BYTES
        {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&old) {
                self.bytes -= old.mask.len();
            }
        }
        self.bytes += bytes;
        self.order.push_back(mask.key);
        self.entries.insert(mask.key, mask);
    }
    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

const GLYPH_CACHE_CAP: usize = 2048;
const GLYPH_CACHE_BYTES: usize = 2 * 1024 * 1024;

static GLYPH_CACHE: Mutex<Option<GlyphCacheState>> = Mutex::new(None);

/// Text measurement cache key
#[derive(Clone, Copy, PartialEq, Eq)]
struct TextMetricsKey {
    text_len: usize,
    text_hash: u64,
    font_size: u32,
    font_stack_id: usize,
}

impl TextMetricsKey {
    fn from_text(text: &str, font_size: f32, font_stack_id: usize) -> Self {
        let mut hash = 0u64;
        for b in text.bytes() {
            hash = hash.wrapping_mul(31).wrapping_add(b as u64);
        }
        Self {
            text_len: text.len(),
            text_hash: hash,
            font_size: font_size.to_bits() as u32,
            font_stack_id,
        }
    }
}

struct TextMetricsEntry {
    key: TextMetricsKey,
    text: alloc::string::String,
    value: (u32, u32),
}

struct TextMetricsCache {
    entries: Vec<TextMetricsEntry>,
    max_entries: usize,
}

impl TextMetricsCache {
    const fn new(max_entries: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_entries,
        }
    }

    fn get_or_compute<F>(
        &mut self,
        text: &str,
        font_size: f32,
        font_stack_id: usize,
        compute: F,
    ) -> (u32, u32)
    where
        F: FnOnce() -> (u32, u32),
    {
        // Large editor lines keep their own metrics. Bound retained string
        // storage here as well as the number of entries.
        if text.len() > 4096 {
            return compute();
        }
        let key = TextMetricsKey::from_text(text, font_size, font_stack_id);
        for entry in &self.entries {
            if entry.key == key && entry.text == text {
                return entry.value;
            }
        }

        let result = compute();

        if self.entries.len() >= self.max_entries {
            let remove_count = self.max_entries / 4;
            if remove_count > 0 {
                self.entries.drain(0..remove_count.min(self.entries.len()));
            }
        }

        self.entries.push(TextMetricsEntry {
            key,
            text: text.into(),
            value: result,
        });
        result
    }
}

const TEXT_METRICS_CACHE_CAP: usize = 128;

static TEXT_METRICS_CACHE: Mutex<TextMetricsCache> =
    Mutex::new(TextMetricsCache::new(TEXT_METRICS_CACHE_CAP));

#[inline]
fn floor_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) > v { i - 1 } else { i }
}

#[inline]
fn ceil_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) < v { i + 1 } else { i }
}

/// A glyph that the platform draws instead of a font.
fn provided_glyph(id: u16, phase: u8, font_stack_id: usize, em: f32) -> Option<GlyphMask> {
    let key = GlyphRasterKey {
        glyph_id: id,
        subpixel_x: phase,
        scale_bits: em.to_bits(),
        font_stack_id,
        font_slot: provided::SLOT,
    };
    let mut cache = GLYPH_CACHE.lock();
    let cache = cache.get_or_insert_default();
    if let Some(found) = cache.entries.get(&key) {
        return Some(found.clone());
    }
    let found = provided::coverage(id, em, phase as f32 / 4.0)?;
    let entry = GlyphMask {
        key,
        width: found.width,
        height: found.height,
        origin_x: found.left,
        origin_y: found.top,
        mask: Arc::from(found.mask.into_boxed_slice()),
    };
    cache.insert(entry.clone());
    Some(entry)
}

fn glyph_cache_get_or_rasterize(
    scaled: &PxScaleFont<&FontArc>,
    glyph_id: ab_glyph::GlyphId,
    subpixel_x: u8,
    font_stack_id: usize,
    font_slot: u8,
    synthesis: variants::Synthesis,
    em: f32,
) -> Option<GlyphMask> {
    #[cfg(test)]
    text_run_tests::GLYPH_CACHE_LOOKUPS.with(|count| count.set(count.get() + 1));

    let key = GlyphRasterKey {
        glyph_id: glyph_id.0,
        subpixel_x,
        scale_bits: scaled.scale.y.to_bits(),
        font_stack_id,
        font_slot,
    };

    let mut cache = GLYPH_CACHE.lock();
    let cache = cache.get_or_insert_default();
    if let Some(found) = cache.entries.get(&key) {
        return Some(found.clone());
    }

    let glyph: Glyph =
        glyph_id.with_scale_and_position(scaled.scale, point(subpixel_x as f32 / 4.0, 0.0));
    let mut outline = scaled.font.outline(glyph_id)?;
    synthesis.slant(&mut outline);
    let outlined = ab_glyph::OutlinedGlyph::new(glyph, outline, scaled.scale_factor());
    let bounds = outlined.px_bounds();

    let min_x = floor_i32(bounds.min.x);
    let min_y = floor_i32(bounds.min.y);
    let max_x = ceil_i32(bounds.max.x);
    let max_y = ceil_i32(bounds.max.y);

    let width = (max_x - min_x).max(0) as u32;
    let height = (max_y - min_y).max(0) as u32;
    if width == 0 || height == 0 {
        return None;
    }

    let mut mask = alloc::vec![0u8; (width as usize) * (height as usize)];
    outlined.draw(|gx, gy, coverage| {
        let idx = (gy as usize) * (width as usize) + (gx as usize);
        if idx < mask.len() {
            let a = (coverage * 255.0) as u8;
            if a > mask[idx] {
                mask[idx] = a;
            }
        }
    });

    let (mask, width) = synthesis.embolden(mask, width, em);

    let entry = GlyphMask {
        key,
        width,
        height,
        origin_x: min_x,
        origin_y: min_y,
        mask: Arc::from(mask.into_boxed_slice()),
    };

    cache.insert(entry.clone());
    Some(entry)
}

static NEXT_FONT_STACK_ID: AtomicUsize = AtomicUsize::new(1);

fn next_font_stack_id() -> usize {
    NEXT_FONT_STACK_ID.fetch_add(1, Ordering::Relaxed)
}

// Keep the collection face index with the outline font. Shaping must select
// exactly the same face, including nonzero faces in macOS TTC fonts.
#[derive(Clone, Debug)]
struct FontFace {
    font: FontArc,
    index: u32,
    id: usize,
    shaping: Arc<once_cell::race::OnceBox<shaping::OwnedFace>>,
    facts: Arc<once_cell::race::OnceBox<shaping::FaceFacts>>,
    /// The id and the facts of this face with digits of equal width.
    even_id: usize,
    even_facts: Arc<once_cell::race::OnceBox<shaping::FaceFacts>>,
    has_even_digits: bool,
    synthesis: variants::Synthesis,
    /// The installed font this is, to find others of its family.
    #[cfg(not(target_arch = "wasm32"))]
    source: Option<font_discovery::FontSource>,
}
impl core::ops::Deref for FontFace {
    type Target = FontArc;
    fn deref(&self) -> &FontArc {
        &self.font
    }
}
impl FontFace {
    fn from_font(font: FontArc, index: u32) -> Self {
        Self {
            font,
            index,
            id: next_font_stack_id(),
            shaping: Arc::new(once_cell::race::OnceBox::new()),
            facts: Arc::new(once_cell::race::OnceBox::new()),
            even_id: next_font_stack_id(),
            even_facts: Arc::new(once_cell::race::OnceBox::new()),
            has_even_digits: false,
            synthesis: variants::Synthesis::default(),
            #[cfg(not(target_arch = "wasm32"))]
            source: None,
        }
    }
    fn from_slice(bytes: &'static [u8]) -> Result<Self, InvalidFont> {
        Ok(Self::from_font(FontArc::try_from_slice(bytes)?, 0))
    }
    fn from_vec(bytes: Vec<u8>) -> Result<Self, InvalidFont> {
        Ok(Self::from_font(FontArc::try_from_vec(bytes)?, 0))
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn from_collection(
        data: impl Into<fontique::Blob<u8>>,
        index: u32,
    ) -> Result<Self, InvalidFont> {
        let font = font_data::font_from_blob(data.into(), index)?;
        Ok(Self::from_font(font, index))
    }
}

/// Ordered font collection used for text rendering.
///
/// The first font is the primary face. Fallback fonts are consulted only when
/// the primary font does not provide a glyph for a character.
#[derive(Clone, Debug)]
pub struct FontStack {
    primary: FontFace,
    fallbacks: Vec<FontFace>,
    /// What the glyphs that none of the fonts has have to look like.
    variant: FontVariant,
    cache_id: usize,
}

// Clones describe the same immutable font sequence. Adding a fallback assigns
// a new identity, so retained paint can compare stacks without comparing fonts.
impl PartialEq for FontStack {
    fn eq(&self, other: &Self) -> bool {
        self.cache_id == other.cache_id
    }
}
impl Eq for FontStack {}

impl FontStack {
    /// Create a font stack with a primary font.
    ///
    /// # Arguments
    ///
    /// * `font_bytes` - Primary font bytes with static lifetime.
    ///
    /// # Returns
    ///
    /// A font stack if the font bytes are valid.
    pub fn new(font_bytes: &'static [u8]) -> Result<Self, InvalidFont> {
        let primary = FontFace::from_slice(font_bytes)?;
        Ok(Self {
            primary,
            fallbacks: Vec::new(),
            variant: FontVariant::default(),
            cache_id: next_font_stack_id(),
        })
    }

    /// Create a stack from owned font data without requiring a process-lifetime leak.
    pub fn from_owned(font_bytes: Vec<u8>) -> Result<Self, InvalidFont> {
        Ok(Self {
            primary: FontFace::from_vec(font_bytes)?,
            fallbacks: Vec::new(),
            variant: FontVariant::default(),
            cache_id: next_font_stack_id(),
        })
    }

    /// Append another stack's faces as fallbacks, retaining their shared storage.
    pub fn with_fallback_stack(mut self, fallback: &Self) -> Self {
        self.fallbacks.push(fallback.primary.clone());
        self.fallbacks.extend(fallback.fallbacks.iter().cloned());
        self.cache_id = next_font_stack_id();
        self
    }

    /// Resolve an installed family into an independent stack. Does not change UI fonts.
    /// Font discovery performs I/O; call this outside the rendering/event thread.
    ///
    /// The font is read from its file as it is used, so the file must not be
    /// written over in place meanwhile. Removing or replacing it does no harm.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_system_family(family: &str) -> Result<Option<Self>, InvalidFont> {
        FontDiscovery::new()
            .font_for_family(family)
            .map(|font| {
                Ok(Self {
                    primary: discovered_font_ref(font)?,
                    fallbacks: Vec::new(),
                    variant: FontVariant::default(),
                    cache_id: next_font_stack_id(),
                })
            })
            .transpose()
    }

    /// Add a fallback font to this stack.
    ///
    /// # Arguments
    ///
    /// * `font_bytes` - Fallback font bytes with static lifetime.
    ///
    /// # Returns
    ///
    /// `Ok(())` when the fallback was accepted.
    pub fn add_fallback(&mut self, font_bytes: &'static [u8]) -> Result<(), InvalidFont> {
        let font = FontFace::from_slice(font_bytes)?;
        self.fallbacks.push(font);
        self.cache_id = next_font_stack_id();
        Ok(())
    }

    /// Return a copy of this stack with an additional fallback font.
    ///
    /// # Arguments
    ///
    /// * `font_bytes` - Fallback font bytes with static lifetime.
    ///
    /// # Returns
    ///
    /// The updated font stack if the fallback was accepted.
    pub fn with_fallback(mut self, font_bytes: &'static [u8]) -> Result<Self, InvalidFont> {
        self.add_fallback(font_bytes)?;
        Ok(self)
    }

    /// Return the cache identity for this stack.
    ///
    /// # Returns
    ///
    /// A stable identity for the current primary/fallback sequence.
    pub fn cache_id(&self) -> usize {
        self.cache_id
    }
}

#[derive(Clone)]
struct DefaultFontState {
    font: Option<FontFace>,
    fallback_fonts: Vec<FontFace>,
    #[cfg(not(target_arch = "wasm32"))]
    discovery: Option<FontDiscovery>,
    cache_id: usize,
    load_attempted: bool,
}

static DEFAULT_FONT: Mutex<DefaultFontState> = Mutex::new(DefaultFontState {
    font: None,
    fallback_fonts: Vec::new(),
    #[cfg(not(target_arch = "wasm32"))]
    discovery: None,
    cache_id: 0,
    load_attempted: false,
});

fn clear_text_caches() {
    if let Some(cache) = GLYPH_CACHE.lock().as_mut() {
        cache.clear();
    }
    TEXT_METRICS_CACHE.lock().entries.clear();
    if let Some(cache) = TEXT_RUN_CACHE.lock().as_mut() {
        cache.clear();
    }
}

/// Set the default UI font
///
/// # Arguments
///
/// * `font_bytes` - Font bytes with static lifetime.
///
/// # Returns
///
/// `Ok(())` when the font was accepted.
pub fn set_default_font(font_bytes: &'static [u8]) -> Result<(), InvalidFont> {
    let font = FontFace::from_slice(font_bytes)?;
    let mut state = DEFAULT_FONT.lock();
    state.font = Some(font);
    #[cfg(not(target_arch = "wasm32"))]
    {
        state.discovery = None;
    }
    state.cache_id = next_font_stack_id();
    drop(state);
    clear_text_caches();
    Ok(())
}

/// Replace the system-wide default UI font stack.
///
/// Existing widgets continue to use the default stack through regular text
/// drawing APIs. Widgets that need app-local fonts can keep their own
/// [`FontStack`] and pass it to the explicit font-stack APIs.
///
/// # Arguments
///
/// * `font_stack` - New system-wide default font stack.
///
/// # Returns
///
/// Nothing.
pub fn set_default_font_stack(font_stack: FontStack) {
    let FontStack {
        primary,
        fallbacks,
        cache_id,
        ..
    } = font_stack;
    let mut state = DEFAULT_FONT.lock();
    state.font = Some(primary);
    state.fallback_fonts = fallbacks;
    #[cfg(not(target_arch = "wasm32"))]
    {
        state.discovery = None;
    }
    state.cache_id = cache_id;
    drop(state);
    clear_text_caches();
}

/// Add a fallback UI font.
///
/// Fallback fonts are consulted when the primary default font has no glyph for
/// a character. Later UI settings can use this API to make fonts configurable.
///
/// # Arguments
///
/// * `font_bytes` - Fallback font bytes with static lifetime.
///
/// # Returns
///
/// `Ok(())` when the font was accepted.
pub fn add_default_font_fallback(font_bytes: &'static [u8]) -> Result<(), InvalidFont> {
    let font = FontFace::from_slice(font_bytes)?;
    let mut state = DEFAULT_FONT.lock();
    state.fallback_fonts.push(font);
    #[cfg(not(target_arch = "wasm32"))]
    {
        state.discovery = None;
    }
    state.cache_id = next_font_stack_id();
    drop(state);
    clear_text_caches();
    Ok(())
}

/// Clear all fallback UI fonts.
///
/// # Returns
///
/// Nothing.
pub fn clear_default_font_fallbacks() {
    let mut state = DEFAULT_FONT.lock();
    state.fallback_fonts.clear();
    #[cfg(not(target_arch = "wasm32"))]
    {
        state.discovery = None;
    }
    state.cache_id = next_font_stack_id();
    drop(state);
    clear_text_caches();
}

#[cfg(not(target_arch = "wasm32"))]
fn load_fonts_from_rootfs_once() {
    // A caller must not observe `load_attempted` before discovery finishes:
    // otherwise it can retain an empty text picture while another thread loads
    // the font, and later full renders produce different pixels.
    static INITIALIZE: std::sync::Once = std::sync::Once::new();
    INITIALIZE.call_once(load_fonts_from_rootfs);
}

#[cfg(not(target_arch = "wasm32"))]
fn load_fonts_from_rootfs() {
    let should_try = {
        let mut state = DEFAULT_FONT.lock();
        if state.font.is_some() || state.load_attempted {
            false
        } else {
            state.load_attempted = true;
            true
        }
    };

    if !should_try {
        return;
    }

    let mut discovery = FontDiscovery::new();
    let Some(font) = ['A', 'a', '日']
        .into_iter()
        .find_map(|ch| discovery.font_for_char(ch))
    else {
        return;
    };
    let Ok(font) = discovered_font_ref(font) else {
        return;
    };

    let mut state = DEFAULT_FONT.lock();
    if state.font.is_none() {
        state.font = Some(font);
        state.discovery = Some(discovery);
        state.cache_id = next_font_stack_id();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn discovered_font_ref(font: DiscoveredFont) -> Result<FontFace, InvalidFont> {
    let mut face = FontFace::from_collection(font.data, font.index)?;
    face.source = Some(font.source);
    Ok(face)
}

#[cfg(not(target_arch = "wasm32"))]
fn ensure_default_font_coverage(text: &str) {
    let mut changed = false;
    let mut state = DEFAULT_FONT.lock();
    for ch in text
        .chars()
        .filter(|ch| !ch.is_control() && !is_zero_width_format(*ch))
    {
        let covered = state.font.as_ref().is_some_and(|font| font.has(ch))
            || state.fallback_fonts.iter().any(|font| font.has(ch));
        if covered || state.fallback_fonts.len() + 1 >= provided::SLOT as usize {
            continue;
        }
        let Some(candidate) = state
            .discovery
            .as_mut()
            .and_then(|discovery| discovery.font_for_char(ch))
        else {
            continue;
        };
        let Ok(font) = discovered_font_ref(candidate) else {
            continue;
        };
        state.fallback_fonts.push(font);
        state.cache_id = next_font_stack_id();
        changed = true;
    }
    drop(state);
    if changed {
        clear_text_caches();
    }
}

fn clone_default_font_stack() -> Option<FontStack> {
    let state = DEFAULT_FONT.lock();
    state.font.clone().map(|primary| FontStack {
        primary,
        fallbacks: state.fallback_fonts.clone(),
        variant: FontVariant::default(),
        cache_id: state.cache_id,
    })
}

fn default_font_stack_for_text(text: &str) -> Option<FontStack> {
    load_fonts_from_rootfs_once();
    #[cfg(not(target_arch = "wasm32"))]
    ensure_default_font_coverage(text);
    clone_default_font_stack()
}

/// Return the current system-wide default font stack.
///
/// # Returns
///
/// The default font stack when a primary font is available.
pub fn default_font_stack() -> Option<FontStack> {
    load_fonts_from_rootfs_once();
    clone_default_font_stack()
}

fn fullwidth_ascii_fallback(ch: char) -> Option<char> {
    let code = ch as u32;
    if (0xff01..=0xff5e).contains(&code) {
        core::char::from_u32(code - 0xfee0)
    } else if code == 0x3000 {
        Some(' ')
    } else {
        None
    }
}

fn select_font_for_char(ch: char, font_stack: &FontStack) -> (&FontFace, u8, char) {
    if font_stack.primary.has(ch) {
        return (&font_stack.primary, 0, ch);
    }
    for (index, font) in font_stack.fallbacks.iter().enumerate() {
        if font.has(ch) {
            return (font, index.saturating_add(1) as u8, ch);
        }
    }

    if provided::advance(ch, font_stack.variant).is_some() {
        return (&font_stack.primary, provided::SLOT, ch);
    }

    if let Some(fallback_ch) = fullwidth_ascii_fallback(ch) {
        if font_stack.primary.has(fallback_ch) {
            return (&font_stack.primary, 0, fallback_ch);
        }
        for (index, font) in font_stack.fallbacks.iter().enumerate() {
            if font.has(fallback_ch) {
                return (font, index.saturating_add(1) as u8, fallback_ch);
            }
        }
    }

    (&font_stack.primary, 0, ch)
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

/// Measure text using the global default vector font
///
/// Font size is logical pixels per em. Returns `(width, height)` in logical
/// pixels, with height including the primary face's ascent and descent.
pub fn measure_text_sized(text: &str, font_size_px: f32) -> (u32, u32) {
    if let Some(font_stack) = default_font_stack_for_text(text) {
        measure_text_sized_with_font_stack(text, font_size_px, &font_stack)
    } else {
        fallback_text_metrics(text, font_size_px)
    }
}

/// Resolve fallback coverage once for a layout, then measure each scalar once.
/// Keep fractional advances until the end of each prefix, matching drawing and
/// `measure_text_uncached` rather than summing independently rounded widths.
pub(crate) struct TextMeasure {
    font_stack: Option<FontStack>,
    /// Set instead of `font_stack` for a variant of the default font.
    variant_stack: Option<Arc<FontStack>>,
    font_size: f32,
    font_revision: usize,
}

impl TextMeasure {
    pub(crate) fn with_font_stack(font_size: f32, font_stack: &FontStack) -> Self {
        Self {
            font_stack: Some(font_stack.clone()),
            variant_stack: None,
            font_size,
            font_revision: font_stack.cache_id(),
        }
    }

    pub(crate) fn new(text: &str, font_size: f32) -> Self {
        let fallback_revision = text_font_revision();
        let font_stack = default_font_stack_for_text(text);
        let font_revision = font_stack
            .as_ref()
            .map(FontStack::cache_id)
            .unwrap_or(fallback_revision);
        Self {
            font_stack,
            variant_stack: None,
            font_size,
            font_revision,
        }
    }

    /// Measure `text` in a variant of the default font. The revision is the
    /// one of the default font, which every variant follows.
    pub(crate) fn variant(text: &str, font_size: f32, variant: FontVariant) -> Self {
        if variant.is_regular() {
            return Self::new(text, font_size);
        }
        let variant_stack = font_variant_stack(text, variant);
        Self {
            font_stack: None,
            variant_stack,
            font_size,
            font_revision: text_font_revision(),
        }
    }

    fn stack(&self) -> Option<&FontStack> {
        self.font_stack.as_ref().or(self.variant_stack.as_deref())
    }

    /// What to draw a variant with. Regular text follows the default font.
    pub(crate) fn variant_stack(&self) -> Option<&Arc<FontStack>> {
        self.variant_stack.as_ref()
    }

    pub(crate) fn metrics(&self) -> FontMetrics {
        match self.stack() {
            Some(stack) => font_metrics_sized_with_font_stack(self.font_size, stack),
            None => font_metrics_sized(self.font_size),
        }
    }

    pub(crate) fn size(&self, text: &str) -> (u32, u32) {
        match self.stack() {
            Some(stack) => measure_text_sized_with_font_stack(text, self.font_size, stack),
            None => fallback_text_metrics(text, self.font_size),
        }
    }

    /// The width of a text that is not going to be shown, so that it takes no
    /// place among those that are.
    pub(crate) fn width_once(&self, text: &str) -> f32 {
        let width = match self.stack() {
            Some(stack) => ceil_i32(shaping::width_once(text, self.font_size, stack)),
            None => fallback_text_metrics(text, self.font_size).0 as i32,
        };
        width.max(0) as f32
    }

    pub(crate) fn font_size(&self) -> f32 {
        self.font_size
    }

    pub(crate) fn font_revision(&self) -> usize {
        self.font_revision
    }

    pub(crate) fn advance(&self, ch: char) -> f32 {
        if is_zero_width_format(ch) {
            return 0.0;
        }
        if let Some(stack) = self.stack() {
            let (font, slot, render_ch) = select_font_for_char(ch, stack);
            if slot == provided::SLOT {
                let advance = provided::room(ch, stack.variant);
                return advance.unwrap_or(0.0) * self.font_size;
            }
            let even = font.digit_advance(render_ch, self.font_size);
            even.unwrap_or_else(|| em_advance(font, render_ch, self.font_size))
        } else {
            ceil_i32(self.font_size.max(1.0) * 0.60).max(1) as f32
        }
    }

    pub(crate) fn prefix_widths(&self, text: &str) -> Vec<f32> {
        if let Some(stack) = self.stack() {
            shaping::shape_text(text, self.font_size, stack)
                .prefix_widths
                .clone()
        } else {
            let mut result = alloc::vec![0.0; text.len() + 1];
            let mut x = 0.0;
            for (byte, ch) in text.char_indices() {
                result[byte..byte + ch.len_utf8()].fill(x);
                x += self.advance(ch);
                result[byte + ch.len_utf8()] = x;
            }
            result
        }
    }

    pub(crate) fn rounded_width(advance: f32) -> f32 {
        ceil_i32(advance).max(0) as f32
    }

    /// Distance between the origins of two lines, as text drawing advances.
    pub(crate) fn line_height(&self) -> f32 {
        match self.stack() {
            Some(stack) => line_height_sized_with_font_stack(self.font_size, stack) as f32,
            None => fallback_line_height(self.font_size) as f32,
        }
    }
}

pub(crate) fn text_font_revision() -> usize {
    load_fonts_from_rootfs_once();
    DEFAULT_FONT.lock().cache_id
}

/// Measure text using an explicit font stack.
///
/// # Arguments
///
/// * `text` - Text to measure.
/// * `font_size_px` - Font size in pixels.
/// * `font_stack` - Font stack to use.
///
/// # Returns
///
/// `(width, height)` in pixels.
pub fn measure_text_sized_with_font_stack(
    text: &str,
    font_size_px: f32,
    font_stack: &FontStack,
) -> (u32, u32) {
    TEXT_METRICS_CACHE
        .lock()
        .get_or_compute(text, font_size_px, font_stack.cache_id(), || {
            measure_text_uncached(text, font_size_px, font_stack)
        })
}

/// Floating-point font metrics in logical pixels, relative to the baseline.
/// Ascent and descent are positive distances; leading is extra inter-line space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
}

impl FontMetrics {
    /// Height of a single typographic line, excluding inter-line leading.
    pub fn height(self) -> f32 {
        self.ascent + self.descent
    }

    /// Baseline relative to the top of a vertically centered control.
    /// This is independent of the label's ink (capitals, descenders or symbols).
    pub fn centered_baseline(self, height: f32) -> f32 {
        (height - self.height()) * 0.5 + self.ascent
    }
}

/// Metrics of the primary UI face at the same em scale used by glyph drawing.
/// Keep these fractional until rasterization; line spacing is not a control's
/// single-line height. Without a font, preserve the existing em-height fallback.
pub fn font_metrics_sized(font_size_px: f32) -> FontMetrics {
    default_font_stack().map_or(
        FontMetrics {
            ascent: font_size_px.max(1.0),
            descent: 0.0,
            leading: 0.0,
        },
        |stack| font_metrics_sized_with_font_stack(font_size_px, &stack),
    )
}

/// Baseline metrics for an explicit primary face. Fallback glyphs use this same
/// primary baseline, as in `rasterize_text_with_font_stack`.
pub fn font_metrics_sized_with_font_stack(
    font_size_px: f32,
    font_stack: &FontStack,
) -> FontMetrics {
    let scaled = font_stack
        .primary
        .as_scaled(em_scale(&font_stack.primary, font_size_px));
    FontMetrics {
        ascent: scaled.ascent(),
        descent: -scaled.descent(),
        leading: scaled.line_gap(),
    }
}

/// Return the line advance used by text drawing for the default vector font.
///
/// # Arguments
///
/// * `font_size_px` - Font size in pixels.
///
/// # Returns
///
/// Distance in pixels between two text line origins.
pub fn line_height_sized(font_size_px: f32) -> u32 {
    if let Some(font_stack) = default_font_stack() {
        line_height_sized_with_font_stack(font_size_px, &font_stack)
    } else {
        fallback_line_height(font_size_px)
    }
}

/// Return the line advance used by text drawing for an explicit font stack.
///
/// # Arguments
///
/// * `font_size_px` - Font size in pixels.
/// * `font_stack` - Font stack to use.
///
/// # Returns
///
/// Distance in pixels between two text line origins.
pub fn line_height_sized_with_font_stack(font_size_px: f32, font_stack: &FontStack) -> u32 {
    ceil_i32(line_advance(font_size_px, font_stack)).max(1) as u32
}

fn fallback_line_height(font_size_px: f32) -> u32 {
    ceil_i32(font_size_px.max(1.0)).max(1) as u32
}

// Formatting scalars have no standalone ink or advance. A font may omit them
// (or assign a visible .notdef width); never turn a join/variation selector
// into a replacement character. Keep them with their run for shaping.
fn is_zero_width_format(ch: char) -> bool {
    matches!(ch, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

// Public font sizes are logical pixels per em. ab_glyph's PxScale instead
// measures ascent minus descent, which varies independently between faces.
// Convert each face, including fallbacks, without adding character spacing.
fn em_scale(font: &FontArc, em_pixels: f32) -> PxScale {
    let units = font
        .units_per_em()
        .unwrap_or_else(|| font.height_unscaled());
    PxScale::from(em_pixels * font.height_unscaled() / units)
}

fn em_advance(font: &FontArc, ch: char, em_pixels: f32) -> f32 {
    let units = font
        .units_per_em()
        .unwrap_or_else(|| font.height_unscaled());
    // Use the original horizontal metrics directly; converting through a
    // rounded vertical PxScale can push an integral advance just over a pixel.
    font.h_advance_unscaled(font.glyph_id(ch)) * em_pixels / units
}

fn line_advance(font_size_px: f32, font_stack: &FontStack) -> f32 {
    let scale = em_scale(&font_stack.primary, font_size_px);
    let scaled = font_stack.primary.as_scaled(scale);
    scaled.height() + scaled.line_gap()
}

fn fallback_text_metrics(text: &str, font_size_px: f32) -> (u32, u32) {
    let fs = font_size_px.max(1.0);
    let char_w = ceil_i32(fs * 0.60).max(1) as u32;
    let w = (text.chars().filter(|ch| !is_zero_width_format(*ch)).count() as u32)
        .saturating_mul(char_w);
    let h = fallback_line_height(font_size_px);
    (w, h)
}

fn measure_text_uncached(text: &str, font_size_px: f32, font_stack: &FontStack) -> (u32, u32) {
    let layout = shaping::shape_text(text, font_size_px, font_stack);
    (
        ceil_i32(layout.width).max(0) as u32,
        ceil_i32(layout.height).max(0) as u32,
    )
}

/// Canvas for drawing operations
pub struct Canvas<'a> {
    buffer: &'a mut [u8],
    width: u32,
    height: u32,
    physical_width: u32,
    physical_height: u32,
    scale_milli: u32,
}

#[derive(Clone, Copy)]
struct PhysicalClip {
    rect: Rect,
    corner_radius: f32,
}

impl<'a> Canvas<'a> {
    /// Create a new canvas from a BGRA buffer
    pub fn new(buffer: &'a mut [u8], width: u32, height: u32) -> Self {
        Self {
            buffer,
            width,
            height,
            physical_width: width,
            physical_height: height,
            scale_milli: 1000,
        }
    }

    /// Create a canvas that draws logical coordinates into a scaled buffer.
    pub fn for_buffer(buffer: &'a mut Buffer) -> Self {
        let width = buffer.logical_width();
        let height = buffer.logical_height();
        let physical_width = buffer.width();
        let physical_height = buffer.height();
        let scale_milli = buffer.scale_milli();
        Self {
            buffer: buffer.data_mut(),
            width,
            height,
            physical_width,
            physical_height,
            scale_milli,
        }
    }

    /// Return the canvas width.
    ///
    /// # Returns
    ///
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Return the canvas height.
    ///
    /// # Returns
    ///
    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    fn scale_floor_i32(&self, value: i32) -> i32 {
        ((value as i64).saturating_mul(self.scale_milli as i64) / 1000) as i32
    }

    fn scale_ceil_i32(&self, value: i32) -> i32 {
        ((value as i64)
            .saturating_mul(self.scale_milli as i64)
            .saturating_add(999)
            / 1000) as i32
    }

    fn scale_len_u32(&self, value: u32) -> u32 {
        ((value as u64)
            .saturating_mul(self.scale_milli as u64)
            .saturating_add(999)
            / 1000)
            .max(1) as u32
    }

    /// Draw a single pixel
    pub fn put_pixel(&mut self, x: i32, y: i32, color: Color) {
        let px = self.scale_floor_i32(x);
        let py = self.scale_floor_i32(y);
        let w = self.scale_len_u32(1);
        let h = self.scale_len_u32(1);
        self.fill_physical_rect(px, py, w, h, color);
    }

    fn put_pixel_physical(&mut self, x: i32, y: i32, color: Color) {
        if x < 0 || x >= self.physical_width as i32 || y < 0 || y >= self.physical_height as i32 {
            return;
        }

        let offset = ((y as u32 * self.physical_width + x as u32) * 4) as usize;
        if offset + 4 <= self.buffer.len() {
            // Convert to BGRA and use little-endian bytes
            // to_bgra() produces 0xAARRGGBB which becomes [BB, GG, RR, AA] in little-endian
            let bgra = color.to_bgra();
            self.buffer[offset..offset + 4].copy_from_slice(&bgra.to_le_bytes());
        }
    }

    fn get_pixel_physical(&self, x: i32, y: i32) -> Color {
        if x < 0 || x >= self.physical_width as i32 || y < 0 || y >= self.physical_height as i32 {
            return Color::BLACK;
        }
        let offset = ((y as u32 * self.physical_width + x as u32) * 4) as usize;
        if offset + 4 > self.buffer.len() {
            return Color::BLACK;
        }
        // Read BGRA bytes as little-endian u32 and convert using from_bgra
        let bgra_bytes = [
            self.buffer[offset],
            self.buffer[offset + 1],
            self.buffer[offset + 2],
            self.buffer[offset + 3],
        ];
        Color::from_bgra(u32::from_le_bytes(bgra_bytes))
    }

    fn put_pixel_physical_alpha(&mut self, x: i32, y: i32, color: Color, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        // Full glyph coverage is still translucent when the text color is.
        if alpha >= 1.0 && color.a >= 1.0 {
            self.put_pixel_physical(x, y, color);
            return;
        }

        let dst = self.get_pixel_physical(x, y);

        // color.a is already in 0.0-1.0 range, not 0-255
        let src_a = (alpha * color.a).clamp(0.0, 1.0);
        let dst_a = dst.a.clamp(0.0, 1.0);
        let out_a = src_a + dst_a * (1.0 - src_a);

        if out_a <= 0.0 {
            self.put_pixel_physical(x, y, Color::rgba(0.0, 0.0, 0.0, 0.0));
            return;
        }

        let out_r = (color.r * src_a + dst.r * dst_a * (1.0 - src_a)) / out_a;
        let out_g = (color.g * src_a + dst.g * dst_a * (1.0 - src_a)) / out_a;
        let out_b = (color.b * src_a + dst.b * dst_a * (1.0 - src_a)) / out_a;
        let out_a_f32 = out_a;

        self.put_pixel_physical(x, y, Color::rgba(out_r, out_g, out_b, out_a_f32));
    }

    /// Fill a rectangle with a solid color
    pub fn fill_rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: Color) {
        let x0 = self.scale_floor_i32(x);
        let y0 = self.scale_floor_i32(y);
        let x1 = self.scale_ceil_i32(x.saturating_add(width as i32));
        let y1 = self.scale_ceil_i32(y.saturating_add(height as i32));
        let physical_width = (x1 - x0).max(0) as u32;
        let physical_height = (y1 - y0).max(0) as u32;
        self.fill_physical_rect(x0, y0, physical_width, physical_height, color);
    }

    fn fill_physical_rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: Color) {
        // Convert to BGRA and use little-endian bytes
        // to_bgra() produces 0xAARRGGBB which becomes [BB, GG, RR, AA] in little-endian
        let bgra = color.to_bgra();
        let bgra_bytes = bgra.to_le_bytes();

        for dy in 0..height {
            for dx in 0..width {
                let px = x + dx as i32;
                let py = y + dy as i32;

                if px < 0
                    || px >= self.physical_width as i32
                    || py < 0
                    || py >= self.physical_height as i32
                {
                    continue;
                }

                let offset = ((py as u32 * self.physical_width + px as u32) * 4) as usize;
                if offset + 4 <= self.buffer.len() {
                    self.buffer[offset..offset + 4].copy_from_slice(&bgra_bytes);
                }
            }
        }
    }

    /// Draw text with explicit font size
    ///
    /// `x,y` is the **top-left** of the text line
    pub fn draw_text_sized(&mut self, x: i32, y: i32, text: &str, color: Color, font_size_px: f32) {
        let Some(font_stack) = default_font_stack_for_text(text) else {
            return;
        };
        self.draw_text_sized_with_font_stack_internal(
            x as f32,
            y as f32,
            text,
            color,
            font_size_px,
            &font_stack,
            None,
        );
    }

    /// Draw text with explicit font size clipped to a logical rectangle.
    ///
    /// # Arguments
    ///
    /// * `x` - Left position in pixels.
    /// * `y` - Top position in pixels.
    /// * `text` - Text to draw.
    /// * `color` - Text color.
    /// * `font_size_px` - Font size in pixels.
    /// * `clip_rect` - Logical clip rectangle.
    /// * `corner_radius` - Logical rounded clip radius.
    pub fn draw_text_sized_clipped(
        &mut self,
        x: i32,
        y: i32,
        text: &str,
        color: Color,
        font_size_px: f32,
        clip_rect: Rect,
        corner_radius: f32,
    ) {
        let Some(font_stack) = default_font_stack_for_text(text) else {
            return;
        };
        self.draw_text_sized_with_font_stack_internal(
            x as f32,
            y as f32,
            text,
            color,
            font_size_px,
            &font_stack,
            Some(self.scale_clip(clip_rect, corner_radius)),
        );
    }

    /// Draw text with explicit font size and font stack.
    ///
    /// `x,y` is the **top-left** of the text line.
    ///
    /// # Arguments
    ///
    /// * `x` - Left position in pixels.
    /// * `y` - Top position in pixels.
    /// * `text` - Text to draw.
    /// * `color` - Text color.
    /// * `font_size_px` - Font size in pixels.
    /// * `font_stack` - Font stack to use.
    ///
    /// # Returns
    ///
    /// Nothing.
    pub fn draw_text_sized_with_font_stack(
        &mut self,
        x: i32,
        y: i32,
        text: &str,
        color: Color,
        font_size_px: f32,
        font_stack: &FontStack,
    ) {
        self.draw_text_sized_with_font_stack_internal(
            x as f32,
            y as f32,
            text,
            color,
            font_size_px,
            font_stack,
            None,
        );
    }

    /// Draw text using an explicit stack, clipped to a logical rectangle.
    /// The size is logical pixels per em, including for fallback faces.
    pub fn draw_text_sized_with_font_stack_clipped(
        &mut self,
        x: i32,
        y: i32,
        text: &str,
        color: Color,
        font_size_px: f32,
        font_stack: &FontStack,
        clip_rect: Rect,
        corner_radius: f32,
    ) {
        self.draw_text_sized_with_font_stack_internal(
            x as f32,
            y as f32,
            text,
            color,
            font_size_px,
            font_stack,
            Some(self.scale_clip(clip_rect, corner_radius)),
        );
    }

    pub(crate) fn draw_text_at(
        &mut self,
        position: crate::geometry::Point,
        text: &str,
        color: Color,
        font_size_px: f32,
        font_stack: Option<&FontStack>,
        clip: Option<(Rect, f32)>,
    ) {
        let default_stack;
        let stack = match font_stack {
            Some(stack) => stack,
            None => {
                default_stack = default_font_stack_for_text(text);
                let Some(stack) = default_stack.as_ref() else {
                    return;
                };
                stack
            }
        };
        let clip = clip.map(|(rect, radius)| self.scale_clip(rect, radius));
        self.draw_text_sized_with_font_stack_internal(
            position.x,
            position.y,
            text,
            color,
            font_size_px,
            stack,
            clip,
        );
    }

    fn draw_text_sized_with_font_stack_internal(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        color: Color,
        font_size_px: f32,
        font_stack: &FontStack,
        clip: Option<PhysicalClip>,
    ) {
        let origin_x = text_origin_physical(x, self.scale_milli);
        let origin_y = text_origin_y_physical(y, font_size_px, self.scale_milli, Some(font_stack));
        let glyphs =
            rasterize_text_with_font_stack(text, font_size_px, self.scale_milli, font_stack);

        for glyph in glyphs {
            let base_x = origin_x + glyph.x;
            let base_y = origin_y + glyph.y;
            for gy in 0..glyph.height {
                let row = (gy as usize) * (glyph.width as usize);
                for gx in 0..glyph.width {
                    let a = glyph.mask[row + gx as usize];
                    if a == 0 {
                        continue;
                    }
                    let alpha = (a as f32) / 255.0;
                    let px = base_x + gx as i32;
                    let py = base_y + gy as i32;
                    if let Some(clip) = clip
                        && !contains_rounded_rect(
                            clip.rect,
                            clip.corner_radius,
                            px as f32 + 0.5,
                            py as f32 + 0.5,
                        )
                    {
                        continue;
                    }
                    self.put_pixel_physical_alpha(px, py, color, alpha);
                }
            }
        }
    }

    fn scale_clip(&self, rect: Rect, corner_radius: f32) -> PhysicalClip {
        let scale = self.scale_milli as f32 / 1000.0;
        let edge = |value: f32| crate::renderer::snap_edge(value * scale);
        let x0 = libm::floorf(edge(rect.left()));
        let y0 = libm::floorf(edge(rect.top()));
        let x1 = libm::ceilf(edge(rect.right()));
        let y1 = libm::ceilf(edge(rect.bottom()));
        PhysicalClip {
            rect: Rect::from_xywh(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)),
            corner_radius: (corner_radius.max(0.0) * scale).max(0.0),
        }
    }

    /// Draw rectangle outline (1px border)
    pub fn draw_rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: Color) {
        if width == 0 || height == 0 {
            return;
        }

        self.fill_rect(x, y, width, 1, color);
        self.fill_rect(x, y + height as i32 - 1, width, 1, color);
        self.fill_rect(x, y, 1, height, color);
        self.fill_rect(x + width as i32 - 1, y, 1, height, color);
    }

    /// Draw line using Bresenham's algorithm
    pub fn draw_line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, color: Color) {
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };

        let mut err = dx + dy;
        loop {
            self.put_pixel(x0, y0, color);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }
}

fn contains_rounded_rect(rect: Rect, corner_radius: f32, px: f32, py: f32) -> bool {
    let left = rect.origin.x;
    let top = rect.origin.y;
    let right = rect.origin.x + rect.size.width;
    let bottom = rect.origin.y + rect.size.height;
    if px < left || px >= right || py < top || py >= bottom {
        return false;
    }

    let radius = corner_radius
        .max(0.0)
        .min(rect.size.width * 0.5)
        .min(rect.size.height * 0.5);
    if radius <= 0.0 {
        return true;
    }

    let cx = px.clamp(left + radius, right - radius);
    let cy = py.clamp(top + radius, bottom - radius);
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= radius * radius
}

#[cfg(test)]
mod text_run_tests {
    use super::*;

    std::thread_local! {
        // Like the allocation counter, observe only work done by this test's
        // thread; unrelated parallel tests can legitimately populate the cache.
        pub(super) static GLYPH_CACHE_LOOKUPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    }
    #[test]
    fn owned_faces_keep_metrics_and_fallbacks_after_source_and_original_stack_drop() {
        let owned =
            FontStack::from_owned(include_bytes!("testing/fonts/metrics-primary.ttf").to_vec())
                .unwrap();
        let fallback =
            FontStack::from_owned(include_bytes!("testing/fonts/metrics-fallback.ttf").to_vec())
                .unwrap();
        let stack = owned.clone().with_fallback_stack(&fallback);
        assert_ne!(stack.cache_id(), owned.cache_id());
        let expected = rasterize_text_with_font_stack("日☃", 20., 1000, &stack);
        drop(owned);
        drop(fallback);
        let cloned = stack.clone();
        assert_eq!(cloned.cache_id(), stack.cache_id());
        drop(stack);
        assert_eq!(
            expected,
            rasterize_text_with_font_stack("日☃", 20., 1000, &cloned)
        );
        assert_eq!(expected[1].key.font_slot, 1);
        assert!(FontStack::from_owned(vec![0; 16]).is_err());
    }

    #[test]
    fn explicit_stack_runs_reuse_masks_and_distinguish_fallbacks_size_and_dpi() {
        let primary = FontStack::new(include_bytes!("testing/fonts/metrics-primary.ttf")).unwrap();
        let stack = primary
            .clone()
            .with_fallback(include_bytes!("testing/fonts/metrics-fallback.ttf"))
            .unwrap();
        let first = rasterize_text_cached_with_font_stack("日☃", 20., 1250, &stack);
        assert_eq!(first.len(), 2);
        assert_eq!(first[1].key.font_slot, 1);
        assert_eq!(
            first.as_ref(),
            rasterize_text_with_font_stack("日☃", 20., 1250, &stack)
        );
        assert!(Arc::ptr_eq(
            &first,
            &rasterize_text_cached_with_font_stack("日☃", 20., 1250, &stack.clone())
        ));
        for (size, dpi, other) in [
            (21., 1250, &stack),
            (20., 2000, &stack),
            (20., 1250, &primary),
        ] {
            let next = rasterize_text_cached_with_font_stack("日☃", size, dpi, other);
            assert!(!Arc::ptr_eq(&first, &next));
            assert_ne!(first[0].key, next[0].key);
        }
    }

    #[test]
    fn metrics_cache_verifies_text_when_hashes_collide() {
        let mut cache = TextMetricsCache::new(8);
        assert!(
            TextMetricsKey::from_text("Aa", 14.0, 1) == TextMetricsKey::from_text("BB", 14.0, 1)
        );
        assert_eq!(cache.get_or_compute("Aa", 14.0, 1, || (11, 14)), (11, 14));
        assert_eq!(cache.get_or_compute("BB", 14.0, 1, || (17, 14)), (17, 14));
        assert_eq!(
            cache.get_or_compute("Aa", 14.0, 1, || panic!("cache miss")),
            (11, 14)
        );
        cache.get_or_compute(&"x".repeat(4097), 14.0, 1, || (4097, 14));
        assert_eq!(
            cache.entries.len(),
            2,
            "oversized strings must not be retained"
        );
    }
    fn glyph(bytes: usize) -> RasterizedGlyph {
        RasterizedGlyph {
            key: GlyphRasterKey {
                glyph_id: 65,
                subpixel_x: 0,
                scale_bits: 13.0_f32.to_bits(),
                font_stack_id: 1,
                font_slot: 0,
            },
            x: 2,
            y: 3,
            width: bytes as u32,
            height: 1,
            mask: alloc::vec![255; bytes].into(),
        }
    }
    #[test]
    fn text_runs_share_positions_and_masks_and_distinguish_font_scale_size_and_text() {
        let mut cache = TextRunCache::default();
        let original: Arc<[RasterizedGlyph]> = alloc::vec![glyph(20)].into();
        cache.insert("曲名", 13., 1000, 1, original.clone());
        let hit = cache.get("曲名", 13., 1000, 1).unwrap();
        assert!(Arc::ptr_eq(&original, &hit));
        assert_eq!(hit[0].x, 2);
        for (text, size, scale, font) in [
            ("別の曲", 13., 1000, 1),
            ("曲名", 14., 1000, 1),
            ("曲名", 13., 2000, 1),
            ("曲名", 13., 1000, 2),
        ] {
            assert!(cache.get(text, size, scale, font).is_none());
        }
        cache.clear();
        assert!(cache.get("曲名", 13., 1000, 1).is_none());
        assert_eq!(cache.bytes, 0);
    }
    #[test]
    fn text_run_retention_is_bounded_and_oversized_runs_do_not_flush_visible_text() {
        let mut cache = TextRunCache::default();
        for i in 0..TEXT_RUN_CACHE_ENTRIES + 88 {
            cache.insert(
                &alloc::format!("Track {i}"),
                13.,
                1000,
                1,
                alloc::vec![glyph(10)].into(),
            );
        }
        assert_eq!(cache.entries.len(), TEXT_RUN_CACHE_ENTRIES);
        assert!(cache.get("Track 0", 13., 1000, 1).is_none());
        let before = cache.entries.len();
        cache.insert(
            "huge",
            13.,
            1000,
            1,
            alloc::vec![glyph(TEXT_RUN_CACHE_BYTES)].into(),
        );
        assert_eq!(cache.entries.len(), before);
        for i in 0..16 {
            cache.insert(
                &alloc::format!("Large {i}"),
                13.,
                1000,
                1,
                alloc::vec![glyph(1024 * 1024)].into(),
            );
        }
        assert!(cache.bytes <= TEXT_RUN_CACHE_BYTES);
        assert!(cache.entries.len() < 16);
    }
    #[test]
    fn warm_text_runs_do_not_depend_on_individual_glyph_cache_retention() {
        let text = "GPU cache 日本語 カバー album";
        let first = rasterize_text_cached(text, 13., 1000);
        if first.is_empty() {
            return;
        }
        GLYPH_CACHE.lock().get_or_insert_default().clear();
        let lookups_before = GLYPH_CACHE_LOOKUPS.with(core::cell::Cell::get);
        let second = rasterize_text_cached(text, 13., 1000);
        assert!(Arc::ptr_eq(&first, &second));
        let work = crate::testing::alloc_counter::measure_allocations(|| {
            for _ in 0..100 {
                assert!(Arc::ptr_eq(&first, &rasterize_text_cached(text, 13., 1000)));
            }
        });
        assert_eq!(
            work.allocations, 0,
            "Warm runs must not allocate glyph arrays or masks"
        );
        assert_eq!(
            GLYPH_CACHE_LOOKUPS.with(core::cell::Cell::get),
            lookups_before,
            "Warm text must not consult the glyph cache or rerasterize evicted masks"
        );
        assert_eq!(first.as_ref(), rasterize_text(text, 13., 1000).as_slice());
    }
}

// Browser applications provide fonts explicitly; there is no system font filesystem.
#[cfg(target_arch = "wasm32")]
fn load_fonts_from_rootfs_once() {}

#[cfg(test)]
mod typography_tests;

#[cfg(test)]
mod text_alpha_tests {
    use super::*;

    #[test]
    fn full_coverage_keeps_translucent_text_composited_over_opaque_background() {
        let mut bytes = [255u8; 8];
        let mut canvas = Canvas::new(&mut bytes, 2, 1);
        let disabled = Color::rgba(0.0, 0.0, 0.0, 0.25);
        canvas.put_pixel_physical_alpha(0, 0, disabled, 254.0 / 255.0);
        canvas.put_pixel_physical_alpha(1, 0, disabled, 1.0);
        let edge = canvas.get_pixel_physical(0, 0);
        let core = canvas.get_pixel_physical(1, 0);
        assert_eq!(core.a, 1.0);
        assert!((core.r - 0.75).abs() < 1.0 / 255.0);
        assert!((edge.r - core.r).abs() <= 1.0 / 255.0);
    }

    #[test]
    fn zero_alpha_text_leaves_background_intact_even_at_full_coverage() {
        let mut bytes = [30u8, 60, 90, 255];
        let original = bytes;
        Canvas::new(&mut bytes, 1, 1).put_pixel_physical_alpha(
            0,
            0,
            Color::rgba(0.0, 0.0, 0.0, 0.0),
            1.0,
        );
        assert_eq!(bytes, original);
    }
}
