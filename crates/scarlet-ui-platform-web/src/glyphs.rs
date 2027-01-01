//! Characters that the application's fonts do not have, drawn with the fonts of
//! the browser. A page cannot read those, but a canvas can draw with them, so
//! text in any language shows without downloading a font for it.
use js_sys::{Object, Reflect};
use scarlet_ui_core::graphics::{FontVariant, GlyphCoverage, GlyphSource};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Font size for measuring. Browsers round what they measure at small sizes.
const MEASURED: f32 = 100.0;
/// No glyph is larger, in physical pixels.
const LARGEST: f64 = 2048.0;

struct Pen {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    language: Option<String>,
}

std::thread_local! {
    static PEN: Option<Pen> = Pen::new();
}

/// Use the fonts of the browser, unless the application has a source of its own.
pub(crate) fn install() {
    if !scarlet_ui_core::graphics::has_glyph_source() {
        scarlet_ui_core::graphics::set_glyph_source(GlyphSource::new(advance, rasterize));
    }
}

/// Chinese and Japanese share characters that they draw differently. The page
/// says which it is, or else the reader does.
fn language(document: &web_sys::Document) -> Option<String> {
    let decides = |language: &String| {
        let language = language.to_ascii_lowercase();
        ["ja", "zh", "ko"]
            .iter()
            .any(|start| language.starts_with(start))
    };
    let page = document
        .document_element()
        .and_then(|root| root.get_attribute("lang"));
    page.filter(decides).or_else(|| {
        let readers = web_sys::window()?.navigator().languages();
        readers
            .iter()
            .filter_map(|language| language.as_string())
            .find(decides)
    })
}

impl Pen {
    fn new() -> Option<Self> {
        let document = web_sys::window()?.document()?;
        let canvas: HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
        // The pixels are read back at once, which a canvas of the GPU is slow at.
        let options = Object::new();
        Reflect::set(&options, &"willReadFrequently".into(), &JsValue::TRUE).ok()?;
        let context = canvas
            .get_context_with_context_options("2d", &options)
            .ok()??;
        let language = language(&document);
        if let Some(language) = &language {
            let _ = canvas.set_attribute("lang", language);
        }
        Some(Self {
            canvas,
            context: context.dyn_into().ok()?,
            language,
        })
    }

    /// Choose the font. Resizing the canvas undoes this.
    fn set_font(&self, variant: FontVariant, em: f32) {
        let style = if variant.italic { "italic " } else { "" };
        let families = if variant.monospaced {
            "ui-monospace, monospace"
        } else {
            "system-ui, sans-serif"
        };
        let weight = variant.weight.value();
        self.context
            .set_font(&format!("{style}{weight} {em}px {families}"));
        if let Some(language) = &self.language {
            // Only newer browsers have this, and older ones use the attribute.
            let _ = Reflect::set(&self.context, &"lang".into(), &language.into());
        }
    }

    fn rasterize(
        &self,
        text: &str,
        variant: FontVariant,
        em: f32,
        phase: f32,
    ) -> Option<GlyphCoverage> {
        self.set_font(variant, em);
        let ink = self.context.measure_text(text).ok()?;
        // Room for smooth edges.
        let left = (phase as f64 - ink.actual_bounding_box_left()).floor() - 1.0;
        let right = (phase as f64 + ink.actual_bounding_box_right()).ceil() + 1.0;
        let top = -ink.actual_bounding_box_ascent().ceil() - 1.0;
        let bottom = ink.actual_bounding_box_descent().ceil() + 1.0;
        let (width, height) = (right - left, bottom - top);
        // Not a number is no size either.
        if !(width > 2.0 && height > 2.0 && width <= LARGEST && height <= LARGEST) {
            return None;
        }
        if self.canvas.width() < width as u32 || self.canvas.height() < height as u32 {
            self.canvas.set_width(self.canvas.width().max(width as u32));
            self.canvas
                .set_height(self.canvas.height().max(height as u32));
            self.set_font(variant, em);
        }
        self.context.clear_rect(0.0, 0.0, width, height);
        self.context.set_fill_style_str("#fff");
        self.context
            .fill_text(text, phase as f64 - left, -top)
            .ok()?;
        let pixels = self
            .context
            .get_image_data(0.0, 0.0, width, height)
            .ok()?
            .data();
        let (pixels, _) = pixels.as_chunks::<4>();
        let mut glyph = GlyphCoverage::default();
        (glyph.left, glyph.top) = (left as i32, top as i32);
        (glyph.width, glyph.height) = (width as u32, height as u32);
        glyph.mask = pixels.iter().map(coverage).collect();
        trimmed(glyph)
    }
}

