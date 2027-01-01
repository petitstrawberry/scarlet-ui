//! Text whose parts look different, with links.

mod layout;
mod link;
pub(crate) mod markdown;
#[cfg(test)]
mod tests;

pub(crate) use link::LinkRenderObject;

use crate::accessibility::{AccessibilityInfo, AccessibilityProperties, AccessibilityRole};
use crate::color::{AdaptiveColor, Color, ColorPalette, ColorScheme, SystemColor};
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::graphics::{FontVariant, FontWeight};
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::text_selection::{
    SelectableText, Selecting, SelectionLine, TextSelectionEnabled,
};
use crate::views::{TextStyle, TextTone};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use layout::Layout;
use link::{LinkAction, LinkArea};

/// Which side the lines of a [`RichText`] line up on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextAlignment {
    /// The side where a line starts: the left one for text that is written from
    /// left to right.
    #[default]
    Leading,
    /// Every line is centered.
    Center,
    /// The side where a line ends.
    Trailing,
}

/// A piece of a [`RichText`] with one look. What it does not set comes from
/// the text around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextSpan {
    text: String,
    weight: Option<FontWeight>,
    italic: bool,
    monospaced: bool,
    monospaced_digits: bool,
    underline: Option<bool>,
    strikethrough: bool,
    code: bool,
    font_size: Option<f32>,
    color: Option<AdaptiveColor>,
    background: Option<AdaptiveColor>,
    link: Option<String>,
}

impl TextSpan {
    /// Create a piece that looks like the text around it.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Set how heavy the strokes are.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Use bold letters.
    pub fn bold(self) -> Self {
        self.weight(FontWeight::Bold)
    }

    /// Use slanted letters.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Use letters of equal width.
    pub fn monospaced(mut self) -> Self {
        self.monospaced = true;
        self
    }

    /// Use digits of equal width, so that a number keeps its width while it
    /// changes. The letters stay as they are.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let sent = 118;
    /// let view = RichText::new("Sent ")
    ///     .span(TextSpan::new(format!("{sent} MB")).bold().monospaced_digits());
    /// ```
    pub fn monospaced_digits(mut self) -> Self {
        self.monospaced_digits = true;
        self
    }

    /// Show code: letters of equal width on a tinted background.
    pub fn code(mut self) -> Self {
        self.code = true;
        self.monospaced()
    }

    /// Draw a line below the text.
    pub fn underline(self) -> Self {
        self.underlined(true)
    }

    /// Choose whether a line is drawn below the text. Links have one unless
    /// this turns it off.
    pub fn underlined(mut self, underlined: bool) -> Self {
        self.underline = Some(underlined);
        self
    }

    /// Draw a line through the text.
    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    /// Set the font size in logical pixels.
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = Some(size);
        self
    }

    /// Set the text color.
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Set a color behind the text, for example to mark a search result.
    pub fn background(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.background = Some(color.into());
        self
    }

    /// Make the text a link. [`RichText::on_link`] says what it does.
    pub fn link(mut self, address: impl Into<String>) -> Self {
        self.link = Some(address.into());
        self
    }

    /// The text of this piece.
    pub fn content(&self) -> &str {
        &self.text
    }

    /// The address this piece links to.
    pub fn link_address(&self) -> Option<&str> {
        self.link.as_deref()
    }

    fn same_style(&self, other: &Self) -> bool {
        self.weight == other.weight
            && self.italic == other.italic
            && self.monospaced == other.monospaced
            && self.monospaced_digits == other.monospaced_digits
            && self.underline == other.underline
            && self.strikethrough == other.strikethrough
            && self.code == other.code
            && self.font_size == other.font_size
            && self.color == other.color
            && self.background == other.background
            && self.link == other.link
    }
}

impl From<&str> for TextSpan {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}

impl From<String> for TextSpan {
    fn from(text: String) -> Self {
        Self::new(text)
    }
}

