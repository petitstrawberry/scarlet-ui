//! Fitting a label to a width: shortening it with an ellipsis, or wrapping it
//! onto lines up to a limit. Widths come from the same shaped advances that
//! drawing uses, so a fitted line never draws wider than its width.

use crate::graphics::TextMeasure;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// Where [`Text`](super::Text) shortens a line that does not fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Truncation {
    /// `…ong name.rs`: keeps the end.
    Head,
    /// `src/…/name.rs`: keeps both ends, for paths and identifiers.
    Middle,
    /// `A long na…`: keeps the start.
    #[default]
    Tail,
}

pub(crate) const ELLIPSIS: &str = "…";

fn width(measure: &TextMeasure, text: &str) -> f32 {
    measure.size(text).0 as f32
}

/// A text prepared for wrapping: shaped once, then broken for any width without
/// shaping it again.
pub(crate) struct Wrapping {
    pub measure: TextMeasure,
    paragraphs: Vec<(usize, Paragraph)>,
}

/// One of the lines of a text.
pub(crate) struct FittedLine {
    pub text: String,
    /// The part of the text it stands for. The part between two lines, such as
    /// a space, is not drawn.
    pub range: Range<usize>,
    pub width: f32,
}

impl Wrapping {
    pub fn new(text: &str, measure: TextMeasure) -> Self {
        let mut start = 0;
        let paragraphs = text
            .split('\n')
            .map(|paragraph| {
                let at = start;
                start += paragraph.len() + 1;
                let widths = measure.prefix_widths(paragraph);
                (at, Paragraph::new(paragraph, widths))
            })
            .collect();
        Self {
            measure,
            paragraphs,
        }
    }

    /// Lines of `text` that fit in `max_width`: wrapped at break opportunities
    /// up to `line_limit` lines (`None` for no limit), the last one shortened
    /// at its end if text remains.
    pub fn fit(&self, text: &str, max_width: f32, line_limit: Option<usize>) -> Vec<FittedLine> {
        let limit = line_limit.unwrap_or(usize::MAX).max(1);
        let mut lines = Vec::new();
        for (start, paragraph) in &self.paragraphs {
            if lines.len() > limit {
                break;
            }
            let content = &text[*start..*start + paragraph.widths.len() - 1];
            for range in paragraph.wrap(content, max_width) {
                let line = &content[range.clone()];
                let width = if is_plain_cut(content, &range) {
                    paragraph.widths[range.end] - paragraph.widths[range.start]
                } else {
                    // The letters at the cut may take other shapes.
                    width(&self.measure, line)
                };
                lines.push(FittedLine {
                    text: line.into(),
                    range: start + range.start..start + range.end,
                    width: TextMeasure::rounded_width(width),
                });
            }
        }
        if lines.len() > limit {
            let start = lines[limit - 1].range.start;
            lines.truncate(limit - 1);
            let rest = text[start..].replace('\n', " ");
            let line = shorten(&rest, &self.measure, max_width, Truncation::Tail);
            lines.push(FittedLine {
                width: width(&self.measure, &line),
                text: line,
                range: start..text.len(),
            });
        }
        lines
    }
}

/// Whether the text around `range` cannot change how it is shaped: there are
/// spaces, or letters that stand alone as in Chinese and Japanese.
fn is_plain_cut(text: &str, range: &Range<usize>) -> bool {
    let stands_alone =
        |c: char| c.is_whitespace() || matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{20000}'..);
    let is_plain = |at: usize| {
        let (before, after) = text.split_at(at);
        before.chars().next_back().is_none_or(stands_alone)
            || after.chars().next().is_none_or(stands_alone)
    };
    is_plain(range.start) && is_plain(range.end)
}

/// Where a text without line breaks may be broken, and its shaped widths.
pub(crate) struct Paragraph {
    /// The distance from the start to each byte.
    pub widths: Vec<f32>,
    /// Up to each opportunity: its byte, and the one after the last letter
    /// before it. Spaces may hang past the edge, as they are not drawn.
    breaks: Vec<(usize, usize)>,
}

