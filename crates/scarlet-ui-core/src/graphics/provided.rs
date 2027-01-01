//! Glyphs that the platform draws for characters no font of the application has.
//!
//! In a browser an application has only the fonts that it brings, and cannot
//! read the ones of the system. The browser can draw with them, though.
use super::shaping::{PositionedGlyph, ShapedText};
use super::*;
use unicode_segmentation::UnicodeSegmentation;

/// The font slot of glyphs that a [`GlyphSource`] draws. No stack has so many
/// fonts.
pub(super) const SLOT: u8 = u8::MAX;
/// Longer words are cut, so that a glyph always fits a texture atlas.
const LONGEST_WORD: usize = 24;

/// The ink of a text that a [`GlyphSource`] drew. Start with the default, which
/// is empty, and set the fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GlyphCoverage {
    /// Physical pixels from the text origin to the left edge of the mask.
    pub left: i32,
    /// Physical pixels from the baseline down to the top edge of the mask, so
    /// that this is negative for most glyphs.
    pub top: i32,
    /// Width of the mask in physical pixels.
    pub width: u32,
    /// Height of the mask in physical pixels.
    pub height: u32,
    /// Row-major 8-bit coverage of `width * height` pixels.
    pub mask: Vec<u8>,
}

/// Measures and draws text that none of the application's fonts can show.
///
/// It is asked for one character or, in scripts whose letters join, one word at
/// a time. The answers are kept, so they have to stay the same.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct GlyphSource {
    /// The width of a text for a font size of 1, or `None` if it cannot be shown.
    pub advance: fn(text: &str, variant: FontVariant) -> Option<f32>,
    /// Draw a text with `em` physical pixels per em, `phase` of a pixel to the
    /// right of its origin. `None` if it has no ink.
    pub rasterize:
        fn(text: &str, variant: FontVariant, em: f32, phase: f32) -> Option<GlyphCoverage>,
}

impl GlyphSource {
    /// A source from its two functions. See the fields for what they do.
    pub const fn new(
        advance: fn(text: &str, variant: FontVariant) -> Option<f32>,
        rasterize: fn(
            text: &str,
            variant: FontVariant,
            em: f32,
            phase: f32,
        ) -> Option<GlyphCoverage>,
    ) -> Self {
        Self { advance, rasterize }
    }
}

struct Unit {
    text: Arc<str>,
    variant: FontVariant,
    advance: f32,
}

struct Provided {
    source: GlyphSource,
    ids: hashbrown::HashMap<(Arc<str>, FontVariant), Option<u16>>,
    units: Vec<Unit>,
}

static IS_SET: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static PROVIDED: Mutex<Option<Provided>> = Mutex::new(None);

/// Let `source` draw the characters that the fonts in use do not have.
///
/// The browser platform does this by itself with the fonts of the browser. Call
/// it before the first text is measured.
pub fn set_glyph_source(source: GlyphSource) {
    *PROVIDED.lock() = Some(Provided {
        source,
        ids: hashbrown::HashMap::new(),
        units: Vec::new(),
    });
    IS_SET.store(true, Ordering::Release);
    DEFAULT_FONT.lock().cache_id = next_font_stack_id();
    clear_text_caches();
}

/// Whether [`set_glyph_source`] was called.
pub fn has_glyph_source() -> bool {
    IS_SET.load(Ordering::Acquire)
}

/// The glyph of a text and its advance for a font size of 1.
fn unit(text: &str, variant: FontVariant) -> Option<(u16, f32)> {
    if !has_glyph_source() {
        return None;
    }
    let mut provided = PROVIDED.lock();
    let provided = provided.as_mut()?;
    let key = (Arc::<str>::from(text), variant);
    let id = match provided.ids.get(&key) {
        Some(id) => *id,
        None => {
            let id = u16::try_from(provided.units.len()).ok();
            let id = id.and_then(|id| {
                let advance = (provided.source.advance)(text, variant)?;
                provided.units.push(Unit {
                    text: Arc::clone(&key.0),
                    variant,
                    advance,
                });
                Some(id)
            });
            // The table is bounded by the ids, and is as large at most for the
            // texts without one.
            if provided.ids.len() < 2 * u16::MAX as usize {
                provided.ids.insert(key, id);
            }
            id
        }
    }?;
    Some((id, provided.units[id as usize].advance))
}

/// The advance of a character for a font size of 1, if it can be drawn.
pub(super) fn advance(ch: char, variant: FontVariant) -> Option<f32> {
    if !has_glyph_source() || ch.is_control() {
        return None;
    }
    let variant = variant.with_own_digits();
    unit(ch.encode_utf8(&mut [0; 4]), variant).map(|(_, advance)| advance)
}

