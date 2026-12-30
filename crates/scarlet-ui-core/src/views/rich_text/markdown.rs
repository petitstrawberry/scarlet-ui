//! The inline part of Markdown, in time proportional to the text.

use super::TextSpan;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Default)]
struct Depths {
    strong: i32,
    emphasis: i32,
    struck: i32,
    code: i32,
}

#[derive(Clone, Copy)]
enum Style {
    Strong,
    Emphasis,
    Struck,
    Code,
}

/// Runs of characters that may turn out to be markers. What is left of
/// `count` in the end is ordinary text.
struct Piece {
    text: String,
    marker: Option<(char, usize)>,
}

#[derive(Default)]
struct Parser {
    pieces: Vec<Piece>,
    /// Changes of style before a piece.
    changes: Vec<(usize, Style, i32)>,
    links: Vec<(core::ops::Range<usize>, String)>,
}

impl Parser {
    fn text(&mut self, text: &str) {
        match self.pieces.last_mut() {
            Some(last) if last.marker.is_none() => last.text.push_str(text),
            _ => self.pieces.push(Piece {
                text: text.into(),
                marker: None,
            }),
        }
    }

    /// Start a new piece, so that a style can begin or end here.
    fn boundary(&mut self) -> usize {
        self.pieces.push(Piece {
            text: String::new(),
            marker: None,
        });
        self.pieces.len() - 1
    }

    fn style(&mut self, from: usize, to: usize, style: Style) {
        self.changes.push((from, style, 1));
        self.changes.push((to, style, -1));
    }
}

fn is_punctuation(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace()
}

/// The address in `(address)` or `(address "title")` and what follows it.
fn address(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_prefix('(')?;
    let mut depth = 0;
    let mut end = None;
    for (index, c) in inner.char_indices().take(2048) {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => {
                end = Some(index);
                break;
            }
            ')' => depth -= 1,
            c if c.is_whitespace() || c.is_control() => {
                end = Some(index);
                break;
            }
            _ => {}
        }
    }
    let (address, rest) = inner.split_at(end?);
    if let Some(rest) = rest.strip_prefix(')') {
        return Some((address, rest));
    }
    let title = rest.trim_start_matches(' ').strip_prefix('"')?;
    let end = title.char_indices().take(2048).find(|(_, c)| *c == '"')?.0;
    Some((address, title[end + 1..].strip_prefix(')')?))
}

/// The address in `<https://…>` and what follows it.
fn autolink(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_prefix('<')?;
    let known = ["https://", "http://", "mailto:"];
    if !known.iter().any(|scheme| inner.starts_with(scheme)) {
        return None;
    }
    let end = inner
        .char_indices()
        .take(2048)
        .find(|(_, c)| matches!(c, '>' | '<') || c.is_whitespace())?
        .0;
    let (address, rest) = inner.split_at(end);
    Some((address, rest.strip_prefix('>')?))
}

/// The addresses of `[label]: address`, by [`label_key`].
pub(crate) type Addresses = BTreeMap<String, String>;

/// Labels are the same in upper and lower case, and with any white space.
pub(crate) fn label_key(label: &str) -> String {
    let words: Vec<_> = label.split_whitespace().map(str::to_lowercase).collect();
    words.join(" ")
}

/// The address that `[text][label]` or `[label]` names, given what follows
/// the text, and what follows all of it.
fn named<'a, 'b>(
    text: &str,
    after: &'a str,
    addresses: &'b Addresses,
) -> Option<(&'b str, &'a str)> {
    if addresses.is_empty() {
        return None;
    }
    let (label, after) = match after.strip_prefix('[') {
        Some(inner) => {
            let end = inner.char_indices().take(1000).find(|(_, c)| *c == ']')?.0;
            let label = if end == 0 { text } else { &inner[..end] };
            (label, &inner[end + 1..])
        }
        None => (text, after),
    };
    // Brackets in brackets would be read again and again.
    if label.chars().nth(1000).is_some() {
        return None;
    }
    Some((addresses.get(&label_key(label))?, after))
}

