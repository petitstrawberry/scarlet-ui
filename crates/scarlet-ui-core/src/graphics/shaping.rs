//! One glyph layout for measurement, caret placement and rasterization.
//!
//! OpenType positioning is delegated to Rustybuzz (the Rust HarfBuzz port).
//! Coordinates stay fractional; only coverage masks quantize to raster phases.
use super::words::{Boundaries, RunGlyph};
use super::*;
use rustybuzz::ttf_parser::Tag;
use rustybuzz::{BufferFlags, Direction, ShapePlan, UnicodeBuffer};
use unicode_segmentation::UnicodeSegmentation;

// A parsed shaping face borrows the immutable outline font's shared bytes.
// Keep that owner and borrow together: no leaked font data or extended lifetime.
// Cloned font stacks share this lazy face; dropping the last clone releases it.
type ParsedFace<'a> = rustybuzz::Face<'a>;
self_cell::self_cell! {
    pub(super) struct OwnedFace {
        owner: FontArc,
        #[covariant]
        dependent: ParsedFace,
    }
}
impl core::fmt::Debug for OwnedFace {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OwnedFace").finish_non_exhaustive()
    }
}
/// What is looked up for almost every character of a text.
#[derive(Debug)]
pub(super) struct FaceFacts {
    /// The ASCII characters the font has glyphs for.
    ascii: u128,
    /// Where a text can be cut into words that are shaped apart from each other.
    boundaries: Option<Boundaries>,
    /// Set if the digits are to be equally wide.
    digits: Option<EvenDigits>,
}
impl FontFace {
    fn facts(&self) -> &FaceFacts {
        self.facts.get_or_init(|| {
            let has = |code: &u8| self.font.glyph_id(char::from(*code)).0 != 0;
            Box::new(FaceFacts {
                ascii: (0..128).filter(has).fold(0, |set, code| set | 1 << code),
                boundaries: words::boundaries(self.shaping_face()),
                digits: (self.has_even_digits).then(|| EvenDigits::of(self.shaping_face())),
            })
        })
    }
    /// Whether the font has a glyph for a character.
    pub(super) fn has(&self, ch: char) -> bool {
        if ch.is_ascii() {
            self.facts().ascii >> (ch as u32) & 1 != 0
        } else {
            self.font.glyph_id(ch).0 != 0
        }
    }
    /// The room for a character that gets the same as others of its kind.
    pub(super) fn digit_advance(&self, ch: char, size: f32) -> Option<f32> {
        if !self.has_even_digits || !ch.is_ascii_digit() {
            return None;
        }
        let units = self.shaping_face().units_per_em() as f32;
        (self.facts().digits.as_ref()).map(|digits| digits.room as f32 * size / units)
    }
    pub(super) fn shaping_face(&self) -> &rustybuzz::Face<'_> {
        self.shaping
            .get_or_init(|| {
                Box::new(OwnedFace::new(self.font.clone(), |font| {
                    rustybuzz::Face::from_slice(font.font_data(), self.index)
                        .expect("outline and shaping faces use the same validated font data")
                }))
            })
            .borrow_dependent()
    }
}

pub(super) struct PositionedGlyph {
    pub id: u16,
    pub font_slot: u8,
    pub x: f32,
    pub y: f32,
}

