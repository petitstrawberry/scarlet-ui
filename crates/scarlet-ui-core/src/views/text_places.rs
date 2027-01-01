//! Where the caret and parts of a text are, for anchors.

use alloc::vec::Vec;
use core::ops::Range;

use super::text_selection::{SelectableText, SelectionLine};
use super::text_view::TextViewLayout;
use super::{RichTextRenderObject, TextFieldRenderObject, TextRenderObject, TextViewRenderObject};
use crate::element::{Element, Space};
use crate::geometry::Rect;

/// The caret of the focused text input in `element`.
pub(crate) fn caret(element: &dyn Element, space: Space) -> Option<Rect> {
    find(element, space, &|element| {
        Some(element.text_input_state()?.cursor_rect)
    })
}

/// The rectangle around some bytes of the first text in `element`.
pub(crate) fn text(element: &dyn Element, space: Space, bytes: &Range<usize>) -> Option<Rect> {
    let bytes = bytes.start..bytes.end.max(bytes.start);
    find(element, space, &|element| {
        let object = element.render_object()?.as_any();
        let lines = if let Some(text) = object.downcast_ref::<TextRenderObject>() {
            drawn_lines(text.selection_lines(), &bytes)
        } else if let Some(text) = object.downcast_ref::<RichTextRenderObject>() {
            drawn_lines(text.selection_lines(), &bytes)
        } else if let Some(field) = object.downcast_ref::<TextFieldRenderObject>() {
            edited_lines(field.text_layout(), &field.shown_range(&bytes))
        } else {
            let view = object.downcast_ref::<TextViewRenderObject>()?;
            edited_lines(view.text_layout(), &bytes)
        };
        around(&lines)
    })
}

/// What `of` tells about the first element that it knows, for the reader.
fn find(
    element: &dyn Element,
    space: Space,
    of: &dyn Fn(&dyn Element) -> Option<Rect>,
) -> Option<Rect> {
    if element.is_leaving() || !element.occupies_layout() {
        return None;
    }
    if let Some(rect) = of(element) {
        return Some(space.rect_to_window(rect));
    }
    let space = space.children_of(element);
    let inside = |child: &dyn Element| find(child, space.enter(child), of);
    // What is shown over a view is not a part of it.
    match super::preference::content_of(element) {
        Some(content) => inside(content),
        None => (element.children().iter()).find_map(|child| inside(child.as_ref())),
    }
}

/// The part of a line that is looked for.
struct Part {
    rect: Rect,
    is_empty: bool,
}

impl Part {
    fn new(
        line: Range<usize>,
        bytes: &Range<usize>,
        top: f32,
        height: f32,
        x_of: impl Fn(usize) -> f32,
    ) -> Self {
        let start = bytes.start.clamp(line.start, line.end);
        let end = bytes.end.clamp(line.start, line.end);
        let (left, right) = (x_of(start), x_of(end));
        Self {
            rect: Rect::from_xywh(left, top, right - left, height),
            is_empty: start == end,
        }
    }
}

/// The lines that hold a part of `bytes`. Behind the text that is the last one.
fn touched<T>(lines: &[T], bytes: &Range<usize>, range: impl Fn(&T) -> Range<usize>) -> Range<usize> {
    let first = lines.partition_point(|line| range(line).end < bytes.start);
    let first = first.min(lines.len().saturating_sub(1));
    let end = lines.partition_point(|line| range(line).start <= bytes.end);
    first..end.max(first + 1).min(lines.len())
}

fn drawn_lines(lines: Vec<SelectionLine>, bytes: &Range<usize>) -> Vec<Part> {
    (lines[touched(&lines, bytes, SelectionLine::range)].iter())
        .map(|line| {
            Part::new(line.range(), bytes, line.top, line.height, |byte| {
                line.x_of(byte)
            })
        })
        .collect()
}

fn edited_lines(layout: &TextViewLayout, bytes: &Range<usize>) -> Vec<Part> {
    let lines = &layout.visual_lines;
    (lines[touched(lines, bytes, |line| line.text_range.clone())].iter())
        .map(|line| {
            let x_of = |byte| line.x + line.width_to_byte(byte);
            let range = line.text_range.clone();
            Part::new(range, bytes, line.y, layout.line_height, x_of)
        })
        .collect()
}

fn union(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
    let (right, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
    Rect::from_xywh(left, top, right - left, bottom - top)
}

/// The end of a line before the part, and the start of one after it, do not
/// count, unless there is nothing else.
fn around(parts: &[Part]) -> Option<Rect> {
    let filled = parts.iter().filter(|part| !part.is_empty);
    let filled = filled.map(|part| part.rect).reduce(union);
    filled.or_else(|| Some(parts.first()?.rect))
}
