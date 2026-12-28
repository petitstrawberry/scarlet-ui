//! Layout computation for the multi-line text view.

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;

use hashbrown::HashMap;
use unicode_segmentation::UnicodeSegmentation;

use super::{BORDER_WIDTH, TextDocument, TextPosition, TextViewScroll, WrapMode};
use crate::color::Color;
use crate::geometry::{Point, Rect, Size};
use crate::graphics;
use crate::renderer::PaintContext;

const GUTTER_PADDING: f32 = 12.0;
const MIN_LINE_NUMBER_DIGITS: usize = 4;
const DEFAULT_TAB_WIDTH: usize = 4;
/// Edits of more lines than this are laid out with the whole document.
const MAX_EDITED_LINES: usize = 256;

/// Computed layout for a TextView render object.
#[derive(Clone, Debug)]
pub struct TextViewLayout {
    /// Height of one visual text row in logical pixels.
    pub line_height: f32,
    /// Width of the scrollable text content in logical pixels.
    pub content_width: f32,
    /// Height of the scrollable text content in logical pixels.
    pub content_height: f32,
    /// Widest measured visual line.
    pub max_line_width: f32,
    /// Width reserved for the line-number gutter.
    pub gutter_width: f32,
    /// Range of visual lines intersecting the viewport.
    pub visible_lines: Range<usize>,
    /// Visual line fragments used by paint and hit testing.
    pub visual_lines: Vec<VisualLine>,
    pub(crate) font_size: f32,
    pub(crate) padding: f32,
    pub(crate) viewport_width: f32,
    pub(crate) viewport_height: f32,
    pub(crate) text_origin_x: f32,
    pub(crate) scroll: TextViewScroll,
    pub(super) document: TextDocument,
    pub(super) inlay_hints: Vec<super::TextInlayHint>,
    pub(super) inlay_carets: Vec<(usize, usize, f32)>,
    wrap_mode: WrapMode,
    size: Size,
    show_line_numbers: bool,
    font_revision: usize,
    font_stack: Option<Arc<graphics::FontStack>>,
    // Only lines in the current document are retained. Entries use line-relative
    // byte offsets, so inserting a line does not invalidate the following lines.
    measured_lines: MeasuredLines,
}

type MeasuredLines = HashMap<Arc<str>, MeasuredLine>;

/// The fragments of a line, and how many lines of the document are like it.
#[derive(Clone, Debug)]
struct MeasuredLine {
    fragments: Arc<Vec<VisualLine>>,
    uses: usize,
}

/// Where the measurements of one logical line, without its ending, come from.
enum LineSource {
    Measured(Arc<str>, Arc<Vec<VisualLine>>),
    New(Arc<str>),
}

/// Pair every line's start byte with its previous measurement, if there is one,
/// and return the text of the other lines for font fallback discovery.
fn line_sources(
    document: &TextDocument,
    previous: Option<&TextViewLayout>,
) -> (Vec<(usize, LineSource)>, String) {
    let mut sources = Vec::with_capacity(document.line_count());
    let mut unmeasured = String::new();
    document.for_each_line(|range, line| {
        let display = strip_line_ending(line);
        let source = match previous.and_then(|old| old.measured_lines.get_key_value(display)) {
            Some((display, measured)) => {
                LineSource::Measured(Arc::clone(display), Arc::clone(&measured.fragments))
            }
            None => {
                unmeasured.push_str(display);
                LineSource::New(Arc::from(display))
            }
        };
        sources.push((range.start, source));
    });
    (sources, unmeasured)
}

/// A measured visual line fragment.
#[derive(Clone, Debug)]
pub struct VisualLine {
    /// Zero-based logical document line index.
    pub logical_line: usize,
    /// Absolute UTF-8 byte range covered by this visual fragment in the original document.
    ///
    /// The stored display text expands tabs to spaces for measurement and rendering, so this range
    /// can differ from `text.len()` when the source document contains tab characters.
    pub text_range: Range<usize>,
    /// X origin in widget-local coordinates after scroll is applied.
    pub x: f32,
    /// Y origin in widget-local coordinates after scroll is applied.
    pub y: f32,
    /// Measured text width in logical pixels.
    pub width: f32,
    // Shared by every layout containing the same line, unlike the positions.
    text: Arc<str>,
    pub(super) document_to_display_offsets: Arc<[usize]>,
    prefix_widths: Arc<[f32]>,
    /// Bytes from the start of `text_range` with their advances.
    pub(super) caret_stops: Arc<[(usize, f32)]>,
    pub(super) inlay_spans: Vec<(Range<usize>, Color)>,
}

impl TextViewLayout {
    /// Available text area after padding and the line-number gutter.
    pub fn viewport_size(&self) -> Size {
        Size::new(self.viewport_width, self.viewport_height)
    }