pub(super) struct ShapedText {
    pub glyphs: Vec<PositionedGlyph>,
    pub prefix_widths: Vec<f32>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct LayoutKey {
    text: Arc<str>,
    size: u32,
    stack: usize,
}
#[derive(Hash)]
struct LayoutQuery<'a> {
    text: &'a str,
    size: u32,
    stack: usize,
}
impl hashbrown::Equivalent<LayoutKey> for LayoutQuery<'_> {
    fn equivalent(&self, key: &LayoutKey) -> bool {
        self.size == key.size && self.stack == key.stack && self.text == key.text.as_ref()
    }
}
struct LayoutEntry {
    layout: Arc<ShapedText>,
    bytes: usize,
}
const MAX_LAYOUTS: usize = 2048;
struct LayoutCache {
    entries: hashbrown::HashMap<LayoutKey, LayoutEntry>,
    order: alloc::collections::VecDeque<LayoutKey>,
    bytes: usize,
}
impl LayoutCache {
    fn new() -> Self {
        Self {
            entries: hashbrown::HashMap::new(),
            order: alloc::collections::VecDeque::new(),
            bytes: 0,
        }
    }
    fn get(&self, query: &LayoutQuery<'_>) -> Option<Arc<ShapedText>> {
        self.entries.get(query).map(|e| Arc::clone(&e.layout))
    }
    fn insert(&mut self, query: LayoutQuery<'_>, layout: Arc<ShapedText>) {
        // Count the shared text once, both key records, and owned layout storage.
        let bytes = query.text.len()
            + 2 * core::mem::size_of::<LayoutKey>()
            + core::mem::size_of::<LayoutEntry>()
            + layout.prefix_widths.len() * core::mem::size_of::<f32>()
            + layout.glyphs.len() * core::mem::size_of::<PositionedGlyph>();
        if bytes > 64 * 1024 || self.entries.contains_key(&query) {
            return;
        }
        while self.entries.len() >= MAX_LAYOUTS || self.bytes + bytes > 4 * 1024 * 1024 {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&old) {
                self.bytes -= entry.bytes;
            }
        }
        let key = LayoutKey {
            text: query.text.into(),
            size: query.size,
            stack: query.stack,
        };
        self.order.push_back(key.clone());
        self.entries.insert(key, LayoutEntry { layout, bytes });
        self.bytes += bytes;
    }
}
// Lazy allocation avoids a process-global font owner.
static LAYOUTS: Mutex<Option<LayoutCache>> = Mutex::new(None);
struct PlanEntry {
    face: usize,
    script: rustybuzz::Script,
    plan: Arc<ShapePlan>,
}
static PLANS: Mutex<Vec<PlanEntry>> = Mutex::new(Vec::new());

pub(super) fn shape_text(text: &str, size: f32, stack: &FontStack) -> Arc<ShapedText> {
    let query = LayoutQuery {
        text,
        size: size.to_bits(),
        stack: stack.cache_id(),
    };
    if let Some(layout) = LAYOUTS.lock().as_ref().and_then(|cache| cache.get(&query)) {
        return layout;
    }
    let layout = Arc::new(shape_uncached(text, size, stack));
    LAYOUTS
        .lock()
        .get_or_insert_with(LayoutCache::new)
        .insert(query, Arc::clone(&layout));
    layout
}

/// The width without keeping the layout.
pub(super) fn width_once(text: &str, size: f32, stack: &FontStack) -> f32 {
    shape_uncached(text, size, stack).width
}

/// Shape without composing the text from words, and tell whether that is what
/// usually happens.
#[cfg(test)]
pub(super) fn shape_whole(stack: &FontStack, text: &str) -> (ShapedText, bool) {
    WHOLE.with(|whole| whole.set(true));
    let shaped = shape_uncached(text, 13., stack);
    WHOLE.with(|whole| whole.set(false));
    (shaped, stack.primary.facts().boundaries.is_some())
}
#[cfg(test)]
std::thread_local!(static WHOLE: core::cell::Cell<bool> = const { core::cell::Cell::new(false) });