/// Text whose parts look different, with links.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let hint = RichText::new("Press ")
///     .span(TextSpan::new("Save").bold())
///     .text(" or read the ")
///     .span(TextSpan::new("manual").link("https://example.com/manual"));
///
/// let same = RichText::markdown(
///     "Press **Save** or read the [manual](https://example.com/manual)",
/// );
/// ```
///
/// Unlike [`Text`](super::Text), it wraps onto as many lines as it needs.
/// [`Self::line_limit`] changes that; text left over ends in an ellipsis.
///
/// A link opens in the system's browser, or does what [`Self::on_link`] says.
/// Links can be reached with Tab and followed with Enter.
#[derive(Clone)]
pub struct RichText {
    spans: Arc<Vec<TextSpan>>,
    font_size: f32,
    weight: FontWeight,
    color: AdaptiveColor,
    line_limit: Option<usize>,
    alignment: TextAlignment,
    heading_level: Option<u8>,
    on_link: Option<LinkAction>,
}

impl RichText {
    /// Create a rich text that starts with one piece.
    pub fn new(first: impl Into<TextSpan>) -> Self {
        Self::from_spans([first])
    }

    /// Create a rich text from its pieces.
    pub fn from_spans(spans: impl IntoIterator<Item = impl Into<TextSpan>>) -> Self {
        Self {
            spans: Arc::new(spans.into_iter().map(Into::into).collect()),
            font_size: TextStyle::Body.font_size(),
            weight: FontWeight::Regular,
            color: SystemColor::Text.into(),
            line_limit: None,
            alignment: TextAlignment::Leading,
            heading_level: None,
            on_link: None,
        }
    }

    /// Create a rich text from the inline part of Markdown: `**bold**`,
    /// `*italic*`, `` `code` ``, `~~struck~~`, `[text](address)` and
    /// `<https://address>`.
    ///
    /// Markers that make no sense stay in the text. Headings, lists and other
    /// blocks are not recognized, and line breaks are kept.
    pub fn markdown(source: impl AsRef<str>) -> Self {
        Self::from_spans(markdown::parse(source.as_ref(), &Default::default()))
    }

    /// Append text that looks like the whole.
    pub fn text(self, text: impl Into<String>) -> Self {
        self.span(TextSpan::new(text))
    }

    /// Append a piece.
    pub fn span(mut self, span: impl Into<TextSpan>) -> Self {
        Arc::make_mut(&mut self.spans).push(span.into());
        self
    }

    /// Apply a semantic type size. Assistive technology announces titles and
    /// headlines as headings.
    pub fn text_style(mut self, style: TextStyle) -> Self {
        self.font_size = style.font_size();
        self.heading_level = style.heading_level();
        self
    }

    /// Have assistive technology announce the text as a heading.
    pub(crate) fn heading(mut self, level: u8) -> Self {
        self.heading_level = Some(level);
        self
    }

    /// Set the font size in logical pixels.
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    /// Set how heavy the strokes are where a piece does not say it.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    /// Set the text color where a piece does not say it.
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = color.into();
        self
    }

    /// Apply a semantic foreground tone of the palette around the text.
    pub fn tone(self, tone: TextTone) -> Self {
        self.color(tone)
    }

    /// How many lines the text may take: `None` (the default) for as many as
    /// it needs.
    pub fn line_limit(mut self, lines: Option<usize>) -> Self {
        self.line_limit = lines;
        self
    }

    /// Which side the lines line up on.
    pub fn alignment(mut self, alignment: TextAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Decide what happens when a link is followed, instead of opening its
    /// address in the browser. The callback gets the address.
    pub fn on_link(mut self, action: impl Fn(&str) + 'static) -> Self {
        self.on_link = Some(Rc::new(action));
        self
    }

    /// The pieces of the text.
    pub fn spans(&self) -> &[TextSpan] {
        &self.spans
    }

    /// The text without its looks.
    pub fn content(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn links(&self) -> Vec<Box<dyn View>> {
        links(&self.spans)
            .into_iter()
            .map(|(address, spans)| {
                Box::new(LinkArea {
                    address: address.into(),
                    label: self.spans[spans]
                        .iter()
                        .map(|span| span.text.as_str())
                        .collect(),
                    action: self.on_link.clone(),
                }) as Box<dyn View>
            })
            .collect()
    }
}

/// The links of a text. Neighboring pieces with one address are one link.
fn links(spans: &[TextSpan]) -> Vec<(&str, core::ops::Range<usize>)> {
    let mut links: Vec<(&str, core::ops::Range<usize>)> = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        let Some(address) = span.link.as_deref() else {
            continue;
        };
        match links.last_mut() {
            Some((last, range)) if *last == address && range.end == index => range.end += 1,
            _ => links.push((address, index..index + 1)),
        }
    }
    links
}