impl Paragraph {
    pub fn new(text: &str, widths: Vec<f32>) -> Self {
        let mut breaks: Vec<(usize, usize)> = Vec::new();
        let mut cursor = GraphemeCursor::new(0, text.len(), true);
        let is_ascii = text.is_ascii();
        for (byte, _) in unicode_linebreak::linebreaks(text) {
            if !is_ascii {
                cursor.set_cursor(byte);
                if !cursor.is_boundary(text, 0).unwrap_or(true) {
                    continue;
                }
            }
            let (start, letters) = breaks.last().copied().unwrap_or_default();
            let word = text[start..byte].trim_end();
            let letters = if word.is_empty() {
                letters
            } else {
                start + word.len()
            };
            breaks.push((byte, letters));
        }
        Self { widths, breaks }
    }

    /// Ranges of `text`, which this was made for, that fit `max_width` each,
    /// without the spaces after them. They end where Unicode allows, and
    /// inside a word only when the word alone is wider.
    pub fn wrap(&self, text: &str, max_width: f32) -> Vec<Range<usize>> {
        if text.is_empty() {
            return alloc::vec![0..0];
        }
        let fits = |start: usize, end: usize| {
            let end = end.max(start);
            TextMeasure::rounded_width(self.widths[end] - self.widths[start]) <= max_width
        };
        let mut lines = Vec::new();
        let mut start = 0;
        let mut next = 0;
        while start < text.len() {
            // Spaces where a line was broken do not start the next one.
            if start > 0 {
                start = text.len() - text[start..].trim_start().len();
                if start == text.len() {
                    break;
                }
                while self
                    .breaks
                    .get(next)
                    .is_some_and(|(byte, _)| *byte <= start)
                {
                    next += 1;
                }
            }
            let first = next;
            while self
                .breaks
                .get(next)
                .is_some_and(|(_, letters)| fits(start, *letters))
            {
                next += 1;
            }
            let (end, letters) = if next > first {
                self.breaks[next - 1]
            } else {
                let mut end = start;
                for (at, grapheme) in text[start..].grapheme_indices(true) {
                    let after = start + at + grapheme.len();
                    // Spaces may hang here as well.
                    if at > 0 && !grapheme.trim().is_empty() && !fits(start, after) {
                        break;
                    }
                    end = after;
                }
                (end, start + text[start..end].trim_end().len())
            };
            lines.push(start..letters.max(start));
            start = end;
        }
        lines
    }
}