    /// Compute all visual line metrics for a text view.
    ///
    /// # Arguments
    ///
    /// * `document` - Text document to measure.
    /// * `font_size` - Text font size in logical pixels.
    /// * `padding` - Uniform widget padding.
    /// * `wrap_mode` - Wrapping mode used for visual lines.
    /// * `size` - Laid-out widget size.
    /// * `scroll` - Current scroll offset.
    /// * `show_line_numbers` - Whether to reserve gutter space.
    ///
    /// # Returns
    ///
    /// Computed text view layout data.
    pub fn compute(
        document: &TextDocument,
        font_size: f32,
        padding: f32,
        wrap_mode: WrapMode,
        size: Size,
        scroll: TextViewScroll,
        show_line_numbers: bool,
    ) -> Self {
        Self::compute_with_font_stack(
            document,
            font_size,
            padding,
            wrap_mode,
            size,
            scroll,
            show_line_numbers,
            None,
        )
    }

    pub(crate) fn compute_with_font_stack(
        document: &TextDocument,
        font_size: f32,
        padding: f32,
        wrap_mode: WrapMode,
        size: Size,
        scroll: TextViewScroll,
        show_line_numbers: bool,
        font_stack: Option<&Arc<graphics::FontStack>>,
    ) -> Self {
        Self::compute_reusing(
            document,
            font_size,
            padding,
            wrap_mode,
            size,
            scroll,
            show_line_numbers,
            font_stack,
            None,
        )
    }

    pub(super) fn compute_reusing(
        document: &TextDocument,
        font_size: f32,
        padding: f32,
        wrap_mode: WrapMode,
        size: Size,
        scroll: TextViewScroll,
        show_line_numbers: bool,
        font_stack: Option<&Arc<graphics::FontStack>>,
        previous: Option<&Self>,
    ) -> Self {
        let line_height = match font_stack {
            Some(stack) => graphics::line_height_sized_with_font_stack(font_size, stack),
            None => graphics::line_height_sized(font_size),
        }
        .max(1) as f32;
        let gutter_width = if show_line_numbers {
            let digits = line_number_digits(document);
            // Reserve a stable column before editing begins. Measuring the
            // current line count also jitters with proportional digits (11/88).
            let digit_width = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
                .into_iter()
                .map(|digit| match font_stack {
                    Some(stack) => {
                        graphics::measure_text_sized_with_font_stack(digit, font_size, stack).0
                    }
                    None => graphics::measure_text_sized(digit, font_size).0,
                })
                .max()
                .unwrap_or(0);
            digit_width as f32 * digits as f32 + GUTTER_PADDING
        } else {
            0.0
        };
        let text_origin_x = padding + gutter_width;
        let viewport_width = (size.width - padding * 2.0 - gutter_width).max(1.0);
        let viewport_height = (size.height - padding * 2.0).max(1.0);
        // Gutter measurement can discover fallback fonts too. Compare font
        // revisions after that work so glyph and cached caret widths agree.
        let mut previous = previous.filter(|old| {
            old.font_size == font_size
                && old.wrap_mode == wrap_mode
                && (wrap_mode == WrapMode::None || old.viewport_width == viewport_width)
                && old.font_stack.is_some() == font_stack.is_some()
                && old.font_revision
                    == font_stack.map_or_else(graphics::text_font_revision, |s| s.cache_id())
        });
        let (mut sources, unmeasured) = line_sources(document, previous);
        let mut measure = match font_stack {
            Some(stack) => graphics::TextMeasure::with_font_stack(font_size, stack),
            // The current fonts already cover every line measured with them.
            None => graphics::TextMeasure::new(&unmeasured, font_size),
        };
        if previous.is_some_and(|old| old.font_revision != measure.font_revision()) {
            // New text needed another fallback. Measure everything with it.
            previous = None;
            let all;
            (sources, all) = line_sources(document, previous);
            measure = graphics::TextMeasure::new(&all, font_size);
        }
        let mut visual_lines = Vec::with_capacity(sources.len().max(1));
        let mut measured_lines: MeasuredLines = HashMap::with_capacity(sources.len());

        if sources.is_empty() {
            visual_lines.push(VisualLine::new(
                0,
                0..0,
                String::new(),
                text_origin_x - scroll.x,
                padding,
                0.0,
                alloc::vec![0],
                &measure,
            ));
        }
        for (logical_line, (start, source)) in sources.into_iter().enumerate() {
            let (display, measured) = match source {
                LineSource::Measured(display, measured) => (display, measured),
                LineSource::New(display) => {
                    let measured = measured_lines.get(&display).map_or_else(
                        || measure_line(&display, wrap_mode, padding, viewport_width, &measure),
                        |line| Arc::clone(&line.fragments),
                    );
                    (display, measured)
                }
            };
            for fragment in measured.iter() {
                visual_lines.push(fragment.placed(logical_line, start, text_origin_x - scroll.x));
            }
            keep_measured(&mut measured_lines, display, measured);
        }

        for (index, line) in visual_lines.iter_mut().enumerate() {
            line.y = padding + index as f32 * line_height - scroll.y;
        }

        let max_line_width = visual_lines
            .iter()
            .map(|line| line.width)
            .fold(0.0, f32::max);
        let content_width = match wrap_mode {
            WrapMode::None => max_line_width,
            WrapMode::Soft | WrapMode::Code | WrapMode::CodeAnywhere => viewport_width,
        };
        let content_height = visual_lines.len() as f32 * line_height;
        let clip_scroll_y = scroll.y - padding + BORDER_WIDTH;
        let clip_height = (size.height - BORDER_WIDTH * 2.0).max(1.0);
        let visible_lines =
            visible_range(clip_scroll_y, clip_height, line_height, visual_lines.len());

        Self {
            measured_lines,
            line_height,
            content_width,
            content_height,
            max_line_width,
            gutter_width,
            visible_lines,
            visual_lines,
            font_size,
            padding,
            viewport_width,
            viewport_height,
            text_origin_x,
            scroll,
            document: document.clone(),
            inlay_hints: Vec::new(),
            inlay_carets: Vec::new(),
            wrap_mode,
            size,
            show_line_numbers,
            font_revision: measure.font_revision(),
            font_stack: font_stack.cloned(),
        }
    }

