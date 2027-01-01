//! Text View - Displays text with styling options
//!
//! Text view renders text with configurable font size, color, and other styling.

use super::controls::steady::Room;
use super::text_fit::{self, FittedLine, Truncation, Wrapping};
use super::text_selection::{self, SelectableText, Selecting, SelectionLine, TextSelectionEnabled};
use crate::buffer::Buffer;
use crate::color::{AdaptiveColor, Color, ColorPalette, SystemColor};
use crate::element::LayoutConstraints;
use crate::element::{Element, RenderObject, RenderElement, UpdateResult};
use crate::environment::EnvironmentKey;
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::graphics::{self, FontStack, FontVariant, FontWeight};
use crate::renderer::PaintContext;
use crate::view::View;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::ops::Range;

/// Semantic type sizes for titles, content and supporting labels.
///
/// These roles only choose a logical size. They do not change the font family,
/// weight, rasterization, or the current text color. [`Text::font_size`] remains
/// available for custom sizes, and the last size-setting modifier wins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextStyle {
    /// Page or section title, 24 logical pixels.
    Title,
    /// A short heading above body content, 18 logical pixels.
    Headline,
    /// Ordinary reading text, 16 logical pixels. The default for [`Text`].
    #[default]
    Body,
    /// Compact descriptive text or control-adjacent labels, 14 logical pixels.
    Callout,
    /// Short supporting metadata, 12 logical pixels.
    Caption,
}

impl TextStyle {
    /// Return the logical font size associated with this role.
    pub const fn font_size(self) -> f32 {
        match self {
            Self::Title => 24.0,
            Self::Headline => 18.0,
            Self::Body => 16.0,
            Self::Callout => 14.0,
            Self::Caption => 12.0,
        }
    }

    pub(crate) const fn heading_level(self) -> Option<u8> {
        match self {
            Self::Title => Some(1),
            Self::Headline => Some(2),
            Self::Body | Self::Callout | Self::Caption => None,
        }
    }
}

/// Semantic emphasis independent from a text view's size.
///
/// Use secondary text for supporting explanations. Tertiary text is intended
/// only for disabled or nonessential content, not primary reading text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextTone {
    /// The strongest foreground color for essential content.
    #[default]
    Primary,
    /// Supporting information subordinate to the primary content.
    Secondary,
    /// Disabled or nonessential information.
    Tertiary,
}

impl TextTone {
    /// Resolve this tone using an explicit light or dark palette.
    pub fn color(self, palette: &ColorPalette) -> Color {
        match self {
            Self::Primary => palette.text_primary(),
            Self::Secondary => palette.text_secondary(),
            Self::Tertiary => palette.text_tertiary(),
        }
    }
}

/// Text View - displays a string of text.
///
/// Text takes its natural width when it can. Given less, it shortens the line
/// with an ellipsis ([`Self::truncation`], at the end by default), or wraps
/// onto more lines when [`Self::line_limit`] allows them.
#[derive(Clone)]
pub struct Text {
    content: String,
    content_state: Option<crate::state::State<String>>,
    font_size: f32,
    variant: FontVariant,
    color: AdaptiveColor,
    truncation: Truncation,
    line_limit: Option<usize>,
    heading_level: Option<u8>,
    /// The texts to have room for.
    reserved: Option<Arc<[String]>>,
}

impl From<TextTone> for AdaptiveColor {
    fn from(tone: TextTone) -> Self {
        match tone {
            TextTone::Primary => SystemColor::Text,
            TextTone::Secondary => SystemColor::TextSecondary,
            TextTone::Tertiary => SystemColor::TextTertiary,
        }
        .into()
    }
}

impl Text {
    /// Create a new Text view with the given content
    pub fn new(content: impl Into<String>) -> Self {
        let content_str = content.into();
        Self {
            content: content_str,
            content_state: None,
            font_size: TextStyle::Body.font_size(),
            variant: FontVariant::default(),
            color: SystemColor::Text.into(),
            truncation: Truncation::Tail,
            line_limit: Some(1),
            heading_level: None,
            reserved: None,
        }
    }

