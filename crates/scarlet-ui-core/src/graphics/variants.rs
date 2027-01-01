//! Bold, italic and monospaced variants of the default UI fonts.
//!
//! A variant is a font stack of its own, so measuring, glyph caches and the
//! renderers treat it like any other stack. A family's own faces are used
//! where they are installed; otherwise the regular outlines are thickened or
//! slanted.
use super::*;

/// How heavy the strokes of text are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FontWeight {
    /// Thinner than ordinary text, if the font has such a face.
    Light,
    /// Ordinary text.
    #[default]
    Regular,
    /// Slightly heavier than ordinary text, if the font has such a face.
    Medium,
    /// For labels that stand out a little.
    Semibold,
    /// For strong emphasis.
    Bold,
    /// The heaviest text.
    Heavy,
}

impl FontWeight {
    /// The number OpenType and CSS use for this weight.
    pub const fn value(self) -> u16 {
        match self {
            Self::Light => 300,
            Self::Regular => 400,
            Self::Medium => 500,
            Self::Semibold => 600,
            Self::Bold => 700,
            Self::Heavy => 800,
        }
    }

    /// Whether it must not look like regular text.
    const fn is_bold(self) -> bool {
        self.value() >= 600
    }
}

/// A variant of the default UI font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FontVariant {
    /// How heavy the strokes are.
    pub weight: FontWeight,
    /// Whether the letters are slanted.
    pub italic: bool,
    /// Whether all letters are equally wide, as for code.
    pub monospaced: bool,
    /// Whether the digits are equally wide, while the letters are not.
    pub monospaced_digits: bool,
}

impl FontVariant {
    /// The ordinary letters.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let strong = FontVariant::new().weight(FontWeight::Bold).italic();
    /// assert!(strong.italic && !strong.monospaced);
    /// ```
    pub const fn new() -> Self {
        Self {
            weight: FontWeight::Regular,
            italic: false,
            monospaced: false,
            monospaced_digits: false,
        }
    }

    /// Set how heavy the strokes are.
    pub const fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    /// Slant the letters.
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Make all letters equally wide.
    pub const fn monospaced(mut self) -> Self {
        self.monospaced = true;
        self
    }

    /// Make the digits equally wide, so that a number keeps its width while it
    /// changes. The letters stay as they are.
    ///
    /// The font's own digits for tables are used if it has them. Otherwise each
    /// digit gets the room of the widest one.
    pub const fn monospaced_digits(mut self) -> Self {
        self.monospaced_digits = true;
        self
    }

    pub(super) const fn with_own_digits(mut self) -> Self {
        self.monospaced_digits = false;
        self
    }

    pub(crate) fn is_regular(self) -> bool {
        self == Self::default()
    }
}

/// How outlines are changed to stand in for a face that is not installed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Synthesis {
    pub embolden: bool,
    pub slant: bool,
}

/// Horizontal distance per unit of height, about 12 degrees.
const SLANT: f32 = 0.21;

impl Synthesis {
    /// How much wider strokes and advances get at `em` pixels.
    pub fn extra_width(self, em: f32) -> f32 {
        if self.embolden { em / 28.0 } else { 0.0 }
    }

    pub fn slant(self, outline: &mut ab_glyph::Outline) {
        use ab_glyph::OutlineCurve as Curve;
        if !self.slant {
            return;
        }
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        let mut slant = |point: &mut ab_glyph::Point| {
            point.x += point.y * SLANT;
            left = left.min(point.x);
            right = right.max(point.x);
        };
        for curve in &mut outline.curves {
            match curve {
                Curve::Line(a, b) => [a, b].into_iter().for_each(&mut slant),
                Curve::Quad(a, b, c) => [a, b, c].into_iter().for_each(&mut slant),
                Curve::Cubic(a, b, c, d) => [a, b, c, d].into_iter().for_each(&mut slant),
            }
        }
        if left <= right {
            outline.bounds.min.x = left;
            outline.bounds.max.x = right;
        }
    }

    /// Spread the ink of a mask to the right by a fraction of the em size.
    pub fn embolden(self, mask: Vec<u8>, width: u32, em: f32) -> (Vec<u8>, u32) {
        let extra = self.extra_width(em);
        if extra <= 0.0 {
            return (mask, width);
        }
        let whole = extra as usize;
        let part = extra - whole as f32;
        let (from, to) = (width as usize, width as usize + whole + 1);
        let mut wide = alloc::vec![0; mask.len() / from.max(1) * to];
        for (row, out) in mask.chunks_exact(from).zip(wide.chunks_exact_mut(to)) {
            let ink = |x: usize| row.get(x).copied().unwrap_or(0);
            for (x, out) in out.iter_mut().enumerate() {
                let near = (0..=whole.min(x)).map(|shift| ink(x - shift)).max();
                // The shape moved by the exact, fractional distance.
                let a = x.checked_sub(whole).map_or(0, ink) as f32;
                let b = x.checked_sub(whole + 1).map_or(0, ink) as f32;
                *out = near.unwrap_or(0).max((a + (b - a) * part) as u8);
            }
        }
        (wide, to as u32)
    }
}

