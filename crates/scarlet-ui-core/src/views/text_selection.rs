//! Selecting and copying text that cannot be edited.

use crate::clipboard::{TextEditAction, TextEditState};
use crate::color::ColorPalette;
use crate::environment::EnvironmentKey;
use crate::event::{FocusEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use crate::geometry::{Point, Rect};
use crate::graphics::TextMeasure;
use crate::renderer::PaintContext;
use crate::views::text_fit::ELLIPSIS;
use crate::views::{TextDocument, TextPosition, TextSelection, style};
use alloc::vec::Vec;
use core::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Whether the user can select and copy the text here: `true` inside
/// [`ViewExt::text_selection`](crate::ViewExt::text_selection).
pub struct TextSelectionEnabled;

impl EnvironmentKey for TextSelectionEnabled {
    type Value = bool;

    fn default_value() -> bool {
        false
    }
}

/// A drawn line, for finding letters by position and back.
pub(crate) struct SelectionLine {
    pub top: f32,
    pub height: f32,
    /// The byte in the text and the distance from the left, before each letter
    /// and after the last one. Never empty.
    pub stops: Vec<(usize, f32)>,
}

impl SelectionLine {
    fn range(&self) -> Range<usize> {
        self.stops[0].0..self.stops[self.stops.len() - 1].0
    }

    fn x_of(&self, byte: usize) -> f32 {
        let index = self.stops.partition_point(|(at, _)| *at < byte);
        self.stops[index.min(self.stops.len() - 1)].1
    }

    fn byte_at(&self, x: f32) -> usize {
        self.stops
            .windows(2)
            .find(|pair| x < (pair[0].1 + pair[1].1) * 0.5)
            .map_or(self.stops[self.stops.len() - 1].0, |pair| pair[0].0)
    }
}

/// The stops of each line of `drawn`, which starts at `x` and stands for
/// `content`, the part of the text at `start`. Either all of it is drawn, or
/// an ellipsis takes the place of a part.
pub(crate) fn line_stops(
    drawn: &str,
    content: &str,
    start: usize,
    x: f32,
    measure: &TextMeasure,
) -> Vec<Vec<(usize, f32)>> {
    let widths = measure.prefix_widths(drawn);
    let head = drawn
        .bytes()
        .zip(content.bytes())
        .take_while(|(a, b)| a == b || (*a == b' ' && *b == b'\n'))
        .count();
    let tail = drawn
        .get(head..)
        .and_then(|rest| rest.strip_prefix(ELLIPSIS))
        .filter(|tail| content.ends_with(tail))
        .map_or(0, str::len);
    let stop = |at: usize| {
        let byte = if at <= head {
            at
        } else {
            content.len() - tail.min(drawn.len() - at)
        };
        (start + byte, x + widths[at])
    };
    let mut lines = alloc::vec![Vec::new()];
    for (at, letter) in drawn.grapheme_indices(true) {
        lines.last_mut().expect("never empty").push(stop(at));
        if letter.ends_with('\n') {
            lines.push(Vec::new());
        }
    }
    lines
        .last_mut()
        .expect("never empty")
        .push(stop(drawn.len()));
    lines
}

/// What a text that can be selected remembers. Others pay for a null pointer.
pub(crate) struct Selecting {
    document: TextDocument,
    selection: TextSelection,
    focused: bool,
    /// The word or paragraph a drag started with, or an empty range.
    drag: Option<(Unit, Range<usize>)>,
    modifiers: KeyModifiers,
    /// Made when needed, and forgotten with every layout.
    lines: Vec<SelectionLine>,
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Letter,
    Word,
    Paragraph,
}

impl Selecting {
    pub fn new(content: &str) -> Self {
        Self {
            document: TextDocument::from_str(content),
            selection: TextSelection::default(),
            focused: false,
            drag: None,
            modifiers: KeyModifiers::empty(),
            lines: Vec::new(),
        }
    }

    /// Follow a change of the text. A selection of other text means nothing.
    pub fn set_content(&mut self, content: &str) {
        if self.document.as_str().as_ref() != content {
            self.document = TextDocument::from_str(content);
            self.selection = TextSelection::default();
            self.drag = None;
        }
        self.lines.clear();
    }

    pub fn layout_changed(&mut self) {
        self.lines.clear();
    }

    fn len(&self) -> usize {
        self.document.as_str().len()
    }

    fn select(&mut self, range: Range<usize>) {
        self.selection = TextSelection {
            anchor: TextPosition::new(range.start),
            caret: TextPosition::new(range.end),
        };
    }

    fn byte_at(&self, point: Point) -> usize {
        if point.y < 0.0 {
            return 0;
        }
        let index = self.lines.partition_point(|line| line.top <= point.y);
        let Some(line) = self.lines.get(index.saturating_sub(1)) else {
            return 0;
        };
        if index == self.lines.len() && point.y >= line.top + line.height {
            return self.len();
        }
        line.byte_at(point.x)
    }

    fn unit_at(&self, unit: Unit, byte: usize) -> Range<usize> {
        let text = self.document.as_str();
        match unit {
            Unit::Letter => byte..byte,
            Unit::Word => word_at(&text, byte),
            Unit::Paragraph => {
                let start = text[..byte].rfind('\n').map_or(0, |at| at + 1);
                let end = text[byte..].find('\n').map_or(text.len(), |at| byte + at);
                start..end
            }
        }
    }

    fn press(&mut self, point: Point, click_count: u32) {
        let byte = self.byte_at(point);
        if self.modifiers.shift && self.focused {
            let anchor = self.selection.anchor.byte;
            self.drag = Some((Unit::Letter, anchor..anchor));
            return self.drag_to(point);
        }
        let unit = match click_count {
            0 | 1 => Unit::Letter,
            2 => Unit::Word,
            _ => Unit::Paragraph,
        };
        let range = self.unit_at(unit, byte);
        self.select(range.clone());
        self.drag = Some((unit, range));
    }

    fn drag_to(&mut self, point: Point) {
        let Some((unit, origin)) = self.drag.clone() else {
            return;
        };
        let to = self.unit_at(unit, self.byte_at(point));
        // Whole words, and always the one it started with.
        if to.start < origin.start {
            self.select(origin.end..to.start);
        } else {
            self.select(origin.start..to.end.max(origin.end));
        }
    }

    /// Extend the selection. `None` if the key does something else.
    fn extended(&self, keycode: KeyCode, modifiers: KeyModifiers) -> Option<usize> {
        let text = self.document.as_str();
        let caret = self.selection.caret.byte;
        let by_word = modifiers.control || modifiers.alt;
        let line = self
            .lines
            .iter()
            .rposition(|line| line.range().start <= caret)
            .unwrap_or(0);
        let line_from = |index: usize| {
            let x = self.lines[line].x_of(caret);
            self.lines[index].byte_at(x)
        };
        Some(match keycode {
            KeyCode::Left if by_word => {
                let before = text[..caret].trim_end_matches(|c| !is_word_char(c));
                before.trim_end_matches(is_word_char).len()
            }
            KeyCode::Right if by_word => {
                let after = text[caret..].trim_start_matches(|c| !is_word_char(c));
                text.len() - after.trim_start_matches(is_word_char).len()
            }
            KeyCode::Left => text[..caret]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(at, _)| at),
            KeyCode::Right => text[caret..]
                .graphemes(true)
                .next()
                .map_or(caret, |letter| caret + letter.len()),
            KeyCode::Up if line == 0 => 0,
            KeyCode::Up => line_from(line - 1),
            KeyCode::Down if line + 1 >= self.lines.len() => text.len(),
            KeyCode::Down => line_from(line + 1),
            KeyCode::Home if by_word => 0,
            KeyCode::End if by_word => text.len(),
            KeyCode::Home => self.lines.get(line)?.range().start,
            KeyCode::End => self.lines.get(line)?.range().end,
            _ => return None,
        })
    }

    fn paint(&self, ctx: &mut PaintContext<'_>, origin: Point, lines: &[SelectionLine]) {
        let Some(selected) = self.selection.normalized_range() else {
            return;
        };
        let palette = ColorPalette::current();
        let color = style::text_selection_highlight(
            palette.primary(),
            style::surface_color(&palette, style::SurfaceRole::Canvas),
        );
        for line in lines {
            let range = line.range();
            if range.end < selected.start || range.start >= selected.end {
                continue;
            }
            let left = line.x_of(selected.start.max(range.start));
            let mut right = line.x_of(selected.end.min(range.end));
            if range.is_empty() {
                // Show that an empty line is selected.
                right += line.height * 0.25;
            }
            if right > left {
                ctx.fill_rect(
                    Rect::from_xywh(
                        origin.x + left,
                        origin.y + line.top,
                        right - left,
                        line.height,
                    ),
                    color,
                );
            }
        }
    }

    fn has_selection(&self) -> bool {
        !self.selection.is_collapsed()
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || unicode_marks(c)
}

/// Marks that belong to the letter before them.
fn unicode_marks(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{3099}' | '\u{309a}')
}

/// The word around `byte`, or the single character that is not in one.
fn word_at(text: &str, byte: usize) -> Range<usize> {
    let before = text[..byte].trim_end_matches(is_word_char).len();
    let after = text.len() - text[byte..].trim_start_matches(is_word_char).len();
    if before < after {
        return before..after;
    }
    let letter = text[byte..].graphemes(true).next();
    byte..byte + letter.map_or(0, str::len)
}

/// A render object whose text the user may select.
pub(crate) trait SelectableText {
    /// `None` unless selection is enabled.
    fn selecting(&self) -> Option<&Selecting>;
    fn selecting_mut(&mut self) -> Option<&mut Selecting>;
    /// The lines as they are drawn.
    fn selection_lines(&self) -> Vec<SelectionLine>;
}

impl dyn SelectableText + '_ {
    fn with_lines(&mut self) -> Option<&mut Selecting> {
        if self.selecting()?.lines.is_empty() {
            let lines = self.selection_lines();
            self.selecting_mut()?.lines = lines;
        }
        self.selecting_mut()
    }

    /// Mark the selected letters, between the background and the text.
    pub fn paint_selection(&self, ctx: &mut PaintContext<'_>, origin: Point) {
        let Some(selecting) = self.selecting().filter(|s| s.has_selection()) else {
            return;
        };
        if selecting.lines.is_empty() {
            selecting.paint(ctx, origin, &self.selection_lines());
        } else {
            selecting.paint(ctx, origin, &selecting.lines);
        }
    }

    pub fn is_focused(&self) -> bool {
        self.selecting().is_some_and(|selecting| selecting.focused)
    }

    pub fn set_pointer_modifiers(&mut self, modifiers: KeyModifiers) {
        if let Some(selecting) = self.selecting_mut() {
            selecting.modifiers = modifiers;
        }
    }

    pub fn handle_focus(&mut self, event: FocusEvent) {
        if let Some(selecting) = self.selecting_mut() {
            selecting.focused = event == FocusEvent::Gained;
            if !selecting.focused {
                selecting.selection = TextSelection::default();
                selecting.drag = None;
            }
        }
    }

    /// Whether the text took the event.
    pub fn handle_mouse(&mut self, event: &MouseEvent) -> bool {
        let Some(selecting) = self.selecting() else {
            return false;
        };
        let is_dragging = selecting.drag.is_some();
        match *event {
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count,
            } => {
                if let Some(selecting) = self.with_lines() {
                    selecting.press(Point::new(x as f32, y as f32), click_count as u32);
                }
                true
            }
            MouseEvent::Moved { x, y } if is_dragging => {
                if let Some(selecting) = self.with_lines() {
                    selecting.drag_to(Point::new(x as f32, y as f32));
                }
                true
            }
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                ..
            } if is_dragging => {
                let Some(selecting) = self.selecting_mut() else {
                    return false;
                };
                selecting.drag = None;
                // A plain click is left to what is around the text.
                selecting.has_selection()
            }
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } if is_dragging => {
                if let Some(selecting) = self.selecting_mut() {
                    selecting.drag = None;
                }
                true
            }
            _ => false,
        }
    }

    /// A finger selects a word by resting on it. A tap ends the selection.
    pub fn handle_touch(&mut self, point: Point, select_word: bool) -> bool {
        let Some(selecting) = self.with_lines() else {
            return false;
        };
        let had_selection = selecting.has_selection();
        selecting.press(point, if select_word { 2 } else { 1 });
        selecting.drag = None;
        had_selection || selecting.has_selection()
    }

    pub fn handle_keyboard(&mut self, event: KeyEvent) -> bool {
        let KeyEvent::Pressed { keycode, modifiers } = event else {
            return false;
        };
        let Some(selecting) = self.with_lines() else {
            return false;
        };
        if matches!(keycode, KeyCode::Char('a' | 'A')) {
            let select_all = modifiers.primary() && !modifiers.alt && !modifiers.shift;
            if select_all {
                selecting.select(0..selecting.len());
            }
            return select_all;
        }
        if !modifiers.shift || selecting.lines.is_empty() {
            return false;
        }
        let Some(caret) = selecting.extended(keycode, modifiers) else {
            return false;
        };
        selecting.selection.caret = TextPosition::new(caret);
        true
    }

    pub fn edit_state(&self) -> Option<TextEditState> {
        self.selecting().map(|selecting| TextEditState {
            document: selecting.document.clone(),
            selection: selecting.selection,
            composing: false,
            custom_copy: false,
            custom_paste: false,
        })
    }

    pub fn apply(&mut self, action: TextEditAction) -> bool {
        match self.selecting_mut() {
            Some(selecting) if action == TextEditAction::SelectAll => {
                selecting.select(0..selecting.len());
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::LayoutConstraints;
    use crate::renderer::PaintCommand;
    use crate::view::{View, ViewExt};
    use crate::views::text_fit::Truncation;
    use crate::views::{RichText, Text, TextSpan};
    use alloc::boxed::Box;
    use alloc::string::{String, ToString};

    struct Fixture(Box<dyn crate::element::Element>);

    impl Fixture {
        fn new(view: impl View + Clone + 'static, width: f32) -> Self {
            let mut element = view.text_selection(true).create_element();
            element.layout(LayoutConstraints::loose(width, 1000.0));
            Self(element)
        }

        fn text(&mut self) -> &mut dyn SelectableText {
            fn find(element: &mut dyn crate::element::Element) -> Option<&mut dyn SelectableText> {
                if element.text_is_read_only() {
                    let object = element.render_object_mut()?.as_any_mut();
                    if object.is::<crate::views::TextRenderObject>() {
                        return object
                            .downcast_mut::<crate::views::TextRenderObject>()
                            .map(|text| text as _);
                    }
                    return object
                        .downcast_mut::<crate::views::RichTextRenderObject>()
                        .map(|text| text as _);
                }
                element
                    .children_mut()
                    .iter_mut()
                    .find_map(|child| find(child.as_mut()))
            }
            find(self.0.as_mut()).expect("selectable text")
        }

        /// Where to press for the letter at `byte`.
        fn point(&mut self, byte: usize) -> (i32, i32) {
            let lines = self.text().selection_lines();
            let line = lines.iter().find(|line| line.range().end >= byte).unwrap();
            (
                libm::roundf(line.x_of(byte)) as i32,
                (line.top + line.height * 0.5) as i32,
            )
        }

        fn press(&mut self, byte: usize, click_count: u8) {
            let (x, y) = self.point(byte);
            let button = MouseButton::Left;
            self.text().handle_mouse(&MouseEvent::ButtonPressed {
                button,
                x,
                y,
                click_count: click_count.into(),
            });
        }

        fn drag(&mut self, byte: usize) {
            let (x, y) = self.point(byte);
            self.text().handle_mouse(&MouseEvent::Moved { x, y });
        }

        fn key(&mut self, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
            self.text()
                .handle_keyboard(KeyEvent::Pressed { keycode, modifiers })
        }

        fn selected(&mut self) -> String {
            let state = self.text().edit_state().unwrap();
            let range = state.selection.normalized_range().unwrap_or(0..0);
            state.document.as_str()[range].to_string()
        }
    }

    const SHIFT: KeyModifiers = KeyModifiers {
        shift: true,
        control: false,
        alt: false,
        super_key: false,
    };

    #[test]
    fn dragging_selects_letters_words_and_paragraphs_across_wrapped_lines() {
        let content = "The quick brown fox jumps\nover the lazy dog";
        let spans = [
            TextSpan::new("The qu"),
            TextSpan::new("ick brown").bold(),
            TextSpan::new(" fox jumps\nover the lazy dog"),
        ];
        for mut text in [
            Fixture::new(Text::new(content).line_limit(None), 110.0),
            Fixture::new(RichText::from_spans(spans), 110.0),
        ] {
            assert!(text.text().selection_lines().len() > 3);
            text.press(2, 1);
            assert_eq!(text.selected(), "");
            text.drag(33);
            assert_eq!(text.selected(), &content[2..33]);
            text.drag(1);
            assert_eq!(text.selected(), "h");
            // Whole words, in both directions from the first one.
            text.press(11, 2);
            assert_eq!(text.selected(), "brown");
            text.drag(22);
            assert_eq!(text.selected(), "brown fox jumps");
            text.drag(5);
            assert_eq!(text.selected(), "quick brown");
            text.press(11, 3);
            assert_eq!(text.selected(), "The quick brown fox jumps");
            text.text()
                .handle_mouse(&MouseEvent::Moved { x: 5, y: 900 });
            assert_eq!(text.selected(), content);
        }
    }

    #[test]
    fn keys_extend_the_selection_and_losing_focus_ends_it() {
        let mut text = Fixture::new(Text::new("日本 e\u{301}t👩‍👩‍👧\nnext"), 500.0);
        text.text().handle_focus(FocusEvent::Gained);
        text.press(3, 1);
        for expected in ["本", "本 ", "本 e\u{301}", "本 e\u{301}t", "本 e\u{301}t👩‍👩‍👧"]
        {
            assert!(text.key(KeyCode::Right, SHIFT));
            assert_eq!(text.selected(), expected);
        }
        assert!(text.key(KeyCode::Left, SHIFT));
        assert_eq!(text.selected(), "本 e\u{301}t");
        assert!(text.key(KeyCode::Home, SHIFT));
        assert_eq!(text.selected(), "日");
        assert!(text.key(KeyCode::Down, SHIFT) && text.key(KeyCode::End, SHIFT));
        assert!(text.selected().ends_with("next"));
        let word = KeyModifiers {
            control: true,
            ..SHIFT
        };
        assert!(text.key(KeyCode::Left, word));
        assert!(text.selected().ends_with('\n'));
        // Plain keys scroll or move on.
        assert!(!text.key(KeyCode::Down, KeyModifiers::empty()));
        text.text().handle_focus(FocusEvent::Lost);
        assert_eq!(text.selected(), "");
    }

    #[test]
    fn shortened_text_gives_back_what_the_ellipsis_hides() {
        let content = "src/components/navigation/sidebar.rs";
        for truncation in [Truncation::Tail, Truncation::Head, Truncation::Middle] {
            let view = Text::new(content).truncation(truncation);
            let mut text = Fixture::new(view, 120.0);
            let lines = text.text().selection_lines();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].range(), 0..content.len(), "{truncation:?}");
            assert!(lines[0].stops.is_sorted_by(|a, b| a.0 <= b.0 && a.1 <= b.1));
            text.press(0, 1);
            text.drag(content.len());
            assert_eq!(text.selected(), content);
        }
        let mut text = Fixture::new(RichText::markdown(content).line_limit(Some(1)), 120.0);
        assert_eq!(text.text().selection_lines()[0].range(), 0..content.len());
    }

    #[test]
    fn the_selection_is_painted_below_the_letters() {
        for mut text in [
            Fixture::new(Text::new("one\n\ntwo"), 500.0),
            Fixture::new(RichText::new("one\n\ntwo"), 500.0),
        ] {
            text.press(0, 1);
            text.text().apply(TextEditAction::SelectAll);
            let mut ctx = PaintContext::new();
            text.text()
                .paint_selection(&mut ctx, Point::new(10.0, 20.0));
            let rects: Vec<_> = ctx
                .commands()
                .iter()
                .map(|command| match command {
                    PaintCommand::FillPath { path, .. } => Rect::from_xywh(
                        path[0].x,
                        path[0].y,
                        path[2].x - path[0].x,
                        path[2].y - path[0].y,
                    ),
                    other => panic!("{other:?}"),
                })
                .collect();
            // The empty line shows as well, and there are no gaps.
            assert_eq!(rects.len(), 3);
            assert!(rects.iter().all(|rect| rect.left() == 10.0));
            assert_eq!(rects[0].top(), 20.0);
            assert_eq!(rects[0].bottom(), rects[1].top());
            assert_eq!(rects[1].bottom(), rects[2].top());
            assert!(rects[1].size.width < rects[0].size.width);
        }
    }

    #[test]
    fn a_plain_click_and_a_changed_text_leave_nothing_selected() {
        let mut text = Fixture::new(Text::new("Some label"), 500.0);
        text.press(3, 1);
        let release = MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: 3,
            y: 3,
            click_count: 1,
        };
        assert!(
            !text.text().handle_mouse(&release),
            "left to views around it"
        );
        text.press(3, 2);
        assert!(text.text().handle_mouse(&release));
        assert_eq!(text.selected(), "Some");
        text.0.update(&Text::new("Some label").text_selection(true));
        assert_eq!(text.selected(), "Some", "the same text keeps it");
        text.0.update(&Text::new("Another").text_selection(true));
        assert_eq!(text.selected(), "");
        // A finger rests on a word, and a tap ends the selection.
        assert!(text.text().handle_touch(Point::new(3.0, 3.0), true));
        assert_eq!(text.selected(), "Another");
        assert!(text.text().handle_touch(Point::new(3.0, 3.0), false));
        assert_eq!(text.selected(), "");
    }

    #[test]
    fn tab_passes_by_text_that_is_only_selectable() {
        let mut tree = crate::element::ElementTree::new();
        let view = crate::views::VStack::new((
            Text::new("Read me"),
            crate::views::Button::new("Press me"),
        ))
        .text_selection(true);
        tree.set_root(view.create_element());
        tree.layout(LayoutConstraints::tight(300.0, 200.0));
        assert_eq!(tree.keyboard_focus_candidates().len(), 1);
    }
}