    /// Create text whose content follows a reactive string state.
    ///
    /// # Arguments
    ///
    /// * `content` - State containing the displayed string.
    ///
    /// # Returns
    ///
    /// A text view that repaints and relayouts when the state changes.
    pub fn from_state(content: impl Into<crate::state::Binding<String>>) -> Self {
        let content = content.into().into_state();
        let mut text = Self::new(content.get());
        text.content_state = Some(content);
        text
    }

    /// Apply a semantic type size without changing the text color or font.
    ///
    /// A later [`Self::font_size`] call overrides this size. This method also
    /// works with [`Self::from_state`] and preserves its reactive content.
    /// Assistive technology announces titles and headlines as headings.
    pub fn text_style(mut self, style: TextStyle) -> Self {
        self.font_size = style.font_size();
        self.heading_level = style.heading_level();
        self
    }

    /// Apply a semantic foreground tone of the palette around the text.
    ///
    /// The text size is unchanged. A later [`Self::color`] call overrides this
    /// tone. Use [`TextTone::color`] for an explicitly chosen palette.
    pub fn tone(mut self, tone: TextTone) -> Self {
        self.color = tone.into();
        self
    }

    /// Set the font size in points
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    /// Set how heavy the strokes are.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.variant.weight = weight;
        self
    }

    /// Use bold letters. For a part of the text see [`RichText`](super::RichText).
    pub fn bold(self) -> Self {
        self.weight(FontWeight::Bold)
    }

    /// Use slanted letters.
    pub fn italic(mut self) -> Self {
        self.variant.italic = true;
        self
    }

    /// Use letters of equal width, as for code.
    pub fn monospaced(mut self) -> Self {
        self.variant.monospaced = true;
        self
    }

    /// Use digits of equal width, so that a number keeps its width while it
    /// changes and numbers below each other line up. The letters stay as they
    /// are.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let seconds = 71;
    /// let elapsed = format!("{}:{:02}", seconds / 60, seconds % 60);
    /// let view = Text::new(elapsed).monospaced_digits();
    /// ```
    ///
    /// For more or fewer digits, and for words that change, there is
    /// [`Self::reserve_width_for`].
    pub fn monospaced_digits(mut self) -> Self {
        self.variant.monospaced_digits = true;
        self
    }

    /// Take at least the width that the widest of these texts would have, so
    /// that what is beside the text stays in place when it changes from one to
    /// another.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let is_on = true;
    /// let view = Text::new(if is_on { "On" } else { "Off" }).reserve_width_for(["On", "Off"]);
    /// let percent = 7;
    /// let view = Text::new(format!("{percent}%"))
    ///     .monospaced_digits()
    ///     .reserve_width_for(["100%"]);
    /// ```
    ///
    /// The text begins at the leading edge of this room. A text that is wider
    /// than all of these still gets its own width, and a parent with less room
    /// has the text shortened or wrapped as always.
    pub fn reserve_width_for<S: Into<String>>(
        mut self,
        texts: impl IntoIterator<Item = S>,
    ) -> Self {
        self.reserved = Some(texts.into_iter().map(Into::into).collect());
        self
    }

    /// Set the text color
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = color.into();
        self
    }

    /// Where a line that does not fit is shortened with an ellipsis: at the
    /// end (the default), the start, or the middle (good for paths).
    pub fn truncation(mut self, truncation: Truncation) -> Self {
        self.truncation = truncation;
        self
    }

    /// How many lines the text may wrap onto when its width is limited:
    /// `Some(1)` (the default) keeps one line, `None` allows as many as it
    /// needs. Text left over after the last line ends in an ellipsis.
    pub fn line_limit(mut self, lines: Option<usize>) -> Self {
        self.line_limit = lines;
        self
    }

    /// Get the text content
    pub fn content(&self) -> &str {
        &self.content
    }

    pub(crate) fn heading_level(&self) -> Option<u8> {
        self.heading_level
    }

    /// Get the font size
    pub fn font_size_value(&self) -> f32 {
        self.font_size
    }

    /// Get the text color
    pub fn text_color(&self) -> Color {
        self.color.current()
    }

    fn content_for_render(&self) -> String {
        self.content_state
            .as_ref()
            .map(|state| state.get())
            .unwrap_or_else(|| self.content.clone())
    }
}

