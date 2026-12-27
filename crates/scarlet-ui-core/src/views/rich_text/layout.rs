//! Breaking pieces of different looks into lines on common baselines.

use super::{RichText, TextAlignment, links};
use crate::geometry::{Rect, Size};
use crate::graphics::{self, FontMetrics, FontStack, TextMeasure};
use crate::views::text_fit::{ELLIPSIS, wrap};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The part of a piece that is on one line.
pub(super) struct Fragment {
    pub span: usize,
    pub text: String,
    /// `None` for regular text, which follows the default font.
    pub font_stack: Option<Arc<FontStack>>,
    pub font_size: f32,
    pub ascent: f32,
    /// Around the letters, from the baseline up and in total.
    pub rise: f32,
    pub height: f32,
    pub x: f32,
    pub width: f32,
}

pub(super) struct Line {
    pub fragments: Vec<Fragment>,
    pub left: f32,
    pub top: f32,
    /// Below `top`.
    pub baseline: f32,
    width: f32,
}

#[derive(Default)]
pub(super) struct Layout {
    lines: Vec<Line>,
    size: Size,
    largest_italic: f32,
    /// The width and the font revision this was made for.
    made_for: Option<(u32, usize)>,
}

struct Piece {
    range: Range<usize>,
    measure: TextMeasure,
    ascent: f32,
    /// The regular font at the same size: another font for a few words must
    /// not move the lines apart.
    room: FontMetrics,
}

/// The text between two line breaks.
struct Paragraph {
    start: usize,
    text: String,
    /// The distance from the start to each byte.
    widths: Vec<f32>,
}

impl Layout {
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The font size of the largest slanted letters, or zero.
    pub fn largest_italic(&self) -> f32 {
        self.largest_italic
    }

    pub fn fit(&mut self, text: &RichText, max_width: f32) -> Size {
        let key = |revision| Some((max_width.to_bits(), revision));
        if self.made_for == key(graphics::text_font_revision()) {
            return self.size;
        }
        if text.line_limit.is_some() {
            // It may need a fallback font, which changes the revision.
            TextMeasure::new(ELLIPSIS, text.font_size);
        }
        let mut start = 0;
        let mut pieces = Vec::with_capacity(text.spans.len());
        self.largest_italic = 0.0;
        for span in text.spans.iter() {
            let font_size = text.font_size_of(span);
            let variant = text.variant_of(span);
            if variant.italic {
                self.largest_italic = self.largest_italic.max(font_size);
            }
            let measure = TextMeasure::variant(&span.text, font_size, variant);
            let range = start..start + span.text.len();
            start = range.end;
            pieces.push(Piece {
                range,
                ascent: measure.metrics().ascent,
                room: graphics::font_metrics_sized(font_size),
                measure,
            });
        }
        let content = text.content();
        let paragraphs = paragraphs(&content, &pieces);

        let limit = text.line_limit.unwrap_or(usize::MAX).max(1);
        let mut ranges = Vec::new();
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if ranges.len() > limit {
                break;
            }
            for line in wrap(&paragraph.text, &paragraph.widths, max_width) {
                let end = line.start + paragraph.text[line.clone()].trim_end().len();
                ranges.push((index, line.start..end));
            }
        }
        let is_cut = ranges.len() > limit;
        ranges.truncate(limit);

        self.lines.clear();
        let mut top = 0.0;
        let mut height = 0.0;
        let last = ranges.len().saturating_sub(1);
        for (index, (paragraph, range)) in ranges.into_iter().enumerate() {
            let paragraph = &paragraphs[paragraph];
            let mut line = if is_cut && index == last {
                shortened(paragraph, range.start, &pieces, max_width)
            } else {
                line(paragraph, range.clone(), &pieces)
            };
            let start = paragraph.start + range.start;
            let mut room = FontMetrics {
                ascent: 0.0,
                descent: 0.0,
                leading: 0.0,
            };
            let first = line.fragments.first().map_or(start, |fragment| {
                pieces[fragment.span].range.start.max(start)
            });
            let on_line = line.fragments.iter().map(|fragment| fragment.span);
            // An empty line is as high as the text that would be there.
            let empty = pieces
                .iter()
                .position(|piece| first < piece.range.end)
                .or(pieces.len().checked_sub(1))
                .filter(|_| line.fragments.is_empty());
            for span in on_line.chain(empty) {
                let other = pieces[span].room;
                room.ascent = room.ascent.max(other.ascent);
                room.descent = room.descent.max(other.descent);
                room.leading = room.leading.max(other.leading);
            }
            line.top = top;
            line.baseline = room.ascent;
            height = top + libm::ceilf(room.height());
            top += libm::ceilf(room.height() + room.leading).max(1.0);
            self.lines.push(line);
        }
        let widest = self.lines.iter().map(|line| line.width).fold(0.0, f32::max);
        let width = TextMeasure::rounded_width(widest).min(max_width);
        for line in &mut self.lines {
            line.left = match text.alignment {
                TextAlignment::Leading => 0.0,
                TextAlignment::Center => (width - line.width) * 0.5,
                TextAlignment::Trailing => width - line.width,
            }
            .max(0.0);
        }
        self.size = Size::new(width, height);
        self.made_for = key(graphics::text_font_revision());
        self.size
    }

    /// The area of each link on each line.
    pub fn link_areas(&self, text: &RichText) -> Vec<Vec<Rect>> {
        let links = links(&text.spans);
        let mut areas: Vec<Vec<Rect>> = links.iter().map(|_| Vec::new()).collect();
        for line in &self.lines {
            let mut seen = None;
            for fragment in &line.fragments {
                let link = links.partition_point(|(_, spans)| spans.end <= fragment.span);
                if !links
                    .get(link)
                    .is_some_and(|(_, spans)| spans.contains(&fragment.span))
                {
                    continue;
                }
                let area = Rect::from_xywh(
                    line.left + fragment.x,
                    line.top + line.baseline - fragment.rise,
                    fragment.width,
                    fragment.height,
                );
                let continues = seen.replace(link) == Some(link);
                match areas[link].last_mut() {
                    Some(last) if continues => *last = around(*last, area),
                    _ => areas[link].push(area),
                }
            }
        }
        areas
    }
}

