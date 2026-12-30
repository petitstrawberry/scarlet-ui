//! The blocks of a Markdown document.

use alloc::borrow::Cow;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;

use crate::views::rich_text::markdown::{self as inline, Addresses, label_key};
use crate::views::{RichText, TextAlignment};

/// Quotes and lists inside of each other. What is deeper is text.
const DEEPEST: usize = 24;

#[derive(Clone)]
pub(super) enum Block {
    Heading(u8, RichText),
    Paragraph(RichText),
    Code { language: String, text: String },
    Quote(Option<Alert>, Vec<Block>),
    List(List),
    Table(Table),
    Image { address: String, alt: String },
    Rule,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Clone)]
pub(super) struct List {
    /// The first number, unless the items have bullets.
    pub start: Option<u32>,
    /// Whether there is room between the items.
    pub loose: bool,
    pub items: Vec<Item>,
}

#[derive(Clone)]
pub(super) struct Item {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone)]
pub(super) struct Table {
    pub columns: Vec<TextAlignment>,
    /// The cells of the title and each row, as many as there are columns.
    pub rows: Vec<Vec<RichText>>,
}

/// A part of a document that can be read by itself.
#[derive(Clone)]
pub(super) struct Part {
    source: Arc<str>,
    range: Range<usize>,
    /// Those of the whole document, if the part can refer to them.
    addresses: Option<Arc<Addresses>>,
    pub lines: usize,
    pub is_rule: bool,
}

impl Part {
    pub fn text(&self) -> &str {
        &self.source[self.range.clone()]
    }

    pub fn blocks(&self) -> Vec<Block> {
        let none = Addresses::new();
        let addresses = self.addresses.as_deref().unwrap_or(&none);
        let lines: Vec<Cow<'_, str>> = self.text().lines().map(without_tabs).collect();
        let mut lines: Vec<&str> = lines.iter().map(|line| line.as_ref()).collect();
        let mut fence = None;
        lines.retain(|line| is_code(line, &mut fence) || definition(line).is_none());
        Parser { addresses }.blocks(&lines, 0)
    }
}

impl PartialEq for Part {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text() && self.addresses == other.addresses
    }
}

/// Split a document where nothing before can change the meaning of what
/// follows. This looks at the start of each line only.
pub(super) fn parts(source: &Arc<str>) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut addresses = Addresses::new();
    let mut fence = None;
    // The part that is being read: its start, lines, and whether it is a list.
    let mut start = 0;
    let mut lines = 0;
    let mut has_text = false;
    let mut is_list = false;
    let mut after_blank = false;
    let mut at = 0;
    let part = |range: Range<usize>, lines: usize| Part {
        is_rule: lines <= 2 && is_rule(source[range.clone()].trim_end()),
        source: Arc::clone(source),
        range,
        addresses: None,
        lines,
    };
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        let was_open = fence.is_some();
        let code = is_code(text, &mut fence);
        if !code && text.is_empty() {
            after_blank = true;
        } else {
            let starts = after_blank && !was_open && !text.starts_with([' ', '\t']);
            let marker = if starts || lines == 0 {
                marker(text)
            } else {
                None
            };
            if starts && !(is_list && marker.is_some()) {
                if has_text {
                    parts.push(part(start..at, lines));
                }
                (start, lines, has_text) = (at, 0, false);
            }
            if lines == 0 {
                is_list = marker.is_some();
            }
            after_blank = false;
            match definition(text).filter(|_| !code) {
                Some((label, address)) => {
                    addresses.entry(label_key(label)).or_insert(address.into());
                }
                None => has_text |= !is_blank(text),
            }
        }
        lines += 1;
        at += line.len();
    }
    if has_text {
        parts.push(part(start..at, lines));
    }
    if !addresses.is_empty() {
        let addresses = Arc::new(addresses);
        for part in &mut parts {
            if part.text().contains('[') {
                part.addresses = Some(Arc::clone(&addresses));
            }
        }
    }
    parts
}

#[cfg(test)]
pub(super) fn parse(source: &str) -> Vec<Block> {
    let parts = parts(&source.into());
    parts.iter().flat_map(Part::blocks).collect()
}

/// Whether the line is part of code between fences. `fence` is what is open.
fn is_code<'a>(line: &'a str, fence: &mut Option<Fence<'a>>) -> bool {
    if let Some(open) = fence {
        if open.is_closed_by(line) {
            *fence = None;
        }
        return true;
    }
    // It can be the first thing in an item of a list.
    let item = marker(line).and_then(|marker| line.get(marker.content..));
    *fence = Fence::open(item.unwrap_or(line));
    fence.is_some()
}