impl View for Text {
    fn create_element(&self) -> Box<dyn Element> {
        let mut render = TextRenderObject::new(
            self.content_for_render(),
            self.font_size,
            self.color.current(),
        );
        render.variant = self.variant;
        render.truncation = self.truncation;
        render.line_limit = self.line_limit;
        render.reserve(&self.reserved);
        render.set_selectable(TextSelectionEnabled::current());
        Box::new(RenderElement::new(self.clone(), render))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        match self.content_state.as_ref() {
            Some(state) => alloc::vec![state as &dyn crate::state::Listenable],
            None => alloc::vec::Vec::new(),
        }
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.content_state.is_none()
                    && previous.content_state.is_none()
                    && self.content == previous.content
                    && self.font_size == previous.font_size
                    && self.variant == previous.variant
                    && self.color == previous.color
                    && self.truncation == previous.truncation
                    && self.line_limit == previous.line_limit
                    && self.heading_level == previous.heading_level
                    && self.reserved == previous.reserved
            })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Text RenderObject - handles text rendering
pub struct TextRenderObject {
    content: String,
    font_size: f32,
    variant: FontVariant,
    /// What the variant was measured with. Regular text follows the default.
    font_stack: Option<Arc<FontStack>>,
    color: Color,
    truncation: Truncation,
    line_limit: Option<usize>,
    /// The lines drawn, fitted to the last width; the content when it fits.
    lines: Vec<String>,
    /// The part of the content each line stands for, once it was fitted.
    ranges: Vec<Range<usize>>,
    line_height: f32,
    /// The width and font revision `lines` were fitted for, and the size
    /// they take.
    fitted: Option<(u32, usize, Size)>,
    /// The text prepared for wrapping at any width, and its font revision.
    wrapping: Option<(usize, Wrapping)>,
    size: Size,
    selecting: Option<Box<Selecting>>,
    buffer: Option<Buffer>,
    // Intrinsic measurement is independent of parent constraints. Keep it with
    // the label rather than depending on a small shared cache during relayout.
    intrinsic_measurement: Option<(usize, (u32, u32))>,
    reserved: Option<Box<Reserved>>,
    #[cfg(test)]
    measurement_count: usize,
}

/// Texts to have room for, and how much they need.
struct Reserved {
    texts: Arc<[String]>,
    room: Room,
}

impl TextRenderObject {
    /// Create a new TextRenderObject
    pub fn new(content: String, font_size: f32, color: Color) -> Self {
        Self {
            lines: alloc::vec![content.clone()],
            content,
            font_size,
            variant: FontVariant::default(),
            font_stack: None,
            color,
            truncation: Truncation::Tail,
            line_limit: Some(1),
            ranges: Vec::new(),
            line_height: 0.0,
            fitted: None,
            wrapping: None,
            size: Size::ZERO,
            selecting: None,
            buffer: None,
            intrinsic_measurement: None,
            reserved: None,
            #[cfg(test)]
            measurement_count: 0,
        }
    }

    pub(crate) fn content(&self) -> &str {
        &self.content
    }

    /// Get the buffer
    pub fn buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    /// Get the buffer mutably
    pub fn buffer_mut(&mut self) -> Option<&mut Buffer> {
        self.buffer.as_mut()
    }
}

impl TextRenderObject {
    /// Whether this changed.
    fn reserve(&mut self, texts: &Option<Arc<[String]>>) -> bool {
        if self.reserved.as_ref().map(|reserved| &reserved.texts) == texts.as_ref() {
            return false;
        }
        self.reserved = texts.as_ref().map(|texts| {
            Box::new(Reserved {
                texts: Arc::clone(texts),
                room: Room::default(),
            })
        });
        true
    }