fn shape_uncached(text: &str, size: f32, stack: &FontStack) -> ShapedText {
    let metrics = font_metrics_sized_with_font_stack(size, stack);
    let line_height = metrics.height() + metrics.leading;
    let mut result = ShapedText {
        glyphs: Vec::new(),
        prefix_widths: alloc::vec![0.0; text.len() + 1],
        width: 0.0,
        height: metrics.height(),
    };
    let mut line_start = 0;
    for (line_index, line) in text.split('\n').enumerate() {
        let mut run_start = 0;
        let mut run_is_plain = true;
        let mut run_slot = 0;
        let mut run_font = &stack.primary;
        let mut x = 0.0;
        for (byte, ch) in line.char_indices() {
            let (font, slot, render_ch) = if is_zero_width_format(ch) {
                (run_font, run_slot, ch)
            } else {
                select_font_for_char(ch, stack)
            };
            if slot != run_slot && byte > run_start {
                shape_run(
                    &line[run_start..byte],
                    run_start + line_start,
                    run_is_plain,
                    (run_font, stack.variant),
                    run_slot,
                    size,
                    &mut x,
                    line_index as f32 * line_height,
                    &mut result,
                );
                run_start = byte;
                run_is_plain = true;
            }
            run_slot = slot;
            run_font = font;
            run_is_plain &= render_ch == ch;
        }
        if line.len() > run_start {
            shape_run(
                &line[run_start..],
                run_start + line_start,
                run_is_plain,
                (run_font, stack.variant),
                run_slot,
                size,
                &mut x,
                line_index as f32 * line_height,
                &mut result,
            );
        }
        result.prefix_widths[line_start + line.len()] = x;
        result.width = result.width.max(x);
        result.height = metrics.height() + line_index as f32 * line_height;
        line_start += line.len() + 1;
    }
    result
}

/// How a font shows digits of equal width.
#[derive(Debug)]
struct EvenDigits {
    /// The width of each, in the units of the font.
    room: i32,
    /// The usual glyph of each digit, and the one to show.
    glyphs: [(u16, u16); 10],
}

impl EvenDigits {
    fn of(face: &rustybuzz::Face<'_>) -> Self {
        // This can change other characters as well, such as a comma. So a text is
        // shaped without it, and only its digits are taken from here.
        let tabular = rustybuzz::Feature::new(Tag::from_bytes(b"tnum"), 1, ..);
        let glyph = |digit: usize, features: &[rustybuzz::Feature]| {
            let mut input = UnicodeBuffer::new();
            input.push_str(&"0123456789"[digit..=digit]);
            input.set_script(rustybuzz::script::LATIN);
            input.set_direction(Direction::LeftToRight);
            let shaped = rustybuzz::shape(face, features, input);
            (shaped.glyph_infos().first()).map_or(0, |info| info.glyph_id as u16)
        };
        let glyphs = core::array::from_fn(|digit| (glyph(digit, &[]), glyph(digit, &[tabular])));
        let widths = glyphs
            .iter()
            .map(|(_, shown)| natural_advance(face, *shown));
        Self {
            room: widths.max().unwrap_or(0),
            glyphs,
        }
    }
}

fn natural_advance(face: &rustybuzz::Face<'_>, glyph: u16) -> i32 {
    let glyph = rustybuzz::ttf_parser::GlyphId(glyph);
    i32::from(face.glyph_hor_advance(glyph).unwrap_or(0))
}

/// Give each digit the same room, whatever is next to it. Fonts without digits
/// for tables need this, and kerning depends on the digit in all of them.
fn even_out(text: &str, face: &rustybuzz::Face<'_>, digits: &EvenDigits, glyphs: &mut [RunGlyph]) {
    let is_digit = |at: usize| text.as_bytes().get(at).is_some_and(u8::is_ascii_digit);
    for index in 0..glyphs.len() {
        let end = (glyphs.get(index + 1)).map_or(text.len(), |next| next.cluster as usize);
        let glyph = &mut glyphs[index];
        let at = glyph.cluster as usize;
        if glyph.x_advance == 0 {
            continue;
        }
        // Not a digit that became something else together with what follows.
        if is_digit(at) && end == at + 1 {
            let (own, shown) = digits.glyphs[usize::from(text.as_bytes()[at] - b'0')];
            if glyph.id == own {
                glyph.id = shown;
            }
            glyph.x_offset = (digits.room - natural_advance(face, glyph.id)) / 2;
            glyph.x_advance = digits.room;
        } else if end > at && is_digit(end) {
            glyph.x_advance = natural_advance(face, glyph.id);
        }
    }
}

