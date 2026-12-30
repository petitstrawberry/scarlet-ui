//! Font data that is used where it is.
//!
//! An installed font is mapped into memory by the font library, not read. A
//! face keeps that map instead of a copy of it, so only the parts of a font
//! that are used take up memory, and the system can take them back.
//!
//! The map is of the file, not of what it held at one time:
//!
//! - A font that is removed, or replaced by a new file of the same name as
//!   installers do, goes on being drawn as it was: the map holds the old file.
//! - A font whose file is written over in place is read as it is now. Glyphs
//!   can come out wrong, and a face that is shaped for the first time after
//!   that can panic. If the file got shorter, reading beyond its new end ends
//!   the process on Unix.
//! - Windows refuses to shorten a file while it is mapped, and can refuse to
//!   remove it.

use ab_glyph::{
    CodepointIdIter, Font, FontArc, FontRef, GlyphId, GlyphSvg, InvalidFont, Outline, v2,
};
use fontique::Blob;

self_cell::self_cell! {
    /// A parsed font together with the data that it borrows from.
    struct SharedFont {
        owner: Blob<u8>,
        #[covariant]
        dependent: FontRef,
    }
}

/// A font that reads `data` in place and keeps it as long as it has clones.
pub(super) fn font_from_blob(data: Blob<u8>, index: u32) -> Result<FontArc, InvalidFont> {
    let font = SharedFont::try_new(data, |data| {
        FontRef::try_from_slice_and_index(data.as_ref(), index)
    })?;
    Ok(FontArc::new(font))
}