    /// Whether this changed.
    fn set_selectable(&mut self, selectable: bool) -> bool {
        if selectable == self.selecting.is_some() {
            return false;
        }
        self.selecting = selectable.then(|| Box::new(Selecting::new(&self.content)));
        true
    }

    fn buffer_size(&self) -> (u32, u32) {
        (
            libm::ceilf(self.size.width) as u32,
            libm::ceilf(self.size.height) as u32,
        )
    }

    /// Make the lines for a width the content does not fit in.
    fn fit(&mut self, limit: f32, revision: usize) -> Size {
        let measure =
            || graphics::TextMeasure::variant(&self.content, self.font_size, self.variant);
        let (lines, single);
        if self.line_limit == Some(1) {
            let measure = measure();
            let text = text_fit::shorten(&self.content, &measure, limit, self.truncation);
            single = measure.size("").1 as f32;
            self.line_height = measure.line_height();
            lines = alloc::vec![FittedLine {
                width: measure.size(&text).0 as f32,
                text,
                range: 0..self.content.len(),
            }];
        } else {
            if self
                .wrapping
                .as_ref()
                .is_none_or(|(made_for, _)| *made_for != revision)
            {
                self.wrapping = Some((revision, Wrapping::new(&self.content, measure())));
            }
            let (_, wrapping) = self.wrapping.as_ref().expect("prepared above");
            single = wrapping.measure.size("").1 as f32;
            self.line_height = wrapping.measure.line_height();
            lines = wrapping.fit(&self.content, limit, self.line_limit);
        }
        let widest = lines.iter().map(|line| line.width).fold(0.0, f32::max);
        // A line that was shortened instead of wrapped can have breaks.
        let breaks = lines.len().saturating_sub(1)
            + lines
                .iter()
                .map(|line| line.text.matches('\n').count())
                .sum::<usize>();
        (self.lines, self.ranges) = lines
            .into_iter()
            .map(|line| (line.text, line.range))
            .unzip();
        let height = single + breaks as f32 * self.line_height;
        Size::new(widest.min(limit), height)
    }
}