struct Variant {
    base: usize,
    variant: FontVariant,
    stack: Arc<FontStack>,
}

struct Variants {
    /// Faces an application chose with [`set_default_font_variant`].
    chosen: Vec<(FontVariant, FontStack)>,
    /// The stacks made from the current default stack.
    made: Vec<Variant>,
    /// Faces found for a face of the default stack. They outlive the stacks,
    /// which are made anew whenever text needs another fallback font.
    faces: Vec<(usize, FontVariant, Vec<FontFace>)>,
}

static VARIANTS: Mutex<Variants> = Mutex::new(Variants {
    chosen: Vec::new(),
    made: Vec::new(),
    faces: Vec::new(),
});

/// Choose the fonts for a variant of the default UI font.
///
/// Without this, the variant uses the installed faces of the default font's
/// family, or else its regular face with thicker or slanted outlines. An
/// application that brings its own fonts, for example in a browser, can supply
/// their bold, italic and monospaced faces here.
pub fn set_default_font_variant(variant: FontVariant, fonts: FontStack) {
    let mut variants = VARIANTS.lock();
    variants.chosen.retain(|(other, _)| *other != variant);
    variants.chosen.push((variant, fonts));
    variants.made.clear();
    drop(variants);
    // Text that was measured with the previous fonts has to be measured again.
    DEFAULT_FONT.lock().cache_id = next_font_stack_id();
    clear_text_caches();
}

/// The default fonts for `text` in a variant.
pub(crate) fn font_variant_stack(text: &str, variant: FontVariant) -> Option<Arc<FontStack>> {
    variant_of(default_font_stack_for_text(text)?, variant)
}

fn variant_of(base: FontStack, variant: FontVariant) -> Option<Arc<FontStack>> {
    if variant.is_regular() {
        return Some(Arc::new(base));
    }
    let mut variants = VARIANTS.lock();
    if let Some(found) = variants
        .made
        .iter()
        .find(|made| made.base == base.cache_id && made.variant == variant)
    {
        return Some(Arc::clone(&found.stack));
    }
    let mut fonts = Vec::new();
    let chosen = |variants: &Variants, wanted: FontVariant| {
        variants
            .chosen
            .iter()
            .find(|(variant, _)| *variant == wanted)
            .map(|(_, stack)| stack.clone())
    };
    if let Some(stack) = chosen(&variants, variant) {
        fonts.push(stack.primary);
        fonts.extend(stack.fallbacks);
    } else if variant.monospaced_digits {
        // The same fonts as with their own digits.
        drop(variants);
        let stack = variant_of(base.clone(), variant.with_own_digits())?;
        variants = VARIANTS.lock();
        let faces = core::iter::once(&stack.primary).chain(&stack.fallbacks);
        return variants.keep(&base, variant, faces.map(FontFace::with_even_digits));
    } else if variant.monospaced {
        let plain = FontVariant {
            monospaced: true,
            ..FontVariant::default()
        };
        match chosen(&variants, plain) {
            Some(stack) => fonts.extend(
                core::iter::once(&stack.primary)
                    .chain(&stack.fallbacks)
                    .map(|face| face.synthesized(variant)),
            ),
            None => fonts.extend(variants.faces_for(None, variant)),
        }
    }
    for face in core::iter::once(&base.primary).chain(&base.fallbacks) {
        fonts.extend(variants.faces_for(Some(face), variant));
    }
    variants.keep(&base, variant, fonts)
}

impl Variants {
    fn keep(
        &mut self,
        base: &FontStack,
        variant: FontVariant,
        fonts: impl IntoIterator<Item = FontFace>,
    ) -> Option<Arc<FontStack>> {
        // Font slots are bytes.
        let mut fonts = fonts.into_iter().take(provided::SLOT as usize);
        let stack = Arc::new(FontStack {
            primary: fonts.next()?,
            fallbacks: fonts.collect(),
            variant,
            cache_id: next_font_stack_id(),
        });
        self.made.retain(|made| made.base == base.cache_id);
        self.made.push(Variant {
            base: base.cache_id,
            variant,
            stack: Arc::clone(&stack),
        });
        Some(stack)
    }

