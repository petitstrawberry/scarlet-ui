//! Text that changes in place: digits of equal width, and room for the widest
//! text that can come.
//!
//! Text without a digit is measured and drawn as everywhere else.

use crate::color::Color;
use crate::geometry::Point;
use crate::graphics::{FontVariant, TextMeasure, text_font_revision};
use crate::renderer::PaintContext;
use crate::views::text_fit::{Truncation, shorten};
use alloc::string::String;
use alloc::sync::Arc;

const NUMBERS: FontVariant = FontVariant::new().monospaced_digits();

fn measure(text: &str, size: f32) -> TextMeasure {
    let has_digits = text.bytes().any(|byte| byte.is_ascii_digit());
    let variant = if has_digits {
        NUMBERS
    } else {
        FontVariant::new()
    };
    TextMeasure::variant(text, size, variant)
}

pub(crate) fn width(text: &str, size: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    measure(text, size).size(text).0 as f32
}

/// The text as far as it fits.
pub(crate) fn fitting(text: &str, size: f32, room: f32) -> String {
    shorten(text, &measure(text, size), room, Truncation::Tail)
}

pub(crate) fn draw(ctx: &mut PaintContext, at: Point, text: &str, color: Color, size: f32) {
    if text.is_empty() {
        return;
    }
    match measure(text, size).variant_stack() {
        Some(stack) => ctx.draw_text_with_font_stack(at, text, color, size, Arc::clone(stack)),
        None => ctx.draw_text(at, text, color, size),
    }
}

/// The room that the texts of something need, kept until the font changes.
#[derive(Default)]
pub(crate) struct Room(Option<(usize, f32, FontVariant, f32)>);

impl Room {
    /// `find` measures what can come and returns the widest. It is only called
    /// if the room is not known.
    pub(crate) fn of(
        &mut self,
        size: f32,
        variant: FontVariant,
        find: impl FnOnce(&dyn Fn(&str) -> f32) -> f32,
    ) -> f32 {
        let revision = text_font_revision();
        if let Some((made_for, old_size, old_variant, room)) = self.0
            && (made_for, old_size, old_variant) == (revision, size, variant)
        {
            return room;
        }
        let room = find(&|text| match text {
            "" => 0.0,
            _ => TextMeasure::variant(text, size, variant).width_once(text),
        });
        // A text can have made another font necessary.
        self.0 = Some((text_font_revision(), size, variant, room));
        room
    }

    /// The same for the text of a control.
    pub(super) fn in_control(&mut self, find: impl FnOnce(&dyn Fn(&str) -> f32) -> f32) -> f32 {
        self.of(crate::views::style::CONTROL_FONT_SIZE, NUMBERS, find)
    }
}

/// The item whose text is the widest, and that width.
pub(super) fn widest<T: Copy>(
    items: impl IntoIterator<Item = T>,
    text: impl Fn(T) -> String,
    width: &dyn Fn(&str) -> f32,
) -> Option<(T, f32)> {
    let mut widest = None;
    for item in items {
        let width = width(&text(item));
        if widest.is_none_or(|(_, most)| width > most) {
            widest = Some((item, width));
        }
    }
    widest
}