    /// Take over an edit of the document by laying out only the lines that it
    /// touches. Everything else about the layout has to be as before. Return
    /// `false`, with nothing changed, if all lines have to be looked at.
    pub(super) fn apply_edit(&mut self, document: &TextDocument) -> bool {
        if document.is_empty()
            || self.document.is_empty()
            || !self.inlay_hints.is_empty()
            || (self.show_line_numbers
                && line_number_digits(document) != line_number_digits(&self.document))
        {
            return false;
        }
        let (prefix, suffix) = self.document.common_ends(document);
        let first = document.line_index_at_byte(prefix);
        let old_last = self
            .document
            .line_index_at_byte(self.document.len() - suffix);
        let new_last = document.line_index_at_byte(document.len() - suffix);
        if (old_last - first).max(new_last - first) >= MAX_EDITED_LINES {
            return false;
        }

        let mut unmeasured = String::new();
        let mut sources = Vec::with_capacity(new_last - first + 1);
        for index in first..=new_last {
            let text = document.line_text(index).unwrap_or_default();
            let display = strip_line_ending(&text);
            if !self.measured_lines.contains_key(display) {
                unmeasured.push_str(display);
            }
            let start = document.line_range(index).map_or(0, |range| range.start);
            sources.push((start, Arc::<str>::from(display)));
        }
        let measure = match &self.font_stack {
            Some(stack) => graphics::TextMeasure::with_font_stack(self.font_size, stack),
            None => graphics::TextMeasure::new(&unmeasured, self.font_size),
        };
        if measure.font_revision() != self.font_revision {
            return false;
        }

        let mut added = Vec::with_capacity(sources.len());
        for (index, (start, display)) in sources.into_iter().enumerate() {
            let fragments = self.measured_lines.get(&display).map_or_else(
                || {
                    measure_line(
                        &display,
                        self.wrap_mode,
                        self.padding,
                        self.viewport_width,
                        &measure,
                    )
                },
                |line| Arc::clone(&line.fragments),
            );
            let x = self.text_origin_x - self.scroll.x;
            added.extend(
                fragments
                    .iter()
                    .map(|fragment| fragment.placed(first + index, start, x)),
            );
            keep_measured(&mut self.measured_lines, display, fragments);
        }
        for index in first..=old_last {
            let text = self.document.line_text(index).unwrap_or_default();
            let display = strip_line_ending(&text);
            if let Some(line) = self.measured_lines.get_mut(display) {
                line.uses -= 1;
                if line.uses == 0 {
                    self.measured_lines.remove(display);
                }
            }
        }

        let lines = &mut self.visual_lines;
        let rows = lines.partition_point(|line| line.logical_line < first)
            ..lines.partition_point(|line| line.logical_line <= old_last);
        let widest = |lines: &[VisualLine]| lines.iter().map(|line| line.width).fold(0.0, f32::max);
        let (removed_width, added_width) = (widest(&lines[rows.clone()]), widest(&added));
        let added_end = rows.start + added.len();
        lines.splice(rows.clone(), added);
        for (index, line) in lines.iter_mut().enumerate().skip(rows.start) {
            line.y = self.padding + index as f32 * self.line_height - self.scroll.y;
        }
        let (old_len, new_len) = (self.document.len(), document.len());
        for line in &mut lines[added_end..] {
            line.logical_line = line.logical_line - old_last + new_last;
            line.text_range =
                line.text_range.start + new_len - old_len..line.text_range.end + new_len - old_len;
        }
        self.max_line_width = if added_width >= self.max_line_width {
            added_width
        } else if removed_width >= self.max_line_width {
            widest(lines)
        } else {
            self.max_line_width
        };
        if self.wrap_mode == WrapMode::None {
            self.content_width = self.max_line_width;
        }
        self.content_height = lines.len() as f32 * self.line_height;
        self.visible_lines = visible_range(
            self.scroll.y - self.padding + BORDER_WIDTH,
            (self.size.height - BORDER_WIDTH * 2.0).max(1.0),
            self.line_height,
            lines.len(),
        );
        self.document = document.clone();
        true
    }