fn without_tabs(line: &str) -> Cow<'_, str> {
    if !line.contains('\t') {
        return Cow::Borrowed(line);
    }
    let mut spaced = String::with_capacity(line.len() + 12);
    let mut column = 0;
    for c in line.chars() {
        if c == '\t' {
            let to_stop = 4 - column % 4;
            spaced.extend(core::iter::repeat_n(' ', to_stop));
            column += to_stop;
        } else {
            spaced.push(c);
            column += 1;
        }
    }
    Cow::Owned(spaced)
}

fn definition(line: &str) -> Option<(&str, &str)> {
    let inner = unindented(line)?.strip_prefix('[')?;
    let (label, rest) = inner.split_once("]:")?;
    // Footnotes stay as they are.
    if label.trim().is_empty() || label.starts_with('^') || label.contains(['[', ']']) {
        return None;
    }
    let address = rest.split_whitespace().next()?;
    let address = address
        .strip_prefix('<')
        .and_then(|address| address.strip_suffix('>'))
        .unwrap_or(address);
    Some((label, address))
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// The line without its indentation, unless it is indented like code.
fn unindented(line: &str) -> Option<&str> {
    let width = indent(line);
    (width < 4 && width < line.len()).then(|| &line[width..])
}

/// The line without up to `width` spaces before it.
fn dedent(line: &str, width: usize) -> &str {
    &line[indent(line).min(width)..]
}

struct Fence<'a> {
    mark: char,
    length: usize,
    indent: usize,
    language: &'a str,
}

impl<'a> Fence<'a> {
    fn open(line: &'a str) -> Option<Self> {
        let text = unindented(line)?;
        let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let info = text.trim_start_matches(mark);
        let length = text.len() - info.len();
        if length < 3 || (mark == '`' && info.contains('`')) {
            return None;
        }
        Some(Self {
            mark,
            length,
            indent: indent(line),
            language: info
                .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{'))
                .find(|word| !word.is_empty())
                .unwrap_or(""),
        })
    }

    fn is_closed_by(&self, line: &str) -> bool {
        unindented(line).is_some_and(|text| {
            let rest = text.trim_start_matches(self.mark);
            text.len() - rest.len() >= self.length && is_blank(rest)
        })
    }
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let text = unindented(line)?;
    let rest = text.trim_start_matches('#');
    let level = text.len() - rest.len();
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let rest = rest.trim();
    // `# Title #`
    let without = rest.trim_end_matches('#');
    let title = if without.is_empty() || without.ends_with(' ') {
        without.trim_end()
    } else {
        rest
    };
    Some((level as u8, title))
}

fn is_rule(line: &str) -> bool {
    let Some(text) = unindented(line) else {
        return false;
    };
    let Some(mark) = text.chars().next().filter(|c| matches!(c, '-' | '*' | '_')) else {
        return false;
    };
    text.chars().all(|c| c == mark || c == ' ') && text.chars().filter(|c| *c == mark).count() >= 3
}

/// The level of a title whose underline this is.
fn underline(line: &str) -> Option<u8> {
    let text = unindented(line)?.trim_end();
    [('=', 1), ('-', 2)]
        .into_iter()
        .find(|(mark, _)| !text.is_empty() && text.chars().all(|c| c == *mark))
        .map(|(_, level)| level)
}

struct Marker {
    /// The bullet, or what follows the number.
    kind: char,
    number: Option<u32>,
    /// Where the text of the item starts.
    content: usize,
    is_empty: bool,
}

fn marker(line: &str) -> Option<Marker> {
    let text = unindented(line)?;
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let kind = text[digits..].chars().next()?;
    let number = match (digits, kind) {
        (0, '-' | '*' | '+') => None,
        (1..=9, '.' | ')') => Some(text[..digits].parse().ok()?),
        _ => return None,
    };
    let rest = &text[digits + 1..];
    let is_empty = is_blank(rest);
    if (!is_empty && !rest.starts_with(' ')) || is_rule(line) {
        return None;
    }
    // Text further away is code after one space.
    let gap = match indent(rest) {
        _ if is_empty => 1,
        gap @ 1..=4 => gap,
        _ => 1,
    };
    Some(Marker {
        kind,
        number,
        content: indent(line) + digits + 1 + gap,
        is_empty,
    })
}

fn is_quote(line: &str) -> bool {
    unindented(line).is_some_and(|text| text.starts_with('>'))
}

/// Whether the line ends the paragraph before it.
fn interrupts(line: &str) -> bool {
    is_blank(line)
        || heading(line).is_some()
        || is_rule(line)
        || is_quote(line)
        || Fence::open(line).is_some()
        || marker(line)
            .is_some_and(|marker| !marker.is_empty && matches!(marker.number, None | Some(1)))
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => cell.extend(chars.next()),
            '|' => cells.push(core::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !is_blank(&cell) {
        cells.push(cell);
    }
    cells
}

/// How the columns below a title line up, if this is the line between them.
fn columns(line: &str) -> Option<Vec<TextAlignment>> {
    if !line.contains('-') || !line.contains(['|', ':']) {
        return None;
    }
    cells(line)
        .iter()
        .map(|cell| {
            let cell = cell.trim();
            let (left, rest) = match cell.strip_prefix(':') {
                Some(rest) => (true, rest),
                None => (false, cell),
            };
            let (right, dashes) = match rest.strip_suffix(':') {
                Some(rest) => (true, rest),
                None => (false, rest),
            };
            let is_line = !dashes.is_empty() && dashes.chars().all(|c| c == '-');
            is_line.then_some(match (left, right) {
                (true, true) => TextAlignment::Center,
                (false, true) => TextAlignment::Trailing,
                _ => TextAlignment::Leading,
            })
        })
        .collect()
}

/// `![alt](address)` alone in a paragraph.
fn image(text: &str) -> Option<(&str, &str)> {
    let (alt, rest) = text.trim().strip_prefix("![")?.split_once("](")?;
    let address = rest.strip_suffix(')')?;
    if alt.contains(['[', ']']) || address.contains(['(', ')']) {
        return None;
    }
    Some((address.split_whitespace().next()?, alt))
}

fn is_wide(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}'
        | '\u{20000}'..='\u{3ffff}')
}