pub(super) fn coverage(id: u16, em: f32, phase: f32) -> Option<GlyphCoverage> {
    let (source, text, variant) = {
        let provided = PROVIDED.lock();
        let provided = provided.as_ref()?;
        let unit = provided.units.get(id as usize)?;
        (provided.source, Arc::clone(&unit.text), unit.variant)
    };
    let found = (source.rasterize)(&text, variant, em, phase)?;
    let pixels = found.width as usize * found.height as usize;
    (pixels > 0 && found.mask.len() == pixels).then_some(found)
}

/// Whether a character is drawn the same whatever is next to it, as in Chinese,
/// Japanese and Korean, and for symbols.
fn stands_alone(ch: char) -> bool {
    matches!(ch as u32,
        0x2000..=0x2bff | 0x2e80..=0xa4cf | 0xac00..=0xd7ff | 0xe000..=0xfaff
        | 0xfe10..=0xfe6f | 0xff00..=0xffef | 0x1f000..=0x1faff | 0x20000..=0x3ffff)
}

/// Cut a run into what is drawn as one glyph, with each digit on its own if they
/// get the same room.
fn units(text: &str, even_digits: bool) -> impl Iterator<Item = &str> {
    let mut rest = text;
    core::iter::from_fn(move || {
        let mut end = 0;
        for (count, grapheme) in rest.graphemes(true).enumerate() {
            let alone = grapheme.chars().next().is_some_and(stands_alone)
                || even_digits && is_digit(grapheme);
            if count > 0 && (alone || count == LONGEST_WORD) {
                break;
            }
            end += grapheme.len();
            if alone {
                break;
            }
        }
        let (unit, after) = rest.split_at(end);
        rest = after;
        (!unit.is_empty()).then_some(unit)
    })
}

fn is_digit(text: &str) -> bool {
    matches!(text.as_bytes(), [digit] if digit.is_ascii_digit())
}

/// The room for each digit for a font size of 1.
fn digit_room(variant: FontVariant) -> f32 {
    ('0'..='9')
        .filter_map(|digit| advance(digit, variant))
        .fold(0.0, f32::max)
}

/// The advance of a character in a text.
pub(super) fn room(ch: char, variant: FontVariant) -> Option<f32> {
    let advance = advance(ch, variant)?;
    let is_even = variant.monospaced_digits && ch.is_ascii_digit();
    Some(if is_even {
        digit_room(variant)
    } else {
        advance
    })
}

/// Lay out a run of characters that no font has.
pub(super) fn shape_run(
    text: &str,
    start: usize,
    variant: FontVariant,
    size: f32,
    x: &mut f32,
    y: f32,
    result: &mut ShapedText,
) {
    let mut at = start;
    let even_digits = variant.monospaced_digits;
    // The source draws digits as it does without this.
    let variant = variant.with_own_digits();
    for text in units(text, even_digits) {
        let left = *x;
        if even_digits
            && is_digit(text)
            && let Some((id, advance)) = unit(text, variant)
        {
            let room = digit_room(variant);
            result.glyphs.push(PositionedGlyph {
                id,
                font_slot: SLOT,
                x: left + (room - advance) / 2.0 * size,
                y,
            });
            *x += room * size;
        } else if let Some((id, advance)) = unit(text, variant) {
            result.glyphs.push(PositionedGlyph {
                id,
                font_slot: SLOT,
                x: left,
                y,
            });
            *x += advance * size;
        }
        // Carets stand between the letters of a word too.
        let mut from = left;
        for (byte, grapheme) in text.grapheme_indices(true) {
            let end = byte + grapheme.len();
            let to = if end == text.len() {
                *x
            } else {
                let source = (PROVIDED.lock().as_ref()).map(|provided| provided.source);
                let advance = source.and_then(|source| (source.advance)(&text[..end], variant));
                (left + advance.unwrap_or(0.0) * size).clamp(from, (*x).max(from))
            };
            result.prefix_widths[at + byte..at + end].fill(from);
            result.prefix_widths[at + end] = to;
            from = to;
        }
        at += text.len();
    }
}

#[cfg(test)]
mod tests {
    use super::units;
    use alloc::vec::Vec;

    #[test]
    fn letters_that_join_stay_together_and_others_are_shared() {
        fn cut(text: &str) -> Vec<&str> {
            units(text, false).collect()
        }
        assert_eq!(
            cut("日本語、か\u{3099}"),
            ["日", "本", "語", "、", "か\u{3099}"]
        );
        assert_eq!(cut("한국"), ["한", "국"]);
        assert_eq!(cut("مرحبا"), ["مرحبا"]);
        assert_eq!(cut("हिन्दी字"), ["हिन्दी", "字"]);
        assert_eq!(cut("👩\u{200d}💻✓"), ["👩\u{200d}💻", "✓"]);
        let long = "ب".repeat(30);
        assert_eq!(cut(&long).len(), 2);
        assert!(cut("").is_empty());
        assert_eq!(cut("k 12 km"), ["k 12 km"]);
        assert_eq!(
            units("k 12 km", true).collect::<Vec<_>>(),
            ["k ", "1", "2", " km"]
        );
    }
}