    pub(crate) fn measure_text(&self, text: &str) -> (u32, u32) {
        match &self.font_stack {
            Some(stack) => {
                graphics::measure_text_sized_with_font_stack(text, self.font_size, stack)
            }
            None => graphics::measure_text_sized(text, self.font_size),
        }
    }

    pub(crate) fn draw_text(
        &self,
        ctx: &mut PaintContext,
        position: Point,
        text: impl Into<String>,
        color: Color,
    ) {
        match &self.font_stack {
            Some(stack) => ctx.draw_text_with_font_stack(
                position,
                text,
                color,
                self.font_size,
                Arc::clone(stack),
            ),
            None => ctx.draw_text(position, text, color, self.font_size),
        }
    }

    /// Reuse measured text unless a layout input actually changed. Scrolling
    /// changes coordinates and the visible range, never glyph measurement.
    pub(crate) fn matches(
        &self,
        document: &TextDocument,
        font_size: f32,
        padding: f32,
        wrap_mode: WrapMode,
        size: Size,
        show_line_numbers: bool,
    ) -> bool {
        self.matches_with_font_stack(
            document,
            font_size,
            padding,
            wrap_mode,
            size,
            show_line_numbers,
            None,
        )
    }

    pub(crate) fn matches_with_font_stack(
        &self,
        document: &TextDocument,
        font_size: f32,
        padding: f32,
        wrap_mode: WrapMode,
        size: Size,
        show_line_numbers: bool,
        font_stack: Option<&Arc<graphics::FontStack>>,
    ) -> bool {
        self.document.same_revision(document)
            && self.font_size == font_size
            && self.padding == padding
            && self.wrap_mode == wrap_mode
            && (wrap_mode == WrapMode::None || self.size.width == size.width)
            && self.show_line_numbers == show_line_numbers
            && self.font_stack.is_some() == font_stack.is_some()
            && self.font_revision
                == font_stack.map_or_else(graphics::text_font_revision, |stack| stack.cache_id())
    }

    pub(crate) fn set_viewport(&mut self, size: Size) {
        if self.size == size {
            return;
        }
        self.size = size;
        self.viewport_width = (size.width - self.padding * 2.0 - self.gutter_width).max(1.0);
        self.viewport_height = (size.height - self.padding * 2.0).max(1.0);
        if self.wrap_mode != WrapMode::None {
            self.content_width = self.viewport_width;
        }
        self.visible_lines = visible_range(
            self.scroll.y - self.padding + BORDER_WIDTH,
            (size.height - BORDER_WIDTH * 2.0).max(1.0),
            self.line_height,
            self.visual_lines.len(),
        );
    }

    pub(crate) fn set_scroll(&mut self, requested: TextViewScroll) -> TextViewScroll {
        let scroll = self.clamp_scroll(requested);
        if scroll != self.scroll {
            for (index, line) in self.visual_lines.iter_mut().enumerate() {
                line.x += self.scroll.x - scroll.x;
                line.y = self.padding + index as f32 * self.line_height - scroll.y;
            }
            self.scroll = scroll;
            self.visible_lines = visible_range(
                scroll.y - self.padding + BORDER_WIDTH,
                (self.size.height - BORDER_WIDTH * 2.0).max(1.0),
                self.line_height,
                self.visual_lines.len(),
            );
        }
        scroll
    }

    /// Convert a widget-local point to a text position.
    ///
    /// # Arguments
    ///
    /// * `point` - Point in widget-local coordinates.
    ///
    /// # Returns
    ///
    /// The closest UTF-8 byte text position, or `None` outside the widget content.
    pub fn hit_test(&self, point: Point) -> Option<TextPosition> {
        if point.x < self.text_origin_x || point.y < self.padding {
            return None;
        }
        let visual_index = ((point.y + self.scroll.y - self.padding) / self.line_height) as usize;
        let line = self.visual_lines.get(visual_index)?;
        let local_x = (point.x - line.x).max(0.0);
        Some(TextPosition::new(byte_for_x(line, local_x)))
    }

    /// Resolve a captured selection drag to the nearest document position.
    /// Unlike normal pointer hits, empty space below the last line maps to EOF.
    pub(crate) fn hit_test_clamped(&self, point: Point) -> Option<TextPosition> {
        let last = self.visual_lines.len().checked_sub(1)?;
        let index = libm::floorf((point.y + self.scroll.y - self.padding) / self.line_height)
            .max(0.0) as usize;
        if index > last {
            return Some(TextPosition::new(self.visual_lines[last].text_range.end));
        }
        let line = &self.visual_lines[index];
        Some(TextPosition::new(byte_for_x(
            line,
            (point.x - line.x).max(0.0),
        )))
    }