/// The text of a paragraph. Its lines are wrapped anew, unless they end in two
/// spaces or a backslash.
fn joined(lines: &[&str]) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        let line = line.trim_start();
        let trimmed = line.trim_end();
        let Some(next) = lines.get(index + 1) else {
            text.push_str(trimmed);
            break;
        };
        if let Some(broken) = trimmed.strip_suffix('\\') {
            text.push_str(broken);
            text.push('\n');
        } else if line.ends_with("  ") {
            text.push_str(trimmed);
            text.push('\n');
        } else {
            text.push_str(trimmed);
            // Japanese and Chinese have no spaces between words.
            let wide = trimmed.chars().next_back().is_some_and(is_wide)
                && next.trim_start().chars().next().is_some_and(is_wide);
            if !wide {
                text.push(' ');
            }
        }
    }
    text
}

struct Parser<'a> {
    addresses: &'a Addresses,
}

impl Parser<'_> {
    fn text(&self, source: &str) -> RichText {
        RichText::from_spans(inline::parse(source, self.addresses))
    }

    fn blocks(&self, lines: &[&str], depth: usize) -> Vec<Block> {
        let mut blocks = Vec::new();
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            if is_blank(line) {
                at += 1;
            } else if let Some(fence) = Fence::open(line) {
                at += 1;
                let end = (at..lines.len())
                    .find(|&index| fence.is_closed_by(lines[index]))
                    .unwrap_or(lines.len());
                let code: Vec<_> = (lines[at..end].iter())
                    .map(|line| dedent(line, fence.indent))
                    .collect();
                blocks.push(Block::Code {
                    language: fence.language.to_string(),
                    text: code.join("\n"),
                });
                at = end + 1;
            } else if indent(line) >= 4 {
                let mut end = at;
                let mut code = Vec::new();
                while end < lines.len() && (indent(lines[end]) >= 4 || is_blank(lines[end])) {
                    code.push(dedent(lines[end], 4));
                    end += 1;
                }
                while code.last().is_some_and(|line| is_blank(line)) {
                    code.pop();
                }
                blocks.push(Block::Code {
                    language: String::new(),
                    text: code.join("\n"),
                });
                at = end;
            } else if let Some((level, title)) = heading(line) {
                blocks.push(Block::Heading(level, self.text(title)));
                at += 1;
            } else if is_rule(line) {
                blocks.push(Block::Rule);
                at += 1;
            } else if depth < DEEPEST && is_quote(line) {
                at = self.quote(lines, at, depth, &mut blocks);
            } else if let Some(first) = marker(line).filter(|_| depth < DEEPEST) {
                at = self.list(lines, at, first, depth, &mut blocks);
            } else if let Some(end) = self.table(lines, at, &mut blocks) {
                at = end;
            } else {
                at = self.paragraph(lines, at, &mut blocks);
            }
        }
        blocks
    }

    fn paragraph(&self, lines: &[&str], start: usize, blocks: &mut Vec<Block>) -> usize {
        let mut end = start + 1;
        while end < lines.len() {
            if let Some(level) = underline(lines[end]) {
                let title = self.text(&joined(&lines[start..end]));
                blocks.push(Block::Heading(level, title));
                return end + 1;
            }
            if interrupts(lines[end]) {
                break;
            }
            end += 1;
        }
        let text = joined(&lines[start..end]);
        blocks.push(match image(&text) {
            Some((address, alt)) => Block::Image {
                address: address.into(),
                alt: alt.into(),
            },
            None => Block::Paragraph(self.text(&text)),
        });
        end
    }

    fn quote(&self, lines: &[&str], start: usize, depth: usize, blocks: &mut Vec<Block>) -> usize {
        let mut inner = Vec::new();
        let mut end = start;
        while end < lines.len() {
            let line = lines[end];
            if is_quote(line) {
                let text = &line[indent(line) + 1..];
                inner.push(text.strip_prefix(' ').unwrap_or(text));
            } else if !inner.last().is_some_and(|line| is_blank(line)) && !interrupts(line) {
                // A paragraph may go on without the mark.
                inner.push(line);
            } else {
                break;
            }
            end += 1;
        }
        let alert = inner.first().and_then(|line| {
            let name = line.trim().strip_prefix("[!")?.strip_suffix(']')?;
            [
                ("note", Alert::Note),
                ("tip", Alert::Tip),
                ("important", Alert::Important),
                ("warning", Alert::Warning),
                ("caution", Alert::Caution),
            ]
            .into_iter()
            .find(|(known, _)| name.eq_ignore_ascii_case(known))
            .map(|(_, alert)| alert)
        });
        let inner = &inner[usize::from(alert.is_some())..];
        blocks.push(Block::Quote(alert, self.blocks(inner, depth + 1)));
        end
    }

    fn list(
        &self,
        lines: &[&str],
        start: usize,
        first: Marker,
        depth: usize,
        blocks: &mut Vec<Block>,
    ) -> usize {
        let mut list = List {
            start: first.number,
            loose: false,
            items: Vec::new(),
        };
        let kind = first.kind;
        let mut marked = Some(first);
        let mut at = start;
        while let Some(marker) = marked.take() {
            let mut inner = alloc::vec![lines[at].get(marker.content..).unwrap_or("")];
            let mut end = at + 1;
            // The lines after the item, without empty ones before the next.
            let mut next = end;
            while next < lines.len() {
                let line = lines[next];
                if is_blank(line) {
                    next += 1;
                    continue;
                }
                let follows = next == end;
                // A paragraph may go on without being indented.
                let goes_on = follows && !interrupts(line) && self::marker(line).is_none();
                if indent(line) < marker.content && !goes_on {
                    break;
                }
                list.loose |= !follows && indent(line) == marker.content;
                inner.extend((end..=next).map(|index| dedent(lines[index], marker.content)));
                next += 1;
                end = next;
            }
            let mut checked = None;
            let text = inner[0];
            for (mark, is_on) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
                if let Some(rest) = text.strip_prefix(mark) {
                    checked = Some(is_on);
                    inner[0] = rest;
                }
            }
            list.items.push(Item {
                checked,
                blocks: self.blocks(&inner, depth + 1),
            });
            at = end;
            marked = lines
                .get(next)
                .and_then(|line| self::marker(line))
                .filter(|marker| marker.kind == kind);
            if marked.is_some() {
                list.loose |= next > end;
                at = next;
            }
        }
        blocks.push(Block::List(list));
        at
    }

    fn table(&self, lines: &[&str], start: usize, blocks: &mut Vec<Block>) -> Option<usize> {
        let title = lines[start];
        if !title.contains('|') {
            return None;
        }
        let columns = columns(lines.get(start + 1)?)?;
        if cells(title).len() != columns.len() {
            return None;
        }
        let mut rows = Vec::new();
        let mut row = |line: &str| {
            let mut cells = cells(line);
            cells.resize(columns.len(), String::new());
            rows.push(cells.iter().map(|cell| self.text(cell.trim())).collect());
        };
        row(title);
        let mut end = start + 2;
        while end < lines.len() && !interrupts(lines[end]) {
            row(lines[end]);
            end += 1;
        }
        blocks.push(Block::Table(Table { columns, rows }));
        Some(end)
    }
}