/// How much of the text color a pixel gets. Emoji have colors of their own, and
/// would be one blot if only their shape counted.
fn coverage(&[red, green, blue, alpha]: &[u8; 4]) -> u8 {
    let light = (red as u32 * 54 + green as u32 * 183 + blue as u32 * 19) >> 8;
    if alpha == 0 || red == green && green == blue && light >= 250 {
        return alpha;
    }
    (alpha as u32 * (255 - light * 3 / 4) / 255) as u8
}

/// Without the empty rows and columns around the ink, as all of it is uploaded.
fn trimmed(glyph: GlyphCoverage) -> Option<GlyphCoverage> {
    let width = glyph.width as usize;
    let rows = || glyph.mask.chunks_exact(width);
    let has_ink = |row: &[u8]| row.iter().any(|value| *value != 0);
    let top = rows().position(has_ink)?;
    let bottom = rows().rposition(has_ink)? + 1;
    let inked = |x: &usize| rows().any(|row| row[*x] != 0);
    let left = (0..width).find(inked)?;
    let right = (0..width).rev().find(inked)? + 1;
    let mask = rows().take(bottom).skip(top);
    let mut inked = GlyphCoverage::default();
    inked.left = glyph.left + left as i32;
    inked.top = glyph.top + top as i32;
    (inked.width, inked.height) = ((right - left) as u32, (bottom - top) as u32);
    inked.mask = mask.flat_map(|row| &row[left..right]).copied().collect();
    Some(inked)
}

fn advance(text: &str, variant: FontVariant) -> Option<f32> {
    PEN.with(|pen| {
        let pen = pen.as_ref()?;
        pen.set_font(variant, MEASURED);
        let width = pen.context.measure_text(text).ok()?.width() as f32;
        (width.is_finite() && width >= 0.0).then_some(width / MEASURED)
    })
}

fn rasterize(text: &str, variant: FontVariant, em: f32, phase: f32) -> Option<GlyphCoverage> {
    PEN.with(|pen| pen.as_ref()?.rasterize(text, variant, em, phase))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_bindgen_test::*;

    #[wasm_bindgen_test]
    fn the_browser_draws_characters_that_no_bundled_font_has() {
        let regular = FontVariant::default();
        let wide = advance("漢", regular).unwrap();
        assert!((0.8..1.2).contains(&wide), "{wide}");
        let ink = |text, em| rasterize(text, regular, em, 0.0);
        let small = ink("漢", 20.0).unwrap();
        assert_eq!(small.mask.len(), (small.width * small.height) as usize);
        // It stands about on the baseline, and is as large as the font size.
        assert!((12..=24).contains(&small.height), "{small:?}");
        assert!(
            small.top < -10 && small.top + small.height as i32 >= -3,
            "{small:?}"
        );
        // A larger one is drawn anew, on a larger canvas.
        let large = ink("漢", 200.0).unwrap();
        assert!(large.height > 8 * small.height);
        assert_eq!(ink("漢", 20.0).unwrap(), small);
        assert_ne!(ink("字", 20.0).unwrap().mask, small.mask);
        assert_eq!(ink("\u{3000}", 20.0), None);
    }

    #[wasm_bindgen_test]
    fn colored_glyphs_keep_their_inside() {
        assert_eq!(coverage(&[255, 255, 255, 90]), 90);
        assert_eq!(coverage(&[0, 0, 0, 0]), 0);
        assert!(coverage(&[255, 220, 90, 255]) < coverage(&[60, 40, 20, 255]));
        assert!(coverage(&[255, 255, 200, 255]) > 0);
    }
}