pub(crate) fn parse(source: &str, addresses: &Addresses) -> Vec<TextSpan> {
    let mut parser = Parser::default();
    // The pieces with markers that can still open a style, for each marker.
    let mut openers: [Vec<usize>; 3] = Default::default();
    // The piece of each open bracket, and where its text starts.
    let mut brackets: Vec<(usize, usize)> = Vec::new();
    // Lengths of backtick runs known not to appear in the rest.
    let mut unclosed_code = [false; 16];
    let mut previous = ' ';
    let mut rest = source;

    while let Some(c) = rest.chars().next() {
        let before = previous;
        previous = c;
        match c {
            '\\' => {
                let mut after = rest[1..].chars();
                match after.next() {
                    Some(escaped) if escaped.is_ascii_punctuation() => {
                        parser.text(&rest[1..2]);
                        rest = after.as_str();
                        previous = escaped;
                    }
                    _ => {
                        parser.text("\\");
                        rest = &rest[1..];
                    }
                }
            }
            '`' => {
                let run = rest.len() - rest.trim_start_matches('`').len();
                let inner = &rest[run..];
                let known = unclosed_code.get(run - 1).copied().unwrap_or(true);
                let end = if known { None } else { closing_run(inner, run) };
                if let Some(end) = end {
                    let mut code = &inner[..end];
                    // Spaces next to the markers let code start with one.
                    if code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
                        code = &code[1..code.len() - 1];
                    }
                    let from = parser.boundary();
                    parser.text(code);
                    let to = parser.boundary();
                    parser.style(from, to, Style::Code);
                    rest = &inner[end + run..];
                } else {
                    if let Some(known) = unclosed_code.get_mut(run - 1) {
                        *known = true;
                    }
                    parser.text(&rest[..run]);
                    rest = inner;
                }
            }
            '*' | '_' | '~' => {
                let run = rest.len() - rest.trim_start_matches(c).len();
                let after = rest[run..].chars().next().unwrap_or(' ');
                // Markers belong to the word they touch.
                let left = !after.is_whitespace()
                    && (!is_punctuation(after) || before.is_whitespace() || is_punctuation(before));
                let right = !before.is_whitespace()
                    && (!is_punctuation(before) || after.is_whitespace() || is_punctuation(after));
                let (mut opens, mut closes) = (left, right);
                if c == '_' {
                    // Not inside of snake_case.
                    opens = left && (!right || is_punctuation(before));
                    closes = right && (!left || is_punctuation(after));
                }
                if c == '~' && run != 2 {
                    (opens, closes) = (false, false);
                }
                let openers = &mut openers[match c {
                    '*' => 0,
                    '_' => 1,
                    _ => 2,
                }];
                let mut left_over = run;
                while closes && left_over > 0 {
                    // Styles may overlap, so openers of other markers stay.
                    let Some(&piece) = openers.last() else {
                        break;
                    };
                    let Some((_, count)) = &mut parser.pieces[piece].marker else {
                        break;
                    };
                    let taken = if *count >= 2 && left_over >= 2 { 2 } else { 1 };
                    *count -= taken;
                    left_over -= taken;
                    if *count == 0 {
                        openers.pop();
                    }
                    let style = match (c, taken) {
                        ('~', _) => Style::Struck,
                        (_, 2) => Style::Strong,
                        _ => Style::Emphasis,
                    };
                    let to = parser.boundary();
                    parser.style(piece + 1, to, style);
                }
                if left_over > 0 {
                    if opens {
                        openers.push(parser.pieces.len());
                        parser.pieces.push(Piece {
                            text: String::new(),
                            marker: Some((c, left_over)),
                        });
                    } else {
                        parser.text(&rest[..left_over]);
                    }
                }
                rest = &rest[run..];
            }
            '[' => {
                brackets.push((parser.pieces.len(), source.len() - rest.len() + 1));
                parser.pieces.push(Piece {
                    text: String::new(),
                    marker: Some(('[', 1)),
                });
                rest = &rest[1..];
            }
            ']' => {
                let opening = brackets.pop();
                let target = opening.and_then(|(_, start)| {
                    let label = &source[start..source.len() - rest.len()];
                    address(&rest[1..]).or_else(|| named(label, &rest[1..], addresses))
                });
                match opening.zip(target) {
                    Some(((opening, _), (address, after))) => {
                        parser.pieces[opening].marker = None;
                        let end = parser.boundary();
                        parser.links.push((opening..end, address.into()));
                        // A link does not contain another one.
                        brackets.clear();
                        rest = after;
                    }
                    None => {
                        parser.text("]");
                        rest = &rest[1..];
                    }
                }
            }
            '<' => {
                if let Some((address, after)) = autolink(rest) {
                    let from = parser.boundary();
                    parser.text(address.strip_prefix("mailto:").unwrap_or(address));
                    let to = parser.boundary();
                    parser.links.push((from..to, address.into()));
                    rest = after;
                } else {
                    parser.text("<");
                    rest = &rest[1..];
                }
            }
            _ => {
                let end = rest
                    .find(['\\', '`', '*', '_', '~', '[', ']', '<'])
                    .unwrap_or(rest.len());
                parser.text(&rest[..end]);
                previous = rest[..end].chars().next_back().unwrap_or(c);
                rest = &rest[end..];
            }
        }
    }
    parser.finish()
}

/// Where a run of exactly `length` backticks starts.
fn closing_run(text: &str, length: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(start) = text[at..].find('`') {
        let start = at + start;
        let run = text[start..].len() - text[start..].trim_start_matches('`').len();
        if run == length {
            return Some(start);
        }
        at = start + run;
    }
    None
}

impl Parser {
    fn finish(mut self) -> Vec<TextSpan> {
        self.changes.sort_by_key(|(piece, ..)| *piece);
        let mut changes = self.changes.into_iter().peekable();
        let mut links = self.links.into_iter().peekable();
        let mut depths = Depths::default();
        let mut spans: Vec<TextSpan> = Vec::new();
        for (index, piece) in self.pieces.into_iter().enumerate() {
            while let Some((_, style, change)) = changes.next_if(|(at, ..)| *at <= index) {
                match style {
                    Style::Strong => depths.strong += change,
                    Style::Emphasis => depths.emphasis += change,
                    Style::Struck => depths.struck += change,
                    Style::Code => depths.code += change,
                }
            }
            while links.next_if(|(range, _)| range.end <= index).is_some() {}
            let mut text = piece.text;
            if let Some((mark, count)) = piece.marker {
                text.extend(core::iter::repeat_n(mark, count));
            }
            if text.is_empty() {
                continue;
            }
            let mut span = TextSpan::new(text);
            if depths.strong > 0 {
                span = span.bold();
            }
            if depths.emphasis > 0 {
                span = span.italic();
            }
            if depths.struck > 0 {
                span = span.strikethrough();
            }
            if depths.code > 0 {
                span = span.code();
            }
            if let Some((_, address)) = links.peek().filter(|(range, _)| range.contains(&index)) {
                span = span.link(address.clone());
            }
            match spans.last_mut() {
                Some(last) if last.same_style(&span) => last.text.push_str(&span.text),
                _ => spans.push(span),
            }
        }
        spans
    }
}