fn link_color(palette: &ColorPalette) -> Color {
    match palette.scheme() {
        ColorScheme::Light => palette.blue().dark,
        ColorScheme::Dark => palette.blue().light,
    }
}

impl View for RichText {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| RichTextRenderObject {
                text: view.clone(),
                enabled: IsEnabled::current(),
                layout: Layout::default(),
                size: Size::ZERO,
                selecting: TextSelectionEnabled::current()
                    .then(|| Box::new(Selecting::new(&view.content()))),
            },
            RichTextRenderObject::follow,
            Self::links,
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct RichTextRenderObject {
    text: RichText,
    enabled: bool,
    layout: Layout,
    size: Size,
    selecting: Option<Box<Selecting>>,
}

impl SelectableText for RichTextRenderObject {
    fn selecting(&self) -> Option<&Selecting> {
        self.selecting.as_deref()
    }

    fn selecting_mut(&mut self) -> Option<&mut Selecting> {
        self.selecting.as_deref_mut()
    }

    fn selection_lines(&self) -> Vec<SelectionLine> {
        self.layout.selection_lines(&self.text.content())
    }
}

impl RichTextRenderObject {
    fn follow(&mut self, view: &RichText) -> UpdateResult {
        let enabled = IsEnabled::current();
        let old = &self.text;
        let same_spans = Arc::ptr_eq(&old.spans, &view.spans) || old.spans == view.spans;
        let same_layout = same_spans
            && old.font_size == view.font_size
            && old.weight == view.weight
            && old.line_limit == view.line_limit
            && old.alignment == view.alignment;
        let same = same_layout
            && self.enabled == enabled
            && old.color == view.color
            && old.heading_level == view.heading_level;
        let selectable = TextSelectionEnabled::current();
        if same && selectable == self.selecting.is_some() {
            return UpdateResult::NoChange;
        }
        if !same_layout {
            self.layout = Layout::default();
        }
        self.text = view.clone();
        self.enabled = enabled;
        if !selectable {
            self.selecting = None;
        } else if let Some(selecting) = &mut self.selecting {
            if !same_spans {
                selecting.set_content(&view.content());
            }
        } else {
            self.selecting = Some(Box::new(Selecting::new(&view.content())));
        }
        UpdateResult::Updated
    }