    /// Compute the caret rectangle for a text position.
    ///
    /// # Arguments
    ///
    /// * `position` - Text position to locate.
    /// * `document` - Source document used to clamp the byte offset.
    ///
    /// # Returns
    ///
    /// A widget-local caret rectangle.
    pub fn cursor_rect(&self, position: TextPosition, document: &TextDocument) -> Rect {
        let byte = position.byte.min(document.len());
        if let Ok(index) = self
            .inlay_carets
            .binary_search_by_key(&byte, |entry| entry.0)
        {
            let (_, row, advance) = self.inlay_carets[index];
            let line = &self.visual_lines[row];
            return Rect::from_xywh(line.x + advance, line.y, 1.0, self.line_height);
        }
        let line_index = self
            .visual_lines
            .partition_point(|line| line.text_range.end < byte)
            .min(self.visual_lines.len().saturating_sub(1));
        let line = &self.visual_lines[line_index];
        let x = line.x + line.width_to_byte(byte);
        Rect::from_xywh(x, line.y, 1.0, self.line_height)
    }

    /// Return which logical line contains a byte offset.
    ///
    /// # Arguments
    ///
    /// * `byte_offset` - Absolute document byte offset.
    ///
    /// # Returns
    ///
    /// Zero-based logical line index.
    pub fn line_index_at_byte(&self, byte_offset: usize) -> usize {
        let index = self
            .visual_lines
            .partition_point(|line| line.text_range.end < byte_offset)
            .min(self.visual_lines.len().saturating_sub(1));
        self.visual_lines
            .get(index)
            .map(|line| line.logical_line)
            .unwrap_or(0)
    }

    /// Resolve a byte offset on a specific visual line at a given x position.
    ///
    /// Unlike [`hit_test`](Self::hit_test), this bypasses y-to-index
    /// conversion entirely, avoiding floating-point precision errors at line
    /// boundaries.
    ///
    /// # Arguments
    ///
    /// * `line_index` - Visual line index.
    /// * `x` - Widget-local x coordinate.
    ///
    /// # Returns
    ///
    /// The closest document byte offset, or `None` if the index is out of
    /// bounds.
    pub(crate) fn byte_at_line_x(&self, line_index: usize, x: f32) -> Option<usize> {
        let line = self.visual_lines.get(line_index)?;
        let local_x = (x - line.x).max(0.0);
        Some(byte_for_x(line, local_x))
    }

    /// Clamp a scroll offset to the measured content bounds.
    ///
    /// # Arguments
    ///
    /// * `scroll` - Requested scroll offset.
    ///
    /// # Returns
    ///
    /// Scroll offset constrained to valid horizontal and vertical ranges.
    pub fn clamp_scroll(&self, scroll: TextViewScroll) -> TextViewScroll {
        TextViewScroll {
            x: scroll
                .x
                .clamp(0.0, (self.content_width - self.viewport_width).max(0.0)),
            y: scroll
                .y
                .clamp(0.0, (self.content_height - self.viewport_height).max(0.0)),
        }
    }
}

impl VisualLine {
    /// Display text for this fragment, with tabs expanded for painting.
    pub fn display_text(&self) -> &str {
        &self.text
    }

    /// Map a display-text byte boundary back to the original document.
    pub fn source_byte_at_display_byte(&self, byte: usize) -> usize {
        self.document_byte_for_display_byte(byte.min(self.text.len()))
    }

    /// Horizontal advance at a display-text byte boundary, relative to this fragment.
    pub fn display_advance(&self, byte: usize) -> f32 {
        self.width_to_display_byte(byte.min(self.text.len()))
    }

    fn new(
        logical_line: usize,
        text_range: Range<usize>,
        text: String,
        x: f32,
        y: f32,
        width: f32,
        document_to_display_offsets: Vec<usize>,
        measure: &graphics::TextMeasure,
    ) -> Self {
        let prefix_widths = measure
            .prefix_widths(&text)
            .into_iter()
            .map(graphics::TextMeasure::rounded_width)
            .collect();
        let mut line = Self {
            logical_line,
            text_range,
            x,
            y,
            width,
            text: text.into(),
            document_to_display_offsets: document_to_display_offsets.into(),
            prefix_widths,
            caret_stops: Arc::from([]),
            inlay_spans: Vec::new(),
        };
        line.width = *line.prefix_widths.last().unwrap_or(&0.0);
        line.caret_stops = core::iter::once((0, 0.0))
            .chain(line.text.grapheme_indices(true).map(|(offset, grapheme)| {
                let end = offset + grapheme.len();
                (
                    line.document_byte_for_display_byte(end) - line.text_range.start,
                    line.prefix_widths[end],
                )
            }))
            .collect();
        line
    }

    /// A measured fragment as a part of the given logical line.
    fn placed(&self, logical_line: usize, start: usize, x: f32) -> Self {
        let mut line = self.clone();
        line.logical_line = logical_line;
        line.text_range = line.text_range.start + start..line.text_range.end + start;
        line.x += x;
        line
    }

    pub(crate) fn width_to_byte(&self, byte: usize) -> f32 {
        self.prefix_widths[self.display_byte_for_document_byte(byte)]
    }

    pub(crate) fn width_to_display_byte(&self, byte: usize) -> f32 {
        self.prefix_widths[byte]
    }