/// `text` shortened with an ellipsis so it fits `max_width`, or unchanged if
/// it already does. Empty when not even the ellipsis fits.
pub(crate) fn shorten(
    text: &str,
    measure: &TextMeasure,
    max_width: f32,
    truncation: Truncation,
) -> String {
    if width(measure, text) <= max_width {
        return text.into();
    }
    let ellipsis = width(measure, ELLIPSIS);
    if ellipsis > max_width {
        return String::new();
    }
    let budget = max_width - ellipsis;
    let widths = measure.prefix_widths(text);
    let span = |range: Range<usize>| widths[range.end] - widths[range.start];
    let bounds: Vec<usize> = text
        .grapheme_indices(true)
        .map(|(start, _)| start)
        .chain(core::iter::once(text.len()))
        .collect();
    // The longest start that fits, the longest end that fits.
    let head = |budget: f32| {
        bounds
            .iter()
            .rev()
            .copied()
            .find(|end| TextMeasure::rounded_width(span(0..*end)) <= budget)
            .unwrap_or(0)
    };
    let tail = |budget: f32| {
        bounds
            .iter()
            .copied()
            .find(|start| TextMeasure::rounded_width(span(*start..text.len())) <= budget)
            .unwrap_or(text.len())
    };
    let compose = |end: usize, start: usize| {
        let mut out = String::new();
        out.push_str(text[..end].trim_end());
        out.push_str(ELLIPSIS);
        out.push_str(text[start..].trim_start());
        out
    };
    let (mut end, mut start) = match truncation {
        Truncation::Tail => (head(budget), text.len()),
        Truncation::Head => (0, tail(budget)),
        Truncation::Middle => {
            let end = head(budget / 2.0);
            let start = tail(budget - span(0..end));
            // Give what the end left over back to the start.
            let end = head(budget - span(start..text.len())).max(end);
            (end, start.max(end))
        }
    };
    // Shaping across the cut can differ slightly from the prefix sums; drop
    // one more grapheme until the drawn width fits.
    loop {
        let candidate = compose(end, start);
        if width(measure, &candidate) <= max_width || (end == 0 && start == text.len()) {
            return candidate;
        }
        let drop_end = match truncation {
            Truncation::Tail => true,
            Truncation::Head => false,
            Truncation::Middle => span(0..end) >= span(start..text.len()),
        };
        if drop_end && end > 0 {
            end = bounds[bounds.partition_point(|b| *b < end) - 1];
        } else if start < text.len() {
            start = bounds[bounds.partition_point(|b| *b <= start)];
        } else {
            end = bounds[bounds.partition_point(|b| *b < end) - 1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tries every letter: slow, and easy to get right.
    fn wrap_by_letter(paragraph: &str, widths: &[f32], max_width: f32) -> Vec<Range<usize>> {
        if paragraph.is_empty() {
            return alloc::vec![0..0];
        }
        let mut opportunities = unicode_linebreak::linebreaks(paragraph).peekable();
        let graphemes: Vec<(usize, usize, bool)> = paragraph
            .grapheme_indices(true)
            .map(|(start, grapheme)| {
                let end = start + grapheme.len();
                while opportunities.peek().is_some_and(|(byte, _)| *byte < end) {
                    opportunities.next();
                }
                let may_break = opportunities.peek().is_some_and(|(byte, _)| *byte == end);
                (start, end, may_break)
            })
            .collect();
        let mut lines = Vec::new();
        let mut first = 0;
        while first < graphemes.len() {
            // Spaces where a line was broken do not start the next one.
            while first < graphemes.len()
                && first > 0
                && paragraph[graphemes[first].0..graphemes[first].1]
                    .trim()
                    .is_empty()
            {
                first += 1;
            }
            if first == graphemes.len() {
                break;
            }
            let origin = widths[graphemes[first].0];
            let mut end = first;
            let mut last_break = None;
            while end < graphemes.len() {
                // Trailing spaces may hang past the edge, as they are not drawn.
                let line = paragraph[graphemes[first].0..graphemes[end].1].trim_end();
                let right = widths[graphemes[first].0 + line.len()] - origin;
                if TextMeasure::rounded_width(right) > max_width && end > first {
                    end = last_break.unwrap_or(end);
                    break;
                }
                if graphemes[end].2 {
                    last_break = Some(end + 1);
                }
                end += 1;
            }
            lines.push(graphemes[first].0..graphemes[end - 1].1);
            first = end;
        }
        lines
    }

    fn fit(
        text: &str,
        measure: &TextMeasure,
        max_width: f32,
        line_limit: Option<usize>,
        _: Truncation,
    ) -> Vec<String> {
        let measure = TextMeasure::new("abc", measure.font_size());
        Wrapping::new(text, measure)
            .fit(text, max_width, line_limit)
            .into_iter()
            .map(|line| line.text)
            .collect()
    }

    #[test]
    fn prepared_text_wraps_like_every_letter_was_tried() {
        let words = [
            "a",
            "the ",
            "quick  ",
            "extraordinarily",
            "-",
            "foo-bar ",
            "日本語",
            "の、",
            "。",
            "e\u{301}",
            "👩‍👩‍👧",
            "\u{a0}",
            "   ",
            "(x) ",
            "\u{3000}",
            "🇯🇵🇫🇷",
            "1,000.5 ",
            "\t",
        ];
        let m = TextMeasure::new(&words.concat(), 13.0);
        let mut seed = 7u32;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n
        };
        for _ in 0..1500 {
            let text: String = (0..random(14))
                .map(|_| words[random(words.len())])
                .collect();
            let widths = m.prefix_widths(&text);
            let paragraph = Paragraph::new(&text, widths.clone());
            for _ in 0..6 {
                let max_width = random(220) as f32;
                let expected: Vec<_> = wrap_by_letter(&text, &widths, max_width)
                    .into_iter()
                    .map(|range| range.start..range.start + text[range].trim_end().len())
                    .collect();
                assert_eq!(
                    paragraph.wrap(&text, max_width),
                    expected,
                    "{text:?} at {max_width}"
                );
            }
        }
    }

    fn measure() -> TextMeasure {
        TextMeasure::new("abc", 13.0)
    }

    #[test]
    fn short_text_is_unchanged_and_long_text_is_shortened_where_asked() {
        let m = measure();
        let text = "src/views/text_fit.rs";
        let full = width(&m, text);
        assert_eq!(shorten(text, &m, full, Truncation::Tail), text);
        let narrow = full * 0.6;
        for truncation in [Truncation::Tail, Truncation::Head, Truncation::Middle] {
            let short = shorten(text, &m, narrow, truncation);
            assert!(width(&m, &short) <= narrow, "{truncation:?}: {short}");
            assert!(short.contains(ELLIPSIS), "{truncation:?}: {short}");
            assert!(
                short.chars().count() > 4,
                "{truncation:?} kept too little: {short}"
            );
            match truncation {
                Truncation::Tail => assert!(short.starts_with("src/") && short.ends_with(ELLIPSIS)),
                Truncation::Head => assert!(short.starts_with(ELLIPSIS) && short.ends_with(".rs")),
                Truncation::Middle => assert!(short.starts_with("src") && short.ends_with(".rs")),
            }
        }
        assert_eq!(shorten(text, &m, 0.5, Truncation::Tail), "");
        assert_eq!(
            shorten(text, &m, width(&m, ELLIPSIS), Truncation::Tail),
            ELLIPSIS
        );
    }

    #[test]
    fn graphemes_are_never_split() {
        let m = measure();
        let text = "👩‍👩‍👧 family e\u{301}te\u{301}";
        for cut in 1..40 {
            let short = shorten(text, &m, cut as f32, Truncation::Middle);
            let kept: String = short.replace(ELLIPSIS, "");
            assert!(
                kept.graphemes(true).all(|g| text.contains(g)),
                "split a grapheme at {cut}: {short:?}"
            );
        }
    }

    #[test]
    fn wrapping_breaks_between_words_and_limits_lines() {
        let m = measure();
        let text = "one two three four five six seven";
        let line = width(&m, "one two three");
        let lines = fit(text, &m, line, None, Truncation::Tail);
        assert_eq!(lines, ["one two three", "four five six", "seven"]);
        for l in &lines {
            assert!(width(&m, l) <= line);
        }
        let limited = fit(text, &m, line, Some(2), Truncation::Tail);
        assert_eq!(limited[0], "one two three");
        assert!(limited[1].starts_with("four") && limited[1].ends_with(ELLIPSIS));
        assert!(width(&m, &limited[1]) <= line);
        // Explicit line breaks stay; a word wider than the line is cut.
        assert_eq!(fit("a\nb", &m, 100.0, None, Truncation::Tail), ["a", "b"]);
        let long = fit(
            "abcdefghijklmnop",
            &m,
            width(&m, "abcdef"),
            None,
            Truncation::Tail,
        );
        assert!(long.len() > 1 && long.iter().all(|l| width(&m, l) <= width(&m, "abcdef")));
        assert_eq!(long.concat(), "abcdefghijklmnop");
    }
}
