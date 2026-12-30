//! Documents in Markdown.

mod arrange;
mod blocks;
mod highlight;
#[cfg(test)]
mod tests;

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::fmt;

use crate::color::{AdaptiveColor, SystemColor};
use crate::element::{ComponentElement, Element};
use crate::graphics::FontWeight;
use crate::view::{View, ViewExt};
use crate::views::{Divider, Image, LazyVStack, RichText, ScrollView, TextSpan, TextStyle};
use arrange::{Arranged, Cells, Mark};
use blocks::{Alert, Block, Item, Part};

/// A Markdown document that has been read, for a [`MarkdownView`].
///
/// Clones share the document.
#[derive(Clone)]
pub struct Markdown {
    source: Arc<str>,
    parts: Arc<Vec<Part>>,
}

impl Markdown {
    /// Read a document, in time proportional to its length.
    pub fn new(source: impl AsRef<str>) -> Self {
        let source: Arc<str> = source.as_ref().into();
        Self {
            parts: Arc::new(blocks::parts(&source)),
            source,
        }
    }

    /// The text that was read.
    pub fn source(&self) -> &str {
        &self.source
    }
}

impl PartialEq for Markdown {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source) || self.source == other.source
    }
}

impl fmt::Debug for Markdown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Markdown").field(&self.source).finish()
    }
}

impl From<&str> for Markdown {
    fn from(source: &str) -> Self {
        Self::new(source)
    }
}

impl From<String> for Markdown {
    fn from(source: String) -> Self {
        Self::new(source)
    }
}

impl From<&Markdown> for Markdown {
    fn from(document: &Markdown) -> Self {
        document.clone()
    }
}

type LinkAction = Rc<dyn Fn(&str)>;
type ImageSource = Rc<dyn Fn(&str) -> Image>;
type Highlighter = Rc<dyn Fn(&str, &str) -> Option<Vec<TextSpan>>>;

/// Shows a document in Markdown.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let notes = ScrollView::new(
///     MarkdownView::new("# Changes\n\n- **Faster** scrolling\n- A `Calendar`").padding(20.0),
/// );
/// ```
///
/// It knows headings, paragraphs, lists, tasks, quotes, code, tables, links and
/// images. Code is colored for the common languages. The view does not scroll
/// by itself, but wide code does.
#[derive(Clone)]
pub struct MarkdownView {
    document: Markdown,
    font_size: f32,
    on_link: Option<LinkAction>,
    image: Option<ImageSource>,
    highlight: Option<Highlighter>,
}

impl MarkdownView {
    /// Show a document, or a text after reading it.
    pub fn new(document: impl Into<Markdown>) -> Self {
        Self {
            document: document.into(),
            font_size: TextStyle::Body.font_size(),
            on_link: None,
            image: None,
            highlight: None,
        }
    }

    /// Set the size of ordinary text. Everything else follows it.
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = size.max(1.0);
        self
    }

    /// Decide what happens when a link is followed, instead of opening its
    /// address in the browser. The callback gets the address.
    pub fn on_link(mut self, action: impl Fn(&str) + 'static) -> Self {
        self.on_link = Some(Rc::new(action));
        self
    }

    /// Say which picture an address stands for. Without this, the address is
    /// the path of a file, and pictures from the web show their description.
    pub fn image(mut self, source: impl Fn(&str) -> Image + 'static) -> Self {
        self.image = Some(Rc::new(source));
        self
    }

    /// Color code in another way. The callback gets the language, which can be
    /// empty, and the code. `None` leaves it to the view.
    pub fn highlight(
        mut self,
        highlight: impl Fn(&str, &str) -> Option<Vec<TextSpan>> + 'static,
    ) -> Self {
        self.highlight = Some(Rc::new(highlight));
        self
    }
}