/// The smallest rectangle around two.
pub(super) fn around(a: Rect, b: Rect) -> Rect {
    let left = a.origin.x.min(b.origin.x);
    let top = a.origin.y.min(b.origin.y);
    let right = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
    let bottom = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
    Rect::from_xywh(left, top, right - left, bottom - top)
}

fn paragraphs(content: &str, pieces: &[Piece]) -> Vec<Paragraph> {
    let mut start = 0;
    let mut first = 0;
    content
        .split('\n')
        .map(|text| {
            let end = start + text.len();
            let mut widths = alloc::vec![0.0; text.len() + 1];
            let mut x = 0.0;
            while first < pieces.len() && pieces[first].range.end <= start {
                first += 1;
            }
            for piece in pieces[first..]
                .iter()
                .take_while(|piece| piece.range.start < end)
            {
                let from = piece.range.start.max(start);
                let to = piece.range.end.min(end);
                if from >= to {
                    continue;
                }
                let part = piece.measure.prefix_widths(&content[from..to]);
                for (width, distance) in widths[from - start..=to - start].iter_mut().zip(&part) {
                    *width = x + distance;
                }
                x = widths[to - start];
            }
            let paragraph = Paragraph {
                start,
                text: text.into(),
                widths,
            };
            start = end + 1;
            paragraph
        })
        .collect()
}

/// The line that shows `range` of a paragraph.
fn line(paragraph: &Paragraph, range: Range<usize>, pieces: &[Piece]) -> Line {
    let origin = paragraph.widths[range.start];
    let start = paragraph.start + range.start;
    let end = paragraph.start + range.end;
    let first = pieces.partition_point(|piece| piece.range.end <= start);
    let fragments = pieces[first..]
        .iter()
        .enumerate()
        .take_while(|(_, piece)| piece.range.start < end)
        .filter_map(|(index, piece)| {
            let from = piece.range.start.max(start) - paragraph.start;
            let to = piece.range.end.min(end) - paragraph.start;
            (from < to).then(|| Fragment {
                x: paragraph.widths[from] - origin,
                width: paragraph.widths[to] - paragraph.widths[from],
                ..piece.fragment(first + index, &paragraph.text[from..to])
            })
        })
        .collect();
    Line {
        fragments,
        left: 0.0,
        top: 0.0,
        baseline: 0.0,
        width: paragraph.widths[range.end] - origin,
    }
}

/// The line from `start` on with an ellipsis for what does not fit, or for
/// the paragraphs that follow.
fn shortened(paragraph: &Paragraph, start: usize, pieces: &[Piece], max_width: f32) -> Line {
    let rest = &paragraph.text[start..];
    let origin = paragraph.widths[start];
    let mut end = start;
    let mut ellipsis = None;
    let bounds = rest
        .grapheme_indices(true)
        .map(|(at, grapheme)| start + at + grapheme.len());
    for bound in core::iter::once(start).chain(bounds) {
        let text_end = start + paragraph.text[start..bound].trim_end().len();
        let used = paragraph.widths[text_end] - origin;
        if used > max_width {
            break;
        }
        // It looks like the letter before it.
        let at = paragraph.start + text_end.max(start + 1) - 1;
        let span = pieces
            .partition_point(|piece| piece.range.end <= at)
            .min(pieces.len() - 1);
        let width = match &ellipsis {
            Some((other, width, _)) if *other == span => *width,
            _ => *pieces[span]
                .measure
                .prefix_widths(ELLIPSIS)
                .last()
                .unwrap_or(&0.0),
        };
        if TextMeasure::rounded_width(used + width) <= max_width {
            end = text_end;
            ellipsis = Some((span, width, used));
        }
    }
    let mut line = line(paragraph, start..end, pieces);
    if let Some((span, width, x)) = ellipsis {
        line.width = x + width;
        line.fragments.push(Fragment {
            x,
            width,
            ..pieces[span].fragment(span, ELLIPSIS)
        });
    }
    line
}

impl Piece {
    fn fragment(&self, span: usize, text: &str) -> Fragment {
        Fragment {
            span,
            text: text.into(),
            font_stack: self.measure.variant_stack().cloned(),
            font_size: self.measure.font_size(),
            ascent: self.ascent,
            rise: self.room.ascent,
            height: libm::ceilf(self.room.height()),
            x: 0.0,
            width: 0.0,
        }
    }
}