impl RenderObject for TextRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        if crate::debug::is_enabled() {
            crate::logln!(
                "[TextRenderObject::layout] START: content='{}', constraints=({:?}, {:?}) -> ({:?}, {:?})",
                self.content,
                constraints.min_width,
                constraints.min_height,
                constraints.max_width,
                constraints.max_height
            );
        }
        // Use actual font measurement
        let revision = graphics::text_font_revision();
        let (measured_width, measured_height) = match self.intrinsic_measurement {
            Some((cached_revision, size)) if cached_revision == revision => size,
            _ => {
                let measure =
                    graphics::TextMeasure::variant(&self.content, self.font_size, self.variant);
                let size = measure.size(&self.content);
                self.font_stack = measure.variant_stack().cloned();
                // Capture the revision of the actual font stack used, including
                // any fallback discovered while resolving this label.
                self.intrinsic_measurement = Some((measure.font_revision(), size));
                #[cfg(test)]
                {
                    self.measurement_count += 1;
                }
                size
            }
        };

        if crate::debug::is_enabled() {
            crate::logln!(
                "[TextRenderObject::layout] measured={}x{}",
                measured_width,
                measured_height
            );
        }

        // For text, use the measured size, but constrain within bounds
        // Text should NOT expand to fill min_width/min_height
        let mut width = measured_width as f32;
        let mut height = measured_height as f32;

        let limit = constraints.max_width.max(0.0);
        if constraints.max_width.is_finite() && width > limit {
            // Too wide: shorten with an ellipsis, or wrap onto more lines.
            let revision = self
                .intrinsic_measurement
                .map_or(0, |(revision, _)| revision);
            let fitted = match self.fitted {
                Some((bits, fitted_revision, size))
                    if bits == limit.to_bits() && fitted_revision == revision =>
                {
                    size
                }
                _ => {
                    let size = self.fit(limit, revision);
                    self.fitted = Some((limit.to_bits(), revision, size));
                    size
                }
            };
            width = fitted.width;
            height = fitted.height;
        } else if self.fitted.take().is_some() {
            self.lines = alloc::vec![self.content.clone()];
            self.ranges.clear();
        }
        if constraints.max_height.is_finite() {
            height = height.min(constraints.max_height.max(0.0));
        }

        if let Some(reserved) = &mut self.reserved {
            let texts = &reserved.texts;
            let room = (reserved.room).of(self.font_size, self.variant, |width| {
                texts.iter().map(|text| width(text)).fold(0.0, f32::max)
            });
            width = width.max(room.min(limit));
        }

        // Only apply min constraints if measured size is smaller
        // But for text, we generally don't want to expand it
        // So we'll just use the measured size even if it's smaller than min

        self.size = Size { width, height };

        if let Some(selecting) = &mut self.selecting {
            selecting.layout_changed();
        }
        // Only `render` needs pixels; painting does not.
        let (w, h) = self.buffer_size();
        if self
            .buffer
            .as_ref()
            .is_some_and(|b| b.logical_width() != w || b.logical_height() != h)
        {
            self.buffer = None;
        }

        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        let bounds = crate::geometry::Rect {
            origin: Point::ZERO,
            size: self.size,
        };
        bounds.contains(point)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {
        // Render text to buffer
        if self.buffer.is_none() {
            let (w, h) = self.buffer_size();
            self.buffer = Some(Buffer::from_logical_dimensions(w, h));
        }
        if let Some(ref mut buffer) = self.buffer {
            let mut canvas = graphics::Canvas::for_buffer(buffer);
            let width = canvas.width();
            let height = canvas.height();

            if crate::debug::is_enabled() {
                crate::logln!(
                    "[TextRenderObject] render: buffer {}x{}, data.len()={}",
                    width,
                    height,
                    width.saturating_mul(height).saturating_mul(4)
                );
            }

            // Clear to avoid blending text on top of previous frames.
            canvas.fill_rect(0, 0, width, height, Color::TRANSPARENT);

            // Draw text
            for (index, line) in self.lines.iter().enumerate() {
                let y = libm::roundf(index as f32 * self.line_height) as i32;
                let position = Point::new(0.0, y as f32);
                canvas.draw_text_at(
                    position,
                    line,
                    self.color,
                    self.font_size,
                    self.font_stack.as_deref(),
                    None,
                );
            }
        } else {
            if crate::debug::is_enabled() {
                crate::logln!("[TextRenderObject] render: NO BUFFER!");
            }
        }
    }

    fn get_buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    fn clear_buffer(&mut self) {
        self.buffer = None;
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        if self.size.width <= 0.0 || self.size.height <= 0.0 {
            return true;
        }
        // Match the bounds of the CPU text buffer. Ancestor clips (including
        // edge-to-edge scroll viewports) can be wider than this text's layout.
        // Slanted letters lean out of their advance.
        let lean = self.paint_outsets().right;
        ctx.push_clip(Rect::new(
            origin,
            Size::new(self.size.width + lean, self.size.height),
        ));
        (self as &dyn SelectableText).paint_selection(ctx, origin);
        for (index, line) in self.lines.iter().enumerate() {
            let point = Point::new(origin.x, origin.y + index as f32 * self.line_height);
            match &self.font_stack {
                None => ctx.draw_text(point, line.clone(), self.color, self.font_size),
                Some(stack) => ctx.draw_text_with_font_stack(
                    point,
                    line.clone(),
                    self.color,
                    self.font_size,
                    Arc::clone(stack),
                ),
            }
        }
        ctx.pop_clip();
        true
    }

    fn paint_outsets(&self) -> EdgeInsets {
        if self.variant.italic {
            EdgeInsets::new(0.0, 0.0, libm::ceilf(self.font_size * 0.2), 0.0)
        } else {
            EdgeInsets::ZERO
        }
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(text) = new_view.as_any().downcast_ref::<Text>() else {
            return UpdateResult::Replaced;
        };
        let content = text.content_for_render();
        let selectable = self.set_selectable(TextSelectionEnabled::current());
        let reserves = self.reserve(&text.reserved);
        if self.content == content
            && self.font_size == text.font_size
            && self.variant == text.variant
            && self.color == text.color.current()
            && self.truncation == text.truncation
            && self.line_limit == text.line_limit
            && !selectable
            && !reserves
        {
            return UpdateResult::NoChange;
        }
        if self.content != content
            || self.font_size != text.font_size
            || self.variant != text.variant
        {
            self.intrinsic_measurement = None;
            self.wrapping = None;
        }
        // Fit again at the next layout.
        self.fitted = None;
        self.ranges.clear();
        self.lines = alloc::vec![content.clone()];
        if let Some(selecting) = &mut self.selecting {
            selecting.set_content(&content);
        }
        self.truncation = text.truncation;
        self.line_limit = text.line_limit;
        self.content = content;
        self.font_size = text.font_size;
        self.variant = text.variant;
        self.color = text.color.current();
        UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }
}