impl View for MarkdownView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let parts = Arc::clone(&view.document.parts);
            let looks = Rc::new(view.clone());
            // A guess, for what has not been near the viewport.
            let lines: usize = parts.iter().map(|part| part.lines).sum();
            let average = lines as f32 / parts.len().max(1) as f32;
            let estimate = average * view.font_size * 1.5;
            Box::new(LazyVStack::fitting(parts.len(), estimate, move |index| {
                Section {
                    view: Rc::clone(&looks),
                    part: parts[index].clone(),
                    is_first: index == 0,
                    after_rule: index > 0 && parts[index - 1].is_rule,
                }
            }))
        }))
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|old| self.looks_like(old) && self.document == old.document)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A part of a document. It is read when it comes into view, and left alone
/// while others change.
#[derive(Clone)]
struct Section {
    view: Rc<MarkdownView>,
    part: Part,
    is_first: bool,
    after_rule: bool,
}

impl View for Section {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            |section| {
                let blocks = section.part.blocks();
                let view = &section.view;
                let mut column = Arranged::new(view.font_size);
                view.blocks(&blocks, false, 0, &mut column);
                if let (false, Some(first)) = (section.is_first, blocks.first()) {
                    let after = section.after_rule.then_some(&Block::Rule);
                    column.space_above(gap(first, after, false) * view.font_size);
                }
                Box::new(column)
            },
        ))
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous.as_any().downcast_ref::<Self>().is_some_and(|old| {
            (self.is_first, self.after_rule) == (old.is_first, old.after_rule)
                && self.view.looks_like(&old.view)
                && self.part == old.part
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The room above a block, as a part of the font size.
fn gap(block: &Block, after: Option<&Block>, tight: bool) -> f32 {
    match block {
        Block::Heading(1 | 2, _) => 1.7,
        Block::Heading(..) => 1.3,
        Block::Rule => 1.2,
        _ if matches!(after, Some(Block::Rule)) => 1.2,
        _ if tight => 0.3,
        _ => 0.8,
    }
}

impl MarkdownView {
    /// Whether another view shows the same text the same way.
    fn looks_like(&self, other: &Self) -> bool {
        // Callbacks cannot be compared.
        let is_plain = |view: &Self| {
            view.on_link.is_none() && view.image.is_none() && view.highlight.is_none()
        };
        is_plain(self) && is_plain(other) && self.font_size == other.font_size
    }

    /// Blocks below each other. `tight` is for lists without room between
    /// their items.
    fn column(&self, blocks: &[Block], tight: bool, depth: usize) -> Arranged {
        let mut column = Arranged::new(self.font_size);
        self.blocks(blocks, tight, depth, &mut column);
        column
    }

    fn blocks(&self, blocks: &[Block], tight: bool, depth: usize, column: &mut Arranged) {
        for (index, block) in blocks.iter().enumerate() {
            let gap = match index {
                0 => 0.0,
                _ => gap(block, blocks.get(index - 1), tight) * self.font_size,
            };
            self.block(block, gap, depth, column);
        }
    }

    fn text(&self, text: &RichText) -> RichText {
        let mut text = text.clone().font_size(self.font_size);
        if let Some(action) = &self.on_link {
            let action = Rc::clone(action);
            text = text.on_link(move |address| action(address));
        }
        text
    }

    fn block(&self, block: &Block, gap: f32, depth: usize, column: &mut Arranged) {
        match block {
            Block::Heading(level, text) => {
                let scale = [2.0, 1.55, 1.25, 1.1, 1.0, 0.9][usize::from(*level) - 1];
                let text = self
                    .text(text)
                    .font_size(libm::roundf(self.font_size * scale))
                    .weight(FontWeight::Bold)
                    .heading(*level);
                column.push(gap, text);
            }
            Block::Paragraph(text) => column.push(gap, self.text(text)),
            Block::Code { language, text } => column.push(gap, self.code(language, text)),
            Block::Quote(alert, blocks) => {
                let mut content = Arranged::new(self.font_size);
                let color = match alert {
                    None => SystemColor::Divider.into(),
                    Some(alert) => {
                        let (title, color) = title(*alert);
                        let title = RichText::new(title)
                            .font_size(self.font_size)
                            .weight(FontWeight::Bold)
                            .color(color);
                        content.push(0.0, title);
                        color
                    }
                };
                let gap_below = if alert.is_some() { 0.4 } else { 0.0 };
                let inner = self.column(blocks, false, depth);
                content.push(gap_below * self.font_size, inner);
                column.push(gap, content.marked(Mark::Bar(color)));
            }
            Block::List(list) => {
                let widest = list.start.map(|start| {
                    let last = start.saturating_add(list.items.len() as u32 - 1);
                    arrange::number_width(last, self.font_size)
                });
                for (index, item) in list.items.iter().enumerate() {
                    let gap = match (index, list.loose) {
                        (0, _) => gap,
                        (_, true) => 0.6 * self.font_size,
                        (_, false) => 0.3 * self.font_size,
                    };
                    let number = list.start.map(|start| start.saturating_add(index as u32));
                    let mark = mark(item, number, depth, widest);
                    let content = self.column(&item.blocks, !list.loose, depth + 1);
                    column.push(gap, content.marked(mark));
                }
            }
            Block::Table(table) => {
                let title = table.rows.first().into_iter().flatten();
                let mut cells: Vec<Box<dyn View>> = Vec::new();
                for text in title {
                    cells.push(Box::new(self.text(text).weight(FontWeight::Bold)));
                }
                for text in table.rows.iter().skip(1).flatten() {
                    cells.push(Box::new(self.text(text)));
                }
                for (cell, column) in cells.iter_mut().zip(table.columns.iter().cycle()) {
                    if let Some(text) = cell.as_any().downcast_ref::<RichText>() {
                        *cell = Box::new(text.clone().alignment(*column));
                    }
                }
                column.push(
                    gap,
                    Cells::new(cells, table.columns.clone(), self.font_size),
                );
            }
            Block::Image { address, alt } => match &self.image {
                Some(source) => {
                    let image = source(address).accessibility_label(alt.as_str());
                    column.push(gap, image);
                }
                None if address.contains("://") || address.starts_with("data:") => {
                    let link = TextSpan::new(if alt.is_empty() { address } else { alt });
                    column.push(gap, self.text(&RichText::new(link.link(address.as_str()))));
                }
                None => {
                    let image = Image::load(address.as_str());
                    column.push(gap, image.accessibility_label(alt.as_str()));
                }
            },
            Block::Rule => column.push(gap, Divider::new()),
        }
    }

    fn code(&self, language: &str, code: &str) -> Arranged {
        let spans = (self.highlight.as_ref())
            .and_then(|highlight| highlight(language, code))
            .unwrap_or_else(|| highlight::spans(language, code));
        let text = RichText::from_spans(spans.into_iter().map(TextSpan::monospaced))
            .font_size(libm::roundf(self.font_size * 0.9));
        let mut panel = Arranged::new(self.font_size);
        panel.push(0.0, ScrollView::new(text).horizontal());
        panel.marked(Mark::Panel)
    }
}

fn mark(item: &Item, number: Option<u32>, depth: usize, widest: Option<f32>) -> Mark {
    match (item.checked, number) {
        (Some(is_on), _) => Mark::Check(is_on),
        (None, Some(number)) => Mark::Number(number.to_string() + ".", widest.unwrap_or(0.0)),
        (None, None) => Mark::Bullet(depth),
    }
}

fn title(alert: Alert) -> (&'static str, AdaptiveColor) {
    match alert {
        Alert::Note => ("Note", SystemColor::Info.into()),
        Alert::Tip => ("Tip", SystemColor::Success.into()),
        Alert::Important => ("Important", SystemColor::Primary.into()),
        Alert::Warning => ("Warning", SystemColor::Warning.into()),
        Alert::Caution => ("Caution", SystemColor::Error.into()),
    }
}