    /// Keep one neighboring scalar at each edge for glyph overhang. The clip
    /// removes its offscreen pixels; distant text never reaches the renderer.
    pub(crate) fn visible_display_range(&self, left: f32, right: f32) -> Range<usize> {
        let mut start = self
            .prefix_widths
            .partition_point(|width| *width < left)
            .saturating_sub(1)
            .min(self.text.len());
        while start > 0 && !self.text.is_char_boundary(start) {
            start -= 1;
        }
        if start > 0 {
            start -= 1;
            while !self.text.is_char_boundary(start) {
                start -= 1;
            }
        }
        let mut end = self
            .prefix_widths
            .partition_point(|width| *width <= right)
            .min(self.text.len());
        while end < self.text.len() && !self.text.is_char_boundary(end) {
            end += 1;
        }
        if end < self.text.len() {
            end += self.text[end..].chars().next().unwrap().len_utf8();
        }
        start..end
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn contains_byte(&self, byte: usize) -> bool {
        if self.text_range.is_empty() {
            byte == self.text_range.start
        } else {
            byte >= self.text_range.start && byte <= self.text_range.end
        }
    }

    pub(crate) fn display_byte_for_document_byte(&self, document_byte: usize) -> usize {
        let local = document_byte
            .saturating_sub(self.text_range.start)
            .min(self.text_range.end.saturating_sub(self.text_range.start));
        self.document_to_display_offsets
            .get(local)
            .copied()
            .unwrap_or(self.text.len())
            .min(self.text.len())
    }

    pub(crate) fn display_end_for_document_byte(&self, document_byte: usize) -> usize {
        let byte = self.display_byte_for_document_byte(document_byte);
        let local = document_byte
            .saturating_sub(self.text_range.start)
            .min(self.text_range.len());
        if local > 0
            && self.document_to_display_offsets[local - 1]
                == self.document_to_display_offsets[local]
            && byte < self.text.len()
        {
            byte + self.text[byte..].chars().next().unwrap().len_utf8()
        } else {
            byte
        }
    }

    fn document_byte_for_display_byte(&self, display_byte: usize) -> usize {
        let display_byte = display_byte.min(self.text.len());
        let local = self
            .document_to_display_offsets
            .partition_point(|offset| *offset < display_byte);
        self.text_range.start + local.min(self.text_range.end.saturating_sub(self.text_range.start))
    }
}

fn line_number_digits(document: &TextDocument) -> usize {
    let count = document.line_count().max(1);
    count.to_string().len().max(MIN_LINE_NUMBER_DIGITS)
}

fn keep_measured(lines: &mut MeasuredLines, text: Arc<str>, fragments: Arc<Vec<VisualLine>>) {
    let line = lines
        .entry(text)
        .or_insert(MeasuredLine { fragments, uses: 0 });
    line.uses += 1;
}

/// The fragments of a line, as if it were the first one of an unscrolled view.
fn measure_line(
    display: &str,
    wrap_mode: WrapMode,
    padding: f32,
    viewport_width: f32,
    measure: &graphics::TextMeasure,
) -> Arc<Vec<VisualLine>> {
    let mut fragments = Vec::new();
    match wrap_mode {
        WrapMode::None => push_visual_line(
            &mut fragments,
            0,
            0..display.len(),
            display.to_string(),
            0.0,
            padding,
            measure,
        ),
        WrapMode::Soft | WrapMode::Code | WrapMode::CodeAnywhere => push_wrapped_lines(
            &mut fragments,
            0,
            0,
            display,
            0.0,
            padding,
            viewport_width,
            matches!(wrap_mode, WrapMode::Code | WrapMode::CodeAnywhere),
            wrap_mode != WrapMode::CodeAnywhere,
            measure,
        ),
    }
    Arc::new(fragments)
}

fn push_visual_line(
    lines: &mut Vec<VisualLine>,
    logical_line: usize,
    range: Range<usize>,
    text: String,
    x: f32,
    y: f32,
    measure: &graphics::TextMeasure,
) {
    let (display_text, offsets) = expand_tabs_with_offsets(&text, DEFAULT_TAB_WIDTH);
    lines.push(VisualLine::new(
        logical_line,
        range,
        display_text,
        x,
        y,
        0.0,
        offsets,
        measure,
    ));
}

fn push_wrapped_lines(
    lines: &mut Vec<VisualLine>,
    logical_line: usize,
    line_start: usize,
    text: &str,
    x: f32,
    y: f32,
    max_width: f32,
    preserve_indent: bool,
    prefer_breaks: bool,
    measure: &graphics::TextMeasure,
) {
    if text.is_empty() {
        push_visual_line(
            lines,
            logical_line,
            line_start..line_start,
            String::new(),
            x,
            y,
            measure,
        );
        return;
    }
    // Use the same shaped advances as painting, including kerning and marks.
    let (display, offsets) = expand_tabs_with_offsets(text, DEFAULT_TAB_WIDTH);
    let widths = measure.prefix_widths(&display);
    let mut opportunities = unicode_linebreak::linebreaks(text).peekable();
    let graphemes: Vec<_> = text
        .grapheme_indices(true)
        .map(|(start, grapheme)| {
            let end = start + grapheme.len();
            while opportunities.peek().is_some_and(|(byte, _)| *byte < end) {
                opportunities.next();
            }
            let may_break = opportunities.peek().is_some_and(|(byte, _)| *byte == end);
            (
                start,
                end,
                may_break,
                widths[offsets[end]] - widths[offsets[start]],
            )
        })
        .collect();
    let indent_end = text
        .char_indices()
        .find(|(_, ch)| !matches!(ch, ' ' | '\t'))
        .map_or(text.len(), |(byte, _)| byte);
    let indent = if preserve_indent {
        widths[offsets[indent_end]]
    } else {
        0.0
    };
    // Deep indentation must not consume the continuation's entire viewport.
    let indent = if indent < max_width * 0.5 {
        indent
    } else {
        0.0
    };
    let mut start = 0;
    while start < graphemes.len() {
        let mut end = start;
        let continuation_indent = if start == 0 { 0.0 } else { indent };
        let available = (max_width - continuation_indent).max(1.0);
        let mut last_break = None;
        let mut advance = 0.0;
        while end < graphemes.len() {
            advance += graphemes[end].3;
            if graphics::TextMeasure::rounded_width(advance) > available && end > start {
                end = last_break.unwrap_or(end);
                break;
            }
            if prefer_breaks && graphemes[end].2 {
                last_break = Some(end + 1);
            }
            end += 1;
        }
        let byte_start = graphemes[start].0;
        let byte_end = graphemes[end - 1].1;
        push_visual_line(
            lines,
            logical_line,
            line_start + byte_start..line_start + byte_end,
            text[byte_start..byte_end].to_string(),
            x + continuation_indent,
            y,
            measure,
        );
        start = end;
    }
}

fn byte_for_x(line: &VisualLine, x: f32) -> usize {
    if x <= 0.0 {
        return line.text_range.start;
    }
    let mut left = 0;
    let mut right = line.caret_stops.len() - 1;
    while left < right {
        let middle = left + (right - left) / 2;
        let a = line.caret_stops[middle].1;
        let b = line.caret_stops[middle + 1].1;
        if x >= a + (b - a) * 0.5 {
            left = middle + 1;
        } else {
            right = middle;
        }
    }
    line.text_range.start + line.caret_stops[left].0
}

fn expand_tabs_with_offsets(text: &str, width: usize) -> (String, Vec<usize>) {
    let mut display_text = String::with_capacity(text.len());
    let mut offsets = alloc::vec![0usize; text.len() + 1];
    for (byte, character) in text.char_indices() {
        offsets[byte..byte + character.len_utf8()].fill(display_text.len());
        if character == '\t' {
            for _ in 0..width {
                display_text.push(' ');
            }
        } else {
            display_text.push(character);
        }
        offsets[byte + character.len_utf8()] = display_text.len();
    }
    (display_text, offsets)
}

fn visible_range(
    scroll_y: f32,
    viewport_height: f32,
    line_height: f32,
    line_count: usize,
) -> Range<usize> {
    if line_count == 0 {
        return 0..0;
    }
    let first = (libm::floorf(scroll_y / line_height).max(0.0) as usize).min(line_count);
    let end = libm::ceilf((scroll_y + viewport_height) / line_height)
        .max(first.saturating_add(1) as f32) as usize;
    first..end.min(line_count)
}

fn strip_line_ending(text: &str) -> &str {
    text.strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text)
}