    fn color(&self, span: &TextSpan, palette: &ColorPalette) -> Color {
        if span.link.is_some() {
            if !self.enabled {
                return palette.text_tertiary();
            }
            return span
                .color
                .map_or_else(|| link_color(palette), AdaptiveColor::current);
        }
        span.color.unwrap_or(self.text.color).current()
    }
}

impl RenderObject for RichTextRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    // It is never larger than its words, whatever it is offered.
    fn hugs_content(&self, _: &[Box<dyn Element>]) -> (bool, bool) {
        (true, true)
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let size = self.layout.fit(&self.text, constraints.max_width.max(0.0));
        if let Some(selecting) = &mut self.selecting {
            selecting.layout_changed();
        }
        self.size = Size::new(size.width, size.height.min(constraints.max_height.max(0.0)));
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let size = self.layout(constraints);
        if children.is_empty() {
            return size;
        }
        let areas = self.layout.link_areas(&self.text);
        for (child, mut lines) in children.iter_mut().zip(areas) {
            let bounds = lines
                .iter()
                .copied()
                .reduce(layout::around)
                .unwrap_or(Rect::zero());
            for line in &mut lines {
                line.origin.x -= bounds.origin.x;
                line.origin.y -= bounds.origin.y;
            }
            if let Some(link) = child
                .render_object_mut()
                .and_then(|object| object.as_any_mut().downcast_mut::<LinkRenderObject>())
            {
                link.set_lines(lines);
            }
            child.layout(LayoutConstraints::tight(
                bounds.size.width,
                bounds.size.height,
            ));
            child.set_position(bounds.origin);
        }
        size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) {
        if self.size.width <= 0.0 || self.size.height <= 0.0 {
            return;
        }
        let outsets = self.paint_outsets();
        ctx.push_clip(Rect::from_xywh(
            origin.x - outsets.left,
            origin.y,
            self.size.width + outsets.left + outsets.right,
            self.size.height,
        ));
        let palette = ColorPalette::current();
        let spans = &self.text.spans;
        for line in self.layout.lines() {
            let top = origin.y + line.top;
            // Backgrounds first: they reach below the letters next to them.
            let mut fragments = line.fragments.iter().peekable();
            while let Some(first) = fragments.next() {
                let background = |index: usize| {
                    let span: &TextSpan = &spans[index];
                    let code = palette.text_primary().with_opacity(0.08);
                    (span.background.map(AdaptiveColor::current)).or(span.code.then_some(code))
                };
                let Some(color) = background(first.span) else {
                    continue;
                };
                let mut right = first.x + first.width;
                while let Some(next) = fragments.next_if(|next| {
                    background(next.span) == Some(color)
                        && (next.rise, next.height) == (first.rise, first.height)
                }) {
                    right = next.x + next.width;
                }
                ctx.fill_rounded_rect(
                    Rect::from_xywh(
                        origin.x + line.left + first.x - BACKGROUND_OUTSET,
                        top + line.baseline - first.rise,
                        right - first.x + 2.0 * BACKGROUND_OUTSET,
                        first.height,
                    ),
                    3.0,
                    color,
                );
            }
        }
        (self as &dyn SelectableText).paint_selection(ctx, origin);
        for line in self.layout.lines() {
            let top = origin.y + line.top;
            for fragment in &line.fragments {
                let span = &spans[fragment.span];
                let color = self.color(span, &palette);
                let x = origin.x + line.left + fragment.x;
                let point = Point::new(x, top + line.baseline - fragment.ascent);
                match &fragment.font_stack {
                    None => ctx.draw_text(point, fragment.text.clone(), color, fragment.font_size),
                    Some(stack) => ctx.draw_text_with_font_stack(
                        point,
                        fragment.text.clone(),
                        color,
                        fragment.font_size,
                        Arc::clone(stack),
                    ),
                }
                let thickness = libm::roundf(fragment.font_size / 14.0).max(1.0);
                let mut rule = |y: f32| {
                    // On whole pixels, so that a thin line is not blurred.
                    let y = libm::roundf(y);
                    ctx.fill_rect(Rect::from_xywh(x, y, fragment.width, thickness), color);
                };
                let baseline = top + line.baseline;
                if span.underline.unwrap_or(span.link.is_some()) {
                    rule(baseline + (fragment.font_size * 0.1).max(1.0));
                }
                if span.strikethrough {
                    rule(baseline - fragment.font_size * 0.3);
                }
            }
        }
        ctx.pop_clip();
    }

    /// Slanted letters lean out of their advance, and backgrounds have a rim.
    fn paint_outsets(&self) -> EdgeInsets {
        let lean = libm::ceilf(self.layout.largest_italic() * 0.2);
        EdgeInsets::new(BACKGROUND_OUTSET, 0.0, lean.max(BACKGROUND_OUTSET), 0.0)
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let mut properties = AccessibilityProperties::new(match self.text.heading_level {
            Some(_) => AccessibilityRole::Heading,
            None => AccessibilityRole::Text,
        })
        .label(self.text.content());
        properties.heading_level = self.text.heading_level.unwrap_or(0);
        Some(properties.into())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

const BACKGROUND_OUTSET: f32 = 2.0;

impl RichText {
    fn font_size_of(&self, span: &TextSpan) -> f32 {
        span.font_size.unwrap_or(self.font_size)
    }

    fn variant_of(&self, span: &TextSpan) -> FontVariant {
        FontVariant {
            weight: span.weight.unwrap_or(self.weight),
            italic: span.italic,
            monospaced: span.monospaced,
            monospaced_digits: span.monospaced_digits,
        }
    }
}