/// The glyphs of a text in one font. `script` is that of the text it is part of.
fn shape_glyphs(
    text: &str,
    plain: bool,
    script: Option<rustybuzz::Script>,
    font: &FontFace,
) -> Vec<RunGlyph> {
    let mut glyphs = shape_as_is(text, plain, script, font);
    if font.has_even_digits
        && let Some(digits) = &font.facts().digits
    {
        even_out(text, font.shaping_face(), digits, &mut glyphs);
    }
    glyphs
}

/// The same with the usual digits.
fn shape_as_is(
    text: &str,
    plain: bool,
    script: Option<rustybuzz::Script>,
    font: &FontFace,
) -> Vec<RunGlyph> {
    let face = font.shaping_face();
    let mut input = UnicodeBuffer::new();
    for (byte, ch) in text.char_indices() {
        let ch = if plain || font.has(ch) {
            ch
        } else {
            fullwidth_ascii_fallback(ch).unwrap_or(ch)
        };
        input.add(ch, byte as u32);
    }
    if let Some(script) = script {
        input.set_script(script);
    }
    input.guess_segment_properties();
    // The current controls have an LTR layout/caret model. Paragraph bidi is a
    // separate responsibility; don't silently reverse only their painted text.
    input.set_direction(Direction::LeftToRight);
    input.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
    // Every face follows its own OpenType features. No font-name, family or
    // monospace special cases, and no artificial tracking/width correction.
    let script = input.script();
    let plan = {
        let mut plans = PLANS.lock();
        if let Some(entry) = plans
            .iter()
            .find(|p| p.face == font.id && p.script == script)
        {
            Arc::clone(&entry.plan)
        } else {
            let plan = Arc::new(ShapePlan::new(
                face,
                Direction::LeftToRight,
                Some(script),
                None,
                &[],
            ));
            if plans.len() >= 64 {
                plans.remove(0);
            }
            plans.push(PlanEntry {
                face: font.id,
                script,
                plan: Arc::clone(&plan),
            });
            plan
        }
    };
    let shaped = rustybuzz::shape_with_plan(face, &plan, input);
    (shaped.glyph_infos().iter())
        .zip(shaped.glyph_positions())
        .map(|(info, position)| RunGlyph {
            id: info.glyph_id as u16,
            cluster: info.cluster,
            x_advance: position.x_advance,
            x_offset: position.x_offset,
            y_offset: position.y_offset,
        })
        .collect()
}