    /// The faces that show `face` in a variant, best first, or the monospaced
    /// face of the system.
    fn faces_for(&mut self, face: Option<&FontFace>, variant: FontVariant) -> Vec<FontFace> {
        let id = face.map_or(0, |face| face.id);
        if let Some((_, _, faces)) = self
            .faces
            .iter()
            .find(|(other, made, _)| *other == id && *made == variant)
        {
            return faces.clone();
        }
        let mut faces: Vec<FontFace> = installed(face, variant).into_iter().collect();
        if let Some(face) = face {
            // Also covers the characters that an installed bold face lacks.
            faces.push(face.synthesized(variant));
        }
        if self.faces.len() >= 64 {
            self.faces.remove(0);
        }
        self.faces.push((id, variant, faces.clone()));
        faces
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn installed(face: Option<&FontFace>, variant: FontVariant) -> Option<FontFace> {
    let source = match face {
        Some(face) => Some(face.source?),
        None => None,
    };
    let mut state = DEFAULT_FONT.lock();
    let found = state.discovery.as_mut()?.font_for_variant(
        source,
        variant.weight.value(),
        variant.italic,
    )?;
    drop(state);
    let (bold, italic) = (found.is_bold, found.is_italic);
    let mut face = discovered_font_ref(found).ok()?;
    face.synthesis = Synthesis {
        embolden: variant.weight.is_bold() && !bold,
        slant: variant.italic && !italic,
    };
    Some(face)
}

#[cfg(target_arch = "wasm32")]
fn installed(_face: Option<&FontFace>, _variant: FontVariant) -> Option<FontFace> {
    None
}

impl FontFace {
    /// The same face, with outlines changed to look like the variant.
    fn synthesized(&self, variant: FontVariant) -> Self {
        Self {
            synthesis: Synthesis {
                embolden: variant.weight.is_bold(),
                slant: variant.italic,
            },
            ..self.clone()
        }
    }

    /// The same face with digits of equal width. It counts as another one for
    /// all that is kept about shaped text.
    fn with_even_digits(&self) -> Self {
        Self {
            id: self.even_id,
            facts: Arc::clone(&self.even_facts),
            has_even_digits: true,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> FontStack {
        FontStack::new(include_bytes!("../testing/fonts/metrics-primary.ttf")).unwrap()
    }

    fn synthesized(weight: FontWeight, italic: bool) -> FontStack {
        let variant = FontVariant {
            weight,
            italic,
            ..FontVariant::default()
        };
        FontStack {
            primary: font().primary.synthesized(variant),
            fallbacks: Vec::new(),
            variant,
            cache_id: next_font_stack_id(),
        }
    }

    fn ink(glyph: &RasterizedGlyph) -> usize {
        glyph.mask.iter().map(|&value| value as usize).sum()
    }

    const DIGIT_FONTS: [&[u8]; 2] = [
        include_bytes!("../testing/fonts/digits.ttf"),
        include_bytes!("../testing/fonts/digits-tabular.ttf"),
    ];

    /// The same face with its own digits and with those of equal width.
    fn digit_stacks(bytes: &'static [u8]) -> [FontStack; 2] {
        let own = FontStack::new(bytes).unwrap();
        let even = FontStack {
            primary: own.primary.with_even_digits(),
            fallbacks: Vec::new(),
            variant: FontVariant::new().monospaced_digits(),
            cache_id: next_font_stack_id(),
        };
        [own, even]
    }

    #[test]
    fn digits_get_equal_room_with_and_without_a_table_for_it() {
        for bytes in DIGIT_FONTS {
            let [own, even] = digit_stacks(bytes);
            let prefix = |text: &str, stack: &FontStack| {
                TextMeasure::with_font_stack(20.0, stack).prefix_widths(text)
            };
            let expected = prefix("P00:00 0.0A0", &even);
            for digit in '0'..='9' {
                let text = "P00:00 0.0A0".replace('0', digit.encode_utf8(&mut [0; 4]));
                let found = prefix(&text, &even);
                for (a, b) in found.iter().zip(&expected) {
                    assert!((a - b).abs() < 0.01, "{text}: {found:?} {expected:?}");
                }
                let measure = TextMeasure::with_font_stack(20.0, &even);
                assert!((measure.advance(digit) - measure.advance('0')).abs() < 0.01);
            }
            let width = |text, stack| *prefix(text, stack).last().unwrap();
            assert!(width("11:11", &own) < width("00:00", &own), "as before");
            assert!((width("AMP:", &own) - width("AMP:", &even)).abs() < 0.01);
        }
    }

    #[test]
    fn what_is_kept_of_the_two_kinds_of_digits_is_apart() {
        for bytes in DIGIT_FONTS {
            let [own, even] = digit_stacks(bytes);
            let width = |stack| measure_text_sized_with_font_stack("1111 11", 20.0, stack).0;
            let first = width(&own);
            let second = width(&even);
            assert!(second > first);
            // The face was used in between, and so was the plan for the script.
            assert_eq!(width(&own), first);
            assert_eq!(width(&even), second);
            let [_, again] = digit_stacks(bytes);
            assert_eq!(width(&again), second);
            assert_ne!(own.primary.id, even.primary.id);
            let ids = |stack| -> Vec<u16> {
                (rasterize_text_with_font_stack("1", 20.0, 1000, stack).iter())
                    .map(|glyph| glyph.key.glyph_id)
                    .collect()
            };
            let has_table = bytes.len() == DIGIT_FONTS[1].len();
            assert_eq!(ids(&own) != ids(&even), has_table, "its own glyphs if any");
        }
    }

    #[test]
    fn digits_are_a_variant_beside_weight_and_slant() {
        let digits = FontVariant::new().monospaced_digits();
        for variant in [digits, digits.weight(FontWeight::Bold), digits.italic()] {
            let Some(even) = font_variant_stack("0", variant) else {
                return;
            };
            let own = font_variant_stack("0", variant.with_own_digits()).unwrap();
            assert_ne!(own.cache_id(), even.cache_id());
            assert_eq!(even.fallbacks.len(), own.fallbacks.len());
            let width = |digit: char| {
                let text = String::from_iter([digit; 8]);
                measure_text_sized_with_font_stack(&text, 17.0, &even).0
            };
            assert!(('1'..='9').all(|digit| width(digit) == width('0')));
        }
    }

    #[test]
    fn synthetic_bold_is_heavier_and_wider_by_the_same_amount_at_any_scale() {
        let bold = synthesized(FontWeight::Bold, false);
        let regular = font();
        for scale in [1000, 1500, 2000] {
            let a = rasterize_text_with_font_stack("AV", 28.0, scale, &regular);
            let b = rasterize_text_with_font_stack("AV", 28.0, scale, &bold);
            assert!(ink(&b[0]) > ink(&a[0]), "{} {}", ink(&a[0]), ink(&b[0]));
            assert_eq!(b[0].height, a[0].height);
            assert_eq!((b[0].x, b[0].y), (a[0].x, a[0].y));
        }
        // One pixel for each letter.
        let width = |stack| measure_text_sized_with_font_stack("AVAV", 28.0, stack).0;
        assert_eq!(width(&bold), width(&regular) + 4);
    }

    #[test]
    fn synthetic_italic_slants_without_changing_the_advance() {
        let italic = synthesized(FontWeight::Regular, true);
        let regular = font();
        let a = rasterize_text_with_font_stack("A", 40.0, 1000, &regular);
        let b = rasterize_text_with_font_stack("A", 40.0, 1000, &italic);
        assert!(b[0].width > a[0].width);
        assert_eq!(b[0].height, a[0].height);
        assert_eq!(
            measure_text_sized_with_font_stack("AVA", 40.0, &italic),
            measure_text_sized_with_font_stack("AVA", 40.0, &regular),
        );
    }

    #[test]
    fn spreading_ink_keeps_every_row_inside_its_mask() {
        let bold = Synthesis {
            embolden: true,
            slant: false,
        };
        // 1.5 pixels: a whole one, then half of the next.
        let (mask, width) = bold.embolden(alloc::vec![200, 0, 0, 200], 2, 42.0);
        assert_eq!(width, 4);
        assert_eq!(mask, [200, 200, 100, 0, 0, 200, 200, 100]);
        let untouched = Synthesis::default().embolden(alloc::vec![1, 2], 2, 42.0);
        assert_eq!(untouched, (alloc::vec![1, 2], 2));
    }

    #[test]
    fn a_variant_is_made_once_and_differs_from_the_regular_font() {
        let bold = FontVariant {
            weight: FontWeight::Bold,
            ..FontVariant::default()
        };
        let Some(first) = font_variant_stack("Variant", bold) else {
            return;
        };
        // Another test may load a fallback font in between.
        let same = (0..5).any(|_| {
            Arc::ptr_eq(
                &font_variant_stack("Variant", bold).unwrap(),
                &font_variant_stack("Variant", bold).unwrap(),
            )
        });
        assert!(same);
        assert_ne!(first.cache_id(), default_font_stack().unwrap().cache_id());
    }
}