#[cfg(test)]
mod reuse_tests {
    use super::super::TextInlayHint;
    use super::*;

    #[test]
    fn reused_lines_match_fresh_layout_after_edits_resizes_and_hint_changes() {
        let source = "fn main() {\r\n\tlet 名前 = \"👩‍💻 e\u{301}\";\n    unchanged_long_line_with_many_words_and_more_words();\n}\n";
        for mode in [
            WrapMode::None,
            WrapMode::Soft,
            WrapMode::Code,
            WrapMode::CodeAnywhere,
        ] {
            let mut previous = TextViewLayout::compute(
                &TextDocument::from_str(source),
                14.0,
                8.0,
                mode,
                Size::new(230.0, 180.0),
                TextViewScroll::default(),
                true,
            );
            for (text, width, font, hint) in [
                (alloc::format!("// inserted\n{source}"), 230.0, 14.0, false),
                (source.replace("名前", "name"), 230.0, 14.0, true),
                (source.into(), 170.0, 14.0, true),
                (source.into(), 170.0, 18.0, false),
                ("".into(), 170.0, 18.0, false),
            ] {
                let document = TextDocument::from_str(&text);
                let hints = if hint {
                    alloc::vec![TextInlayHint {
                        byte: text.find(" =").unwrap(),
                        label: ": &str".into(),
                        color: Color::BLACK
                    }]
                } else {
                    Vec::new()
                };
                let size = Size::new(width, 140.0);
                let scroll = TextViewScroll { x: 3.0, y: 12.0 };
                let reused = TextViewLayout::compute_with_inlay_hints_reusing(
                    &document,
                    font,
                    8.0,
                    mode,
                    size,
                    scroll,
                    true,
                    None,
                    &hints,
                    Some(&previous),
                );
                let fresh = TextViewLayout::compute_with_inlay_hints(
                    &document, font, 8.0, mode, size, scroll, true, None, &hints,
                );
                assert_eq!(
                    alloc::format!("{:?}", reused.visual_lines),
                    alloc::format!("{:?}", fresh.visual_lines)
                );
                assert_eq!(reused.inlay_carets, fresh.inlay_carets);
                assert_eq!(reused.content_height, fresh.content_height);
                assert_eq!(reused.content_width, fresh.content_width);
                assert_eq!(reused.visible_lines, fresh.visible_lines);
                previous = reused;
            }
        }
    }