/// The script of a text, or `None` if it is not known without shaping.
fn known_script(text: &str) -> Option<rustybuzz::Script> {
    text.is_ascii().then(|| {
        if text.bytes().any(|byte| byte.is_ascii_alphabetic()) {
            rustybuzz::script::LATIN
        } else {
            rustybuzz::script::UNKNOWN
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn shape_run(
    text: &str,
    start: usize,
    // Whether the font has a glyph for each character itself.
    plain: bool,
    (font, variant): (&FontFace, FontVariant),
    slot: u8,
    size: f32,
    x: &mut f32,
    y: f32,
    result: &mut ShapedText,
) {
    result.prefix_widths[start..=start + text.len()].fill(*x);
    if slot == provided::SLOT {
        return provided::shape_run(text, start, variant, size, x, y, result);
    }
    #[cfg(test)]
    let plain = plain && !WHOLE.with(|whole| whole.get());
    if plain && let Some(boundaries) = &font.facts().boundaries {
        let script = known_script(text).unwrap_or_else(|| {
            let mut input = UnicodeBuffer::new();
            input.push_str(text);
            input.guess_segment_properties();
            input.script()
        });
        // An unknown script has to stay a guess.
        let given = (script != rustybuzz::script::UNKNOWN).then_some(script);
        let mut at = start;
        if words::visit(
            font.id,
            font.shaping_face(),
            boundaries,
            text,
            script,
            |word| shape_glyphs(word, true, given, font),
            |word, glyphs| {
                place_glyphs(word, at, glyphs, font, slot, size, x, y, result);
                at += word.len();
            },
        ) {
            return;
        }
    }
    let glyphs = shape_glyphs(text, plain, None, font);
    place_glyphs(text, start, &glyphs, font, slot, size, x, y, result);
}

#[allow(clippy::too_many_arguments)]
fn place_glyphs(
    text: &str,
    start: usize,
    glyphs: &[RunGlyph],
    font: &FontFace,
    slot: u8,
    size: f32,
    x: &mut f32,
    y: f32,
    result: &mut ShapedText,
) {
    let face = font.shaping_face();
    let factor = size / face.units_per_em() as f32;
    let extra = font.synthesis.extra_width(size);
    let mut i = 0;
    while i < glyphs.len() {
        let cluster = glyphs[i].cluster as usize;
        let left = *x;
        let mut end = i + 1;
        while end < glyphs.len() && glyphs[end].cluster == glyphs[i].cluster {
            end += 1;
        }
        let cluster_end = glyphs
            .get(end)
            .map_or(text.len(), |glyph| glyph.cluster as usize);
        for glyph in &glyphs[i..end] {
            result.glyphs.push(PositionedGlyph {
                id: glyph.id,
                font_slot: slot,
                x: *x + glyph.x_offset as f32 * factor,
                y: y - glyph.y_offset as f32 * factor,
            });
            if glyph.x_advance != 0 {
                *x += glyph.x_advance as f32 * factor + extra;
            }
        }
        // Carets stay at grapheme boundaries. For a Latin ligature distribute
        // its advance over the source graphemes, never over UTF-8 bytes/marks.
        let cluster_text = &text[cluster..cluster_end];
        i = end;
        if cluster_text.len() == 1 {
            result.prefix_widths[start + cluster] = left;
            result.prefix_widths[start + cluster_end] = *x;
            continue;
        }
        let count = cluster_text.graphemes(true).count().max(1);
        for (n, (byte, grapheme)) in cluster_text.grapheme_indices(true).enumerate() {
            let a = left + (*x - left) * n as f32 / count as f32;
            let b = left + (*x - left) * (n + 1) as f32 / count as f32;
            result.prefix_widths[start + cluster + byte..start + cluster + byte + grapheme.len()]
                .fill(a);
            result.prefix_widths[start + cluster + byte + grapheme.len()] = b;
        }
    }
    result.prefix_widths[start + text.len()] = *x;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signature(face: &rustybuzz::Face<'_>, text: &str) -> Vec<(u32, u32, i32, i32, i32, i32)> {
        let mut input = UnicodeBuffer::new();
        input.push_str(text);
        input.guess_segment_properties();
        input.set_direction(Direction::LeftToRight);
        input.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        let result = rustybuzz::shape(face, &[], input);
        result
            .glyph_infos()
            .iter()
            .zip(result.glyph_positions())
            .map(|(i, p)| {
                (
                    i.glyph_id,
                    i.cluster,
                    p.x_advance,
                    p.y_advance,
                    p.x_offset,
                    p.y_offset,
                )
            })
            .collect()
    }

    #[test]
    fn shared_face_matches_fresh_parser_for_static_owned_and_collection_fonts() {
        let bytes = include_bytes!("../testing/fonts/shaping.ttf");
        let mut fonts = alloc::vec![
            FontFace::from_slice(bytes).unwrap(),
            FontFace::from_vec(bytes.to_vec()).unwrap()
        ];
        #[cfg(not(target_arch = "wasm32"))]
        fonts.push(
            FontFace::from_collection(
                include_bytes!("../testing/fonts/shaping-collection.ttc").to_vec(),
                1,
            )
            .unwrap(),
        );
        for font in fonts {
            let cached = font.shaping_face();
            let fresh = rustybuzz::Face::from_slice(font.font_data(), font.index).unwrap();
            for text in [
                "AVfi",
                "A\u{301}V fi",
                "AV\u{200d}fi",
                "item 00124 · 0042",
                "日本語",
                "مرحبا",
            ] {
                assert_eq!(signature(cached, text), signature(&fresh, text));
            }
            assert_eq!(cached.units_per_em(), fresh.units_per_em());
        }
    }

    #[test]
    fn concurrent_clones_share_the_face_and_release_it_with_the_font() {
        let font =
            FontFace::from_vec(include_bytes!("../testing/fonts/shaping.ttf").to_vec()).unwrap();
        let weak = Arc::downgrade(&font.shaping);
        assert!(font.shaping.get().is_none());
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let clone = font.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    let face = clone.shaping_face();
                    let glyphs = signature(face, "AVfi");
                    (face as *const _ as usize, glyphs)
                })
            })
            .collect();
        let expected = (
            font.shaping_face() as *const _ as usize,
            signature(font.shaping_face(), "AVfi"),
        );
        for worker in workers {
            assert_eq!(worker.join().unwrap(), expected);
        }
        drop(font);
        assert!(
            weak.upgrade().is_none(),
            "parsed faces must not leak or live in a global owner cache"
        );
    }

    #[test]
    fn indexed_layout_cache_preserves_keys_fifo_and_memory_bounds() {
        let mut cache = LayoutCache::new();
        let layout = Arc::new(ShapedText {
            glyphs: Vec::new(),
            prefix_widths: alloc::vec![0.; 8],
            width: 12.,
            height: 13.,
        });
        fn query(text: &str) -> LayoutQuery<'_> {
            LayoutQuery {
                text,
                size: 13f32.to_bits(),
                stack: 1,
            }
        }
        for i in 0..MAX_LAYOUTS + 88 {
            cache.insert(query(&alloc::format!("label {i}")), layout.clone());
        }
        assert_eq!(cache.entries.len(), MAX_LAYOUTS);
        assert_eq!(cache.order.len(), MAX_LAYOUTS);
        assert!(cache.get(&query("label 87")).is_none());
        assert!(Arc::ptr_eq(
            &cache.get(&query("label 88")).unwrap(),
            &layout
        ));
        assert!(
            cache
                .get(&LayoutQuery {
                    text: "label 88",
                    size: 14f32.to_bits(),
                    stack: 1
                })
                .is_none()
        );
        assert!(
            cache
                .get(&LayoutQuery {
                    text: "label 88",
                    size: 13f32.to_bits(),
                    stack: 2
                })
                .is_none()
        );
        let bytes = cache.bytes;
        cache.insert(query("label 88"), layout.clone());
        assert_eq!(cache.bytes, bytes);
        assert_eq!(cache.order.len(), MAX_LAYOUTS);
        let large = Arc::new(ShapedText {
            glyphs: Vec::new(),
            prefix_widths: alloc::vec![0.; 8192],
            width: 10.,
            height: 10.,
        });
        for i in 0..600 {
            cache.insert(query(&alloc::format!("large {i}")), large.clone());
        }
        assert!(cache.entries.len() < MAX_LAYOUTS && cache.bytes <= 4 * 1024 * 1024);
        assert_eq!(
            cache.bytes,
            cache.entries.values().map(|e| e.bytes).sum::<usize>()
        );
        let oversized = Arc::new(ShapedText {
            glyphs: Vec::new(),
            prefix_widths: alloc::vec![0.; 20000],
            width: 10.,
            height: 10.,
        });
        cache.insert(query("oversized"), oversized);
        assert!(cache.get(&query("oversized")).is_none());
        assert_eq!(
            (layout.width, layout.height),
            (12., 13.),
            "eviction leaves outstanding layouts valid"
        );
    }
}