impl SelectableText for TextRenderObject {
    fn selecting(&self) -> Option<&Selecting> {
        self.selecting.as_deref()
    }

    fn selecting_mut(&mut self) -> Option<&mut Selecting> {
        self.selecting.as_deref_mut()
    }

    fn selection_lines(&self) -> Vec<SelectionLine> {
        let measure = graphics::TextMeasure::variant(&self.content, self.font_size, self.variant);
        let line_height = measure.line_height();
        let mut lines: Vec<SelectionLine> = Vec::new();
        for (index, text) in self.lines.iter().enumerate() {
            let range = self.ranges.get(index).cloned();
            let range = range.unwrap_or(0..self.content.len());
            let content = &self.content[range.clone()];
            // Text that was not wrapped still has the line breaks it came with.
            for stops in text_selection::line_stops(text, content, range.start, 0.0, &measure) {
                lines.push(SelectionLine {
                    top: lines.len() as f32 * line_height,
                    height: line_height,
                    stops,
                });
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::{CpuPaintRenderer, PaintCommand};
    use crate::state::{State, generate_state_id};

    #[test]
    fn dense_label_relayout_reuses_intrinsics_and_invalidates_content_size_and_font_revision() {
        // Another test can load a fallback face at any time, and that rightly
        // has labels measured again. Only a run without that counts.
        loop {
            let revision = graphics::text_font_revision();
            let result = std::panic::catch_unwind(count_measurements);
            if graphics::text_font_revision() == revision {
                return result.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            }
        }
    }

    fn count_measurements() {
        // The first ellipsis may load a fallback face, which moves the font
        // revision once; settle it before counting measurements.
        graphics::measure_text_sized(text_fit::ELLIPSIS, 13.);
        let mut labels: alloc::vec::Vec<_> = (0..1024)
            .map(|i| TextRenderObject::new(alloc::format!("Label {i:04}"), 13., Color::BLACK))
            .collect();
        let loose = LayoutConstraints::loose(1000., 1000.);
        let natural: alloc::vec::Vec<_> = labels.iter_mut().map(|l| l.layout(loose)).collect();
        for (label, expected) in labels.iter_mut().zip(natural) {
            // Too narrow for even the ellipsis: nothing is drawn.
            let small = label.layout(LayoutConstraints::loose(2., 3.));
            assert_eq!(small, Size::new(0., expected.height.min(3.)));
            assert_eq!(label.layout(loose), expected);
            assert_eq!(
                label.measurement_count, 1,
                "shared cache eviction must not remeasure retained labels"
            );
        }
        let label = &mut labels[0];
        let text = Text::new("a different label").font_size(13.);
        label.update(&text);
        label.layout(loose);
        assert_eq!(label.measurement_count, 2);
        label.update(&text.clone().color(Color::RED));
        label.layout(loose);
        assert_eq!(label.measurement_count, 2);
        label.update(&text.font_size(25.));
        label.layout(loose);
        assert_eq!(label.measurement_count, 3);
        // A cached revision must never survive a different current font stack.
        label.intrinsic_measurement = Some((usize::MAX, (1, 1)));
        let refreshed = label.layout(loose);
        assert_eq!(label.measurement_count, 4);
        assert_eq!(refreshed, {
            let (w, h) = graphics::measure_text_sized("a different label", 25.);
            Size::new(w as f32, h as f32)
        });
    }

    #[test]
    fn constrained_text_pixels_stay_inside_layout_and_parent_clip() {
        let mut text = TextRenderObject::new(
            String::from("Controls description extends beyond its allocated width"),
            20.0,
            Color::BLACK,
        );
        let natural = text.layout(LayoutConstraints::loose(f32::INFINITY, f32::INFINITY));
        assert!(natural.width > 40.0);
        for (width, height) in [(40.0, natural.height), (40.0, 8.0)] {
            // Shortened with an ellipsis to fit, never wider than given.
            let size = text.layout(LayoutConstraints::loose(width, height));
            assert!(size.width > 20.0 && size.width <= width, "{size:?}");
            assert_eq!(size.height, height);
            let origin = Point::new(12.0, 10.0);
            let mut ctx = PaintContext::new();
            // The parent clips the left edge; Text must also clip its right
            // and bottom edges, without leaking or replacing the parent clip.
            ctx.push_clip(Rect::from_xywh(16.0, 0.0, 144.0, 60.0));
            text.paint(&mut ctx, origin);
            ctx.fill_rect(Rect::from_xywh(0.0, 50.0, 160.0, 4.0), Color::BLACK);
            ctx.pop_clip();
            for scale in [1000, 2000] {
                let mut renderer =
                    CpuPaintRenderer::new(Size::new(160.0, 60.0), scale, Color::WHITE);
                renderer.execute(&ctx);
                let factor = scale / 1000;
                let mut ink = 0;
                for y in 0..50 * factor {
                    for x in 0..160 * factor {
                        let pixel = renderer.buffer().get_pixel(x, y).unwrap();
                        if x >= 16 * factor
                            && x < 52 * factor
                            && y >= 10 * factor
                            && y < (10 + height as u32) * factor
                        {
                            ink += usize::from(pixel != Color::WHITE.to_bgra());
                        } else {
                            assert_eq!(pixel, Color::WHITE.to_bgra(), "overflow at {x},{y}");
                        }
                    }
                }
                assert!(ink > 0, "text must actually render");
                assert_eq!(
                    renderer
                        .buffer()
                        .get_pixel(80 * factor, 51 * factor)
                        .unwrap(),
                    Color::BLACK.to_bgra()
                );
                assert_eq!(
                    renderer
                        .buffer()
                        .get_pixel(4 * factor, 51 * factor)
                        .unwrap(),
                    Color::WHITE.to_bgra()
                );
            }
        }
    }

    #[test]
    fn narrow_text_draws_an_ellipsis_or_wraps_and_widens_back() {
        let content = "Staged changes in a folder with a long name";
        let natural = graphics::measure_text_sized(content, 13.).0 as f32;
        let mut text = TextRenderObject::new(String::from(content), 13., Color::BLACK);
        let one_line = text.layout(LayoutConstraints::loose(natural, 100.));
        let narrow = text.layout(LayoutConstraints::loose(natural / 2., 100.));
        assert!(narrow.width <= natural / 2. && narrow.height == one_line.height);
        assert_eq!(text.lines.len(), 1);
        assert!(
            text.lines[0].ends_with(text_fit::ELLIPSIS),
            "{:?}",
            text.lines
        );
        let mut ctx = PaintContext::new();
        text.paint(&mut ctx, Point::ZERO);
        let drawn: alloc::vec::Vec<_> = ctx
            .commands()
            .iter()
            .filter_map(|command| match command {
                PaintCommand::DrawText { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(drawn, text.lines);
        // Given its width back, the whole label returns.
        assert_eq!(
            text.layout(LayoutConstraints::loose(natural, 100.)),
            one_line
        );
        assert_eq!(text.lines, [content]);

        text.line_limit = None;
        text.fitted = None;
        let wrapped = text.layout(LayoutConstraints::loose(natural / 2., 100.));
        assert!(text.lines.len() >= 2 && !text.lines.concat().contains(text_fit::ELLIPSIS));
        assert!(wrapped.height > one_line.height && wrapped.width <= natural / 2.);
    }

    #[test]
    fn zero_extent_text_does_not_paint() {
        for (width, height) in [(0.0, 30.0), (80.0, 0.0)] {
            let mut text = TextRenderObject::new(String::from("Hidden"), 16.0, Color::BLACK);
            let size = text.layout(LayoutConstraints::loose(width, height));
            assert!(size.width == 0.0 || size.height == 0.0);
            let mut ctx = PaintContext::new();
            assert!(text.paint(&mut ctx, Point::ZERO));
            assert!(ctx.commands().is_empty());
        }
    }

    #[test]
    fn default_text_preserves_existing_body_size_and_primary_color() {
        let text = Text::new("Body");
        assert_eq!(text.font_size_value(), 16.0);
        assert_eq!(text.text_color(), ColorPalette::default().text_primary());
    }

    #[test]
    fn semantic_type_scale_is_ordered_and_does_not_recolor_text() {
        let mut previous = 0.0;
        for role in [
            TextStyle::Caption,
            TextStyle::Callout,
            TextStyle::Body,
            TextStyle::Headline,
            TextStyle::Title,
        ] {
            let text = Text::new("Label")
                .color(Color::rgb(20, 80, 160))
                .text_style(role);
            assert!(text.font_size_value() > previous);
            assert_eq!(text.font_size_value(), role.font_size());
            assert_eq!(text.text_color(), Color::rgb(20, 80, 160));
            previous = role.font_size();
        }
    }

    #[test]
    fn tones_follow_both_palettes_without_changing_size() {
        for palette in [ColorPalette::light(), ColorPalette::dark()] {
            assert_eq!(TextTone::Primary.color(&palette), palette.text_primary());
            assert_eq!(
                TextTone::Secondary.color(&palette),
                palette.text_secondary()
            );
            assert_eq!(TextTone::Tertiary.color(&palette), palette.text_tertiary());
        }
        let text = Text::new("Details")
            .text_style(TextStyle::Callout)
            .tone(TextTone::Secondary);
        assert_eq!(text.font_size_value(), 14.0);
        assert_eq!(text.text_color(), ColorPalette::default().text_secondary());
    }

    #[test]
    fn explicit_modifiers_keep_last_call_precedence() {
        let text = Text::new("Custom")
            .text_style(TextStyle::Title)
            .font_size(20.0)
            .tone(TextTone::Secondary)
            .color(Color::BLACK);
        assert_eq!(text.font_size_value(), 20.0);
        assert_eq!(text.text_color(), Color::BLACK);
        let text = text.text_style(TextStyle::Caption).tone(TextTone::Tertiary);
        assert_eq!(text.font_size_value(), 12.0);
        assert_eq!(text.text_color(), ColorPalette::default().text_tertiary());
    }

    #[test]
    fn styled_reactive_text_keeps_content_updates_and_paint_path() {
        let content = State::new(generate_state_id(), String::from("First"));
        let text = Text::from_state(content.clone())
            .text_style(TextStyle::Headline)
            .tone(TextTone::Secondary);
        assert_eq!(text.listenables().len(), 1);
        let mut render =
            TextRenderObject::new(text.content_for_render(), text.font_size, text.text_color());
        content.set(String::from("Second"));
        assert!(matches!(render.update(&text), UpdateResult::Updated));
        render.layout(LayoutConstraints::loose(200.0, 40.0));
        let mut ctx = PaintContext::new();
        render.paint(&mut ctx, Point::new(8.0, 12.0));
        let [
            PaintCommand::PushClip { .. },
            PaintCommand::DrawText {
                text: content,
                color,
                font_size_px,
                ..
            },
            PaintCommand::PopClip,
        ] = ctx.commands()
        else {
            panic!("semantic text should use a bounded text paint command");
        };
        assert_eq!(content, "Second");
        assert_eq!(*color, ColorPalette::default().text_secondary());
        assert_eq!(*font_size_px, 18.0);
    }
}
