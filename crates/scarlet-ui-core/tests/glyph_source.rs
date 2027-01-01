//! Characters that no font has are drawn by the platform. This is a program of
//! its own because the source is there for the whole process.
use scarlet_ui_core::graphics::{self, FontStack, FontVariant, GlyphCoverage, GlyphSource};
use scarlet_ui_core::backend::rasterize_text_with_font_stack;

/// Squares that are as wide as their text has characters.
fn advance(text: &str, _: FontVariant) -> Option<f32> {
    (!text.contains('Ω')).then(|| text.chars().count() as f32)
}

fn rasterize(text: &str, _: FontVariant, em: f32, phase: f32) -> Option<GlyphCoverage> {
    if text == "\u{3000}" {
        return None;
    }
    assert!((0.0..1.0).contains(&phase));
    let (width, height) = (text.chars().count() as u32 * em as u32, em as u32);
    let mut glyph = GlyphCoverage::default();
    glyph.left = 1;
    glyph.top = -(em as i32);
    (glyph.width, glyph.height) = (width, height);
    glyph.mask = vec![255; (width * height) as usize];
    Some(glyph)
}

#[test]
fn a_glyph_source_draws_what_the_fonts_do_not_have() {
    let stack = FontStack::new(include_bytes!("../src/testing/fonts/metrics-primary.ttf")).unwrap();
    let width = |text| graphics::measure_text_sized_with_font_stack(text, 20.0, &stack).0;
    let missing = width("Ω");
    let letters = width("AA");
    graphics::set_glyph_source(GlyphSource::new(advance, rasterize));
    assert!(graphics::has_glyph_source());
    // A new stack, as a program sets the source before it measures anything.
    let stack = FontStack::new(include_bytes!("../src/testing/fonts/metrics-primary.ttf")).unwrap();
    let width = |text| graphics::measure_text_sized_with_font_stack(text, 20.0, &stack).0;

    assert_eq!(width("AA"), letters, "the font draws its own letters");
    assert_eq!(width("漢字"), 40);
    assert_eq!(width("A漢A"), letters + 20);
    // The wide form and the wide space keep their width too.
    assert_eq!(width("！\u{3000}"), 40);
    assert_eq!(width("Ω"), missing, "what nobody has is still a box");

    let glyphs = rasterize_text_with_font_stack("A漢字\u{3000}漢", 20.0, 2000, &stack);
    assert_eq!(glyphs.len(), 4, "the space has no ink");
    let (first, second, again) = (&glyphs[1], &glyphs[2], &glyphs[3]);
    assert_eq!((first.width, first.height), (40, 40));
    assert_eq!(first.key.glyph_id, again.key.glyph_id);
    assert_ne!(first.key.glyph_id, second.key.glyph_id);
    assert_eq!(second.x - first.x, 40);
    assert_eq!(again.x - second.x, 80);
    // It stands on the baseline of the font.
    let ascent = graphics::font_metrics_sized_with_font_stack(40.0, &stack).ascent;
    assert_eq!(first.y + 40, ascent.round() as i32);
}