// Every method that `FontRef` has itself is handed on, those with a default in
// the trait too: their defaults say that there is no slant and no picture, and
// `font_data` panics.
impl Font for SharedFont {
    fn units_per_em(&self) -> Option<f32> {
        self.borrow_dependent().units_per_em()
    }
    fn ascent_unscaled(&self) -> f32 {
        self.borrow_dependent().ascent_unscaled()
    }
    fn descent_unscaled(&self) -> f32 {
        self.borrow_dependent().descent_unscaled()
    }
    fn line_gap_unscaled(&self) -> f32 {
        self.borrow_dependent().line_gap_unscaled()
    }
    fn italic_angle(&self) -> f32 {
        self.borrow_dependent().italic_angle()
    }
    fn glyph_id(&self, ch: char) -> GlyphId {
        self.borrow_dependent().glyph_id(ch)
    }
    fn h_advance_unscaled(&self, id: GlyphId) -> f32 {
        self.borrow_dependent().h_advance_unscaled(id)
    }
    fn h_side_bearing_unscaled(&self, id: GlyphId) -> f32 {
        self.borrow_dependent().h_side_bearing_unscaled(id)
    }
    fn v_advance_unscaled(&self, id: GlyphId) -> f32 {
        self.borrow_dependent().v_advance_unscaled(id)
    }
    fn v_side_bearing_unscaled(&self, id: GlyphId) -> f32 {
        self.borrow_dependent().v_side_bearing_unscaled(id)
    }
    fn kern_unscaled(&self, first: GlyphId, second: GlyphId) -> f32 {
        self.borrow_dependent().kern_unscaled(first, second)
    }
    fn outline(&self, id: GlyphId) -> Option<Outline> {
        self.borrow_dependent().outline(id)
    }
    fn glyph_count(&self) -> usize {
        self.borrow_dependent().glyph_count()
    }
    fn codepoint_ids(&self) -> CodepointIdIter<'_> {
        self.borrow_dependent().codepoint_ids()
    }
    fn glyph_raster_image2(&self, id: GlyphId, size: u16) -> Option<v2::GlyphImage<'_>> {
        self.borrow_dependent().glyph_raster_image2(id, size)
    }
    fn glyph_svg_image(&self, id: GlyphId) -> Option<GlyphSvg<'_>> {
        self.borrow_dependent().glyph_svg_image(id)
    }
    fn font_data(&self) -> &[u8] {
        self.borrow_owner().as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_same(data: &[u8], index: u32) {
        let shared = font_from_blob(data.to_vec().into(), index).unwrap();
        let plain = FontRef::try_from_slice_and_index(data, index).unwrap();
        assert_eq!(shared.font_data(), plain.font_data());
        assert_eq!(shared.units_per_em(), plain.units_per_em());
        assert_eq!(shared.pt_to_px_scale(12.), plain.pt_to_px_scale(12.));
        assert_eq!(shared.ascent_unscaled(), plain.ascent_unscaled());
        assert_eq!(shared.descent_unscaled(), plain.descent_unscaled());
        assert_eq!(shared.height_unscaled(), plain.height_unscaled());
        assert_eq!(shared.line_gap_unscaled(), plain.line_gap_unscaled());
        assert_eq!(shared.italic_angle(), plain.italic_angle());
        assert_eq!(shared.glyph_count(), plain.glyph_count());
        assert!(shared.codepoint_ids().eq(plain.codepoint_ids()));
        for (id, ch) in plain.codepoint_ids() {
            assert_eq!(shared.glyph_id(ch), plain.glyph_id(ch));
            assert_eq!(shared.h_advance_unscaled(id), plain.h_advance_unscaled(id));
            assert_eq!(
                shared.h_side_bearing_unscaled(id),
                plain.h_side_bearing_unscaled(id)
            );
            assert_eq!(shared.v_advance_unscaled(id), plain.v_advance_unscaled(id));
            assert_eq!(
                shared.v_side_bearing_unscaled(id),
                plain.v_side_bearing_unscaled(id)
            );
            for (next, _) in plain.codepoint_ids() {
                assert_eq!(
                    shared.kern_unscaled(id, next),
                    plain.kern_unscaled(id, next)
                );
            }
            assert_eq!(
                alloc::format!("{:?}", shared.outline(id)),
                alloc::format!("{:?}", plain.outline(id))
            );
        }
    }

    #[test]
    fn a_font_in_shared_data_answers_like_one_that_borrows_it() {
        assert_same(include_bytes!("../testing/fonts/metrics-primary.ttf"), 0);
        assert_same(include_bytes!("../testing/fonts/metrics-fallback.ttf"), 0);
        assert_same(include_bytes!("../testing/fonts/metrics-blank.ttf"), 0);
        assert_same(include_bytes!("../testing/fonts/shaping.ttf"), 0);
        assert_same(include_bytes!("../testing/fonts/shaping-collection.ttc"), 0);
        assert_same(include_bytes!("../testing/fonts/shaping-collection.ttc"), 1);
    }

    #[test]
    fn data_that_is_no_font_is_refused_and_released() {
        let data = Blob::from(alloc::vec![0u8; 64]);
        let kept = data.downgrade();
        assert!(font_from_blob(data, 0).is_err());
        assert!(kept.upgrade().is_none());
        // A face that the collection does not have.
        let collection = include_bytes!("../testing/fonts/shaping-collection.ttc").to_vec();
        assert!(font_from_blob(collection.into(), 9).is_err());
    }

    #[test]
    fn the_last_clone_of_a_stack_releases_the_data() {
        use super::super::{FontFace, FontStack, FontVariant, next_font_stack_id, shaping};

        let data = Blob::from(include_bytes!("../testing/fonts/shaping.ttf").to_vec());
        let address = data.as_ref().as_ptr();
        let kept = data.downgrade();
        let stack = FontStack {
            primary: FontFace::from_collection(data, 0).unwrap(),
            fallbacks: alloc::vec::Vec::new(),
            variant: FontVariant::default(),
            cache_id: next_font_stack_id(),
        };
        // Outlines and shaping read the same data where it is.
        assert_eq!(stack.primary.font_data().as_ptr(), address);
        let clone = stack.clone();
        assert!(shaping::shape_text("AVfi", 20., &clone).width > 0.);
        drop(stack);
        assert!(kept.upgrade().is_some());
        drop(clone);
        assert!(kept.upgrade().is_none());
    }
}