    #[test]
    fn an_edit_needing_another_fallback_font_matches_a_fresh_layout() {
        let compute = |text: &str, previous: Option<&TextViewLayout>| {
            TextViewLayout::compute_reusing(
                &TextDocument::from_str(text),
                14.0,
                8.0,
                WrapMode::Soft,
                Size::new(230.0, 180.0),
                TextViewScroll::default(),
                true,
                None,
                previous,
            )
        };
        // Only the new line is checked for missing glyphs. Whether or not that
        // discovers a font, no line may keep the metrics of the older stack.
        let mut text = String::from("plain\nsecond line\n");
        let mut previous = compute(&text, None);
        for added in ["日本語", "עברית", "ไทย", "हिन्दी", "👩‍💻"] {
            text.push_str(added);
            text.push('\n');
            let reused = compute(&text, Some(&previous));
            let fresh = compute(&text, None);
            assert_eq!(
                alloc::format!("{:?}", reused.visual_lines),
                alloc::format!("{:?}", fresh.visual_lines)
            );
            previous = reused;
        }
    }

    #[test]
    fn unchanged_lines_reuse_measurements_without_retaining_removed_lines() {
        let old = TextViewLayout::compute(
            &TextDocument::from_str("removed\nunchanged\n"),
            14.0,
            8.0,
            WrapMode::None,
            Size::new(300.0, 100.0),
            TextViewScroll::default(),
            true,
        );
        let new = TextViewLayout::compute_reusing(
            &TextDocument::from_str("added\nunchanged\n"),
            14.0,
            8.0,
            WrapMode::None,
            Size::new(300.0, 100.0),
            TextViewScroll::default(),
            true,
            None,
            Some(&old),
        );
        assert!(Arc::ptr_eq(
            &old.measured_lines["unchanged"].fragments,
            &new.measured_lines["unchanged"].fragments
        ));
        assert!(!new.measured_lines.contains_key("removed"));
    }

    #[test]
    fn edits_in_place_match_a_fresh_layout() {
        let pieces = [
            "a",
            "wider words",
            "\n",
            "\r\n",
            "\r",
            "\n\n",
            "\t",
            "語",
            "👩\u{200d}💻",
            "\u{301}",
            "",
            " ",
            "one\ntwo\nthree\n",
        ];
        let mut seed = 11u32;
        let mut next = |limit: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize % limit
        };
        for (round, mode) in [
            WrapMode::None,
            WrapMode::Soft,
            WrapMode::Code,
            WrapMode::CodeAnywhere,
        ]
        .into_iter()
        .cycle()
        .take(8)
        .enumerate()
        {
            let compute = |document: &TextDocument| {
                TextViewLayout::compute(
                    document,
                    14.0,
                    8.0,
                    mode,
                    Size::new(130.0, 80.0),
                    TextViewScroll { x: 3.0, y: 12.0 },
                    round % 2 == 0,
                )
            };
            // Long enough for several chunks.
            let mut document =
                TextDocument::from_str(&"first line\n\tand another\r\n".repeat(round * 30 + 1));
            let mut layout = compute(&document);
            let mut in_place = 0;
            for step in 0..80 {
                let start = next(document.len() + 1);
                let end = start + if next(3) == 0 { next(40) } else { next(3) };
                let edited = document.replace(start..end, pieces[next(pieces.len())]).0;
                let fresh = compute(&edited);
                if layout.apply_edit(&edited) {
                    in_place += 1;
                } else {
                    layout = fresh.clone();
                }
                let state = |layout: &TextViewLayout| {
                    let mut measured: Vec<_> = layout
                        .measured_lines
                        .iter()
                        .map(|(text, line)| (text.clone(), line.uses))
                        .collect();
                    measured.sort();
                    alloc::format!(
                        "{:?} {:?} {:?} {:?} {:?}",
                        layout.visual_lines,
                        layout.visible_lines,
                        layout.max_line_width,
                        (layout.content_width, layout.content_height),
                        measured
                    )
                };
                assert!(
                    state(&layout) == state(&fresh),
                    "{mode:?}, step {step}: {:?}",
                    edited.as_str()
                );
                document = edited;
            }
            assert!(in_place > 60, "{in_place}");
        }
    }
}
