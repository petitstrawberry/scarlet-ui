//! Keyboard, IME, and focus editing support for [`TextView`].

use alloc::borrow::Cow;
use alloc::string::{String, ToString};
use core::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::{BORDER_WIDTH, TabMode, TextPosition, TextSelection, TextView, TextViewRenderObject};
use crate::element::ElementRenderObject;
use crate::event::{
    Event, FocusEvent, GesturePhase, KeyCode, KeyEvent, MouseButton, MouseEvent, TouchGesture,
};
use crate::geometry::Point;
use crate::views::editing::{Reach, Revert, difference, word_at, word_end, word_start};

pub(crate) fn text_edit_state(
    view: &TextView,
    object: &TextViewRenderObject,
) -> Option<crate::clipboard::TextEditState> {
    let current = match &view.text {
        super::TextBinding::String(text) => text.get() == object.text_document.as_str().as_ref(),
        super::TextBinding::Document(text) => text.get().same_revision(&object.text_document),
    };
    if !current || view.selection.get() != object.selection {
        return None;
    }
    Some(crate::clipboard::TextEditState {
        document: object.text_document.clone(),
        selection: object.selection,
        composing: !object.preedit.is_empty(),
        custom_copy: view.on_edit_action.is_some() || view.on_copy.is_some(),
        custom_paste: view.on_edit_action.is_some() || view.on_paste.is_some(),
    })
}

pub(crate) fn apply_text_edit(
    view: &TextView,
    object: &mut TextViewRenderObject,
    action: crate::clipboard::TextEditAction,
    text: Option<&str>,
) -> bool {
    use crate::clipboard::TextEditAction;
    if !object.is_focused() || !object.preedit.is_empty() {
        return false;
    }
    if let Some(callback) = &view.on_edit_action {
        callback(action);
        return true;
    }
    match (action, text) {
        (TextEditAction::Cut, Some(_)) => {
            delete_selection(view, object);
        }
        (TextEditAction::Paste, Some(text)) => insert_text(view, object, text),
        (TextEditAction::SelectAll, _) => {
            select_all(object);
            finish_caret_change(view, object);
        }
        (TextEditAction::Copy, _) => return handle_primary_shortcut(view, object, 'c'),
        (TextEditAction::Cut, None) => return handle_primary_shortcut(view, object, 'x'),
        (TextEditAction::Paste, None) => return handle_primary_shortcut(view, object, 'v'),
    }
    true
}

enum CaretMove {
    /// Back or on.
    Sideways(bool, Reach),
    Up,
    Down,
    PageUp,
    PageDown,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
}

/// Handle a keyboard event for a focused text view.
///
/// # Arguments
///
/// * `view` - Source text view containing bindings and callbacks.
/// * `render_object` - Mutable render object holding current document state.
/// * `event` - Keyboard event to process.
///
/// # Returns
///
/// `true` when the event was handled by text editing.
pub(crate) fn handle_text_view_keyboard(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    event: KeyEvent,
) -> bool {
    if !render_object.is_focused() {
        return false;
    }

    match event {
        KeyEvent::Char { c } if !c.is_control() => {
            render_object.clear_preedit();
            let mut text = String::new();
            text.push(c);
            insert_text(view, render_object, &text);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Char(key),
            modifiers,
        } if modifiers.primary() => match Revert::of(key, modifiers) {
            Some(revert) => take_back(view, render_object, revert, key, modifiers),
            None => handle_primary_shortcut(view, render_object, key),
        },
        KeyEvent::Pressed {
            keycode: KeyCode::Backspace,
            modifiers,
        } => {
            render_object.clear_preedit();
            delete_from_caret(view, render_object, true, Reach::of(modifiers));
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Delete,
            modifiers,
        } => {
            render_object.clear_preedit();
            delete_from_caret(view, render_object, false, Reach::of(modifiers));
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Enter,
            ..
        } => {
            render_object.clear_preedit();
            insert_text(view, render_object, "\n");
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Tab,
            ..
        } => {
            render_object.clear_preedit();
            let text = match render_object.tab_mode {
                TabMode::Tab => Cow::Borrowed("\t"),
                TabMode::Spaces(count) => {
                    let mut spaces = String::new();
                    for _ in 0..count {
                        spaces.push(' ');
                    }
                    Cow::Owned(spaces)
                }
            };
            insert_text(view, render_object, &text);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Left,
            modifiers,
        } => {
            let movement = CaretMove::Sideways(true, Reach::of(modifiers));
            move_caret(render_object, movement, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Right,
            modifiers,
        } => {
            let movement = CaretMove::Sideways(false, Reach::of(modifiers));
            move_caret(render_object, movement, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Up,
            modifiers,
        } => {
            let movement = match Reach::of(modifiers) {
                Reach::Line => CaretMove::DocumentStart,
                _ => CaretMove::Up,
            };
            move_caret(render_object, movement, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Down,
            modifiers,
        } => {
            let movement = match Reach::of(modifiers) {
                Reach::Line => CaretMove::DocumentEnd,
                _ => CaretMove::Down,
            };
            move_caret(render_object, movement, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Home,
            modifiers,
        } => {
            let movement = if modifiers.primary() {
                CaretMove::DocumentStart
            } else {
                CaretMove::LineStart
            };
            move_caret(render_object, movement, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::End,
            modifiers,
        } => {
            let movement = if modifiers.primary() {
                CaretMove::DocumentEnd
            } else {
                CaretMove::LineEnd
            };
            move_caret(render_object, movement, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::PageUp,
            modifiers,
        } => {
            move_caret(render_object, CaretMove::PageUp, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::PageDown,
            modifiers,
        } => {
            move_caret(render_object, CaretMove::PageDown, modifiers.shift);
            finish_caret_change(view, render_object);
            true
        }
        _ => false,
    }
}

/// Handle an IME text-input event for a focused text view.
///
/// # Arguments
///
/// * `view` - Source text view containing bindings and callbacks.
/// * `render_object` - Mutable render object holding current document state.
/// * `event` - Text-input event to process.
///
/// # Returns
///
/// `true` when the event was handled by text editing.
pub(crate) fn handle_text_view_text_input(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    event: &Event,
) -> bool {
    if !render_object.is_focused() {
        return false;
    }

    match event {
        Event::TextInputSelection {
            cursor_byte,
            anchor_byte,
        } => {
            let text = render_object.text_document.as_str();
            let boundary = |byte: u32| {
                let mut byte = (byte as usize).min(text.len());
                while !text.is_char_boundary(byte) {
                    byte -= 1;
                }
                byte
            };
            render_object.selection = TextSelection {
                caret: TextPosition::new(boundary(*cursor_byte)),
                anchor: TextPosition::new(boundary(*anchor_byte)),
            };
            drop(text);
            finish_caret_change(view, render_object);
            true
        }
        Event::TextInputCommit { text, .. } => {
            render_object.clear_preedit();
            insert_text(view, render_object, text);
            true
        }
        Event::TextInputPreedit {
            cursor_byte,
            anchor_byte,
            text,
            spans,
            ..
        } => {
            render_object.set_preedit_state(text, *cursor_byte, *anchor_byte, spans);
            ensure_caret_visible(view, render_object);
            true
        }
        Event::TextInputDeleteSurroundingText {
            before_bytes,
            after_bytes,
            ..
        } => {
            render_object.clear_preedit();
            delete_surrounding_text(view, render_object, *before_bytes, *after_bytes);
            true
        }
        Event::TextInputDone { .. } => true,
        _ => false,
    }
}

/// Handle a mouse event for a text view.
///
/// # Arguments
///
/// * `view` - Source text view containing bindings and scroll state.
/// * `render_object` - Mutable render object holding selection and layout state.
/// * `event` - Mouse event to process.
///
/// # Returns
///
/// `true` when the event was handled by text selection or scrolling.
pub(crate) fn handle_text_view_mouse(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    event: &MouseEvent,
) -> bool {
    match *event {
        MouseEvent::Moved { x, y } | MouseEvent::Entered { x, y } if !render_object.dragging => {
            if let Some(callback) = &view.on_hover {
                callback(render_object.hit_at_point(Point::new(x as f32, y as f32)));
            }
        }
        MouseEvent::Exited { .. } => {
            if let Some(callback) = &view.on_hover {
                callback(None);
            }
        }
        _ => {}
    }
    match *event {
        MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count,
        } => {
            if let Some(callback) = &view.on_hover {
                callback(None);
            }
            if render_object.pointer_modifiers.primary()
                && let Some(callback) = &view.on_modified_click
                && let Some(hit) = render_object.hit_at_point(Point::new(x as f32, y as f32))
            {
                render_object.dragging = false;
                callback(hit);
                return true;
            }
            handle_primary_click(view, render_object, x, y, click_count)
        }
        MouseEvent::Moved { x, y } => handle_drag_selection(view, render_object, x, y),
        MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            ..
        } => {
            handle_drag_selection(view, render_object, x, y);
            render_object.dragging = false;
            render_object.drag_pointer = None;
            true
        }
        MouseEvent::ButtonCancelled {
            button: MouseButton::Left,
            ..
        } => {
            render_object.dragging = false;
            render_object.drag_pointer = None;
            true
        }
        MouseEvent::Wheel {
            delta_x, delta_y, ..
        } => scroll_view(view, render_object, delta_x, delta_y),
        MouseEvent::Entered { .. }
        | MouseEvent::Exited { .. }
        | MouseEvent::RelativeMotion { .. } => false,
        MouseEvent::ButtonPressed { .. }
        | MouseEvent::ButtonReleased { .. }
        | MouseEvent::ButtonCancelled { .. } => false,
    }
}

/// Place the caret, or select the word, after a resolved direct-touch gesture.
pub(crate) fn handle_text_view_touch(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    x: i32,
    y: i32,
    select_word: bool,
) -> bool {
    let handled = handle_primary_click(view, render_object, x, y, if select_word { 2 } else { 1 });
    render_object.dragging = false;
    handled
}

/// Handle focus changes for a text view.
///
/// # Arguments
///
/// * `render_object` - Mutable render object to update.
/// * `event` - Focus event to process.
///
/// # Returns
///
/// Always returns `true` for focus events.
pub(crate) fn handle_text_view_focus(
    render_object: &mut TextViewRenderObject,
    event: FocusEvent,
) -> bool {
    match event {
        FocusEvent::Gained => render_object.set_focused(true),
        FocusEvent::Lost => render_object.set_focused(false),
    }
    true
}

fn handle_primary_shortcut(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    key: char,
) -> bool {
    if let Some(callback) = &view.on_edit_action {
        use crate::clipboard::TextEditAction;
        let action = match key.to_ascii_lowercase() {
            'c' => Some(TextEditAction::Copy),
            'x' => Some(TextEditAction::Cut),
            'v' => Some(TextEditAction::Paste),
            'a' => Some(TextEditAction::SelectAll),
            _ => None,
        };
        if let Some(action) = action {
            if render_object.preedit.is_empty() {
                callback(action);
            }
            return true;
        }
    }
    match key {
        'a' | 'A' => {
            select_all(render_object);
            view.selection_state().set(render_object.selection);
            render_object.publish_caret_rect();
            true
        }
        'c' | 'C' => {
            copy_selection(view, render_object);
            true
        }
        'v' | 'V' => {
            if let Some(callback) = view.on_paste.as_ref()
                && let Some(text) = callback()
            {
                render_object.clear_preedit();
                insert_text(view, render_object, &text);
            }
            true
        }
        'x' | 'X' => {
            if view.on_copy.is_some() && copy_selection(view, render_object) {
                render_object.clear_preedit();
                delete_selection(view, render_object);
            }
            true
        }
        _ => false,
    }
}

fn handle_primary_click(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    x: i32,
    y: i32,
    click_count: u8,
) -> bool {
    render_object.set_focused(true);
    render_object.drag_pointer = None;
    let Some(position) = hit_test_mouse(render_object, x, y) else {
        render_object.dragging = false;
        return false;
    };

    render_object.clear_preedit();
    match click_count {
        0 | 1 => {
            render_object.selection = TextSelection {
                anchor: position,
                caret: position,
            };
            render_object.dragging = true;
            render_object.drag_pointer = Some(Point::new(x as f32, y as f32));
        }
        2 => {
            render_object.selection = word_selection(render_object, position.byte);
            render_object.dragging = false;
        }
        _ => {
            render_object.selection = line_selection(render_object, position.byte);
            render_object.dragging = false;
        }
    }
    update_desired_x(render_object);
    view.selection_state().set(render_object.selection);
    render_object.publish_caret_rect();
    true
}

fn handle_drag_selection(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    x: i32,
    y: i32,
) -> bool {
    if !render_object.dragging {
        return false;
    }
    render_object.drag_pointer = Some(Point::new(x as f32, y as f32));
    let layout = &render_object.layout;
    // Capture already delivers the original drag outside the widget. Clamp
    // only its text hit, retaining the real pointer for edge scrolling.
    let point = Point::new(
        (x as f32).clamp(
            layout.text_origin_x,
            (render_object.size.width - render_object.padding).max(layout.text_origin_x),
        ),
        (y as f32).clamp(
            render_object.padding,
            (render_object.visible_bottom() - render_object.padding - 0.01)
                .max(render_object.padding),
        ),
    );
    if let Some(position) = layout.hit_test_clamped(point) {
        render_object.selection.caret = render_object.text_document.clamp_position(position);
        update_desired_x(render_object);
        if view.selection_state().get() != render_object.selection {
            view.selection_state().set(render_object.selection);
        }
        render_object.publish_caret_rect();
    }
    true
}

pub(crate) fn advance_text_selection_drag(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    elapsed: core::time::Duration,
) -> bool {
    if !render_object.selection_drag_needs_animation() {
        return false;
    }
    let speed = render_object.selection_drag_velocity();
    let seconds = elapsed.as_secs_f32().min(0.05);
    let before = render_object.scroll;
    set_scroll(
        view,
        render_object,
        super::TextViewScroll {
            x: before.x + speed.x * seconds,
            y: before.y + speed.y * seconds,
        },
    );
    if before == render_object.scroll {
        return false;
    }
    if let Some(point) = render_object.drag_pointer {
        handle_drag_selection(view, render_object, point.x as i32, point.y as i32);
    }
    true
}

/// Apply direct-touch motion through the same cached scroll path as the wheel.
pub(crate) fn handle_text_view_scroll_gesture(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    gesture: &TouchGesture,
) -> bool {
    let (phase, delta_x, delta_y) = match *gesture {
        TouchGesture::Scroll {
            phase,
            delta_x,
            delta_y,
            ..
        }
        | TouchGesture::ScrollMomentum {
            phase,
            delta_x,
            delta_y,
            ..
        } => (phase, delta_x, delta_y),
        _ => return false,
    };
    if matches!(phase, GesturePhase::Ended | GesturePhase::Cancelled) {
        return false;
    }
    // The dispatcher starts momentum with zero delta before sending movement.
    // Acknowledge that handshake, but let clamped movement bubble at an edge.
    let momentum_start = matches!(
        gesture,
        TouchGesture::ScrollMomentum {
            phase: GesturePhase::Started,
            ..
        }
    ) && render_object.accepts_touch_scroll();
    scroll_view(view, render_object, delta_x, delta_y) || momentum_start
}

fn scroll_view(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    delta_x: i32,
    delta_y: i32,
) -> bool {
    let previous = render_object.scroll;
    let requested = super::TextViewScroll {
        x: render_object.scroll.x - delta_x as f32,
        y: render_object.scroll.y - delta_y as f32,
    };
    set_scroll(view, render_object, requested);
    render_object.scroll != previous
}

fn finish_caret_change(view: &TextView, render_object: &mut TextViewRenderObject) {
    ensure_caret_visible(view, render_object);
    view.selection_state().set(render_object.selection);
    render_object.publish_caret_rect();
}

pub(super) fn ensure_caret_visible(view: &TextView, render_object: &mut TextViewRenderObject) {
    let mut caret = render_object.cursor_rect();
    if !render_object.preedit.is_empty() {
        let prefix =
            super::preedit_prefix(&render_object.preedit, render_object.preedit_cursor_byte);
        caret.origin.x += render_object.layout.measure_text(prefix).0 as f32;
    }
    let clip_left = BORDER_WIDTH;
    let clip_top = BORDER_WIDTH;
    let clip_right = (render_object.size.width - BORDER_WIDTH).max(clip_left);
    let clip_bottom = (render_object.visible_bottom() - BORDER_WIDTH).max(clip_top);
    let reveal_left = render_object
        .layout
        .text_origin_x
        .clamp(clip_left, clip_right);
    let reveal_top = render_object.padding.clamp(clip_top, clip_bottom);
    let reveal_right =
        (render_object.size.width - render_object.padding).clamp(reveal_left, clip_right);
    let reveal_bottom =
        (render_object.visible_bottom() - render_object.padding).clamp(reveal_top, clip_bottom);
    let mut requested = render_object.scroll;

    if caret.origin.x < reveal_left {
        requested.x -= reveal_left - caret.origin.x;
    } else if caret.origin.x + caret.size.width > reveal_right {
        requested.x += caret.origin.x + caret.size.width - reveal_right;
    }

    if caret.origin.y < reveal_top {
        requested.y -= reveal_top - caret.origin.y;
    } else if caret.origin.y + caret.size.height > reveal_bottom {
        requested.y += caret.origin.y + caret.size.height - reveal_bottom;
    }

    set_scroll(view, render_object, requested);
}

fn set_scroll(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    requested: super::TextViewScroll,
) {
    let clamped = render_object.layout.clamp_scroll(requested);
    render_object.requested_scroll = clamped;
    if clamped == render_object.scroll {
        return;
    }
    render_object.scroll = render_object.layout.set_scroll(clamped);
    if let Some(scroll) = view.scroll.as_ref() {
        scroll.set(clamped);
    }
    render_object.publish_caret_rect();
}

/// The position nearest to a click, which may be beside or below the text.
fn hit_test_mouse(render_object: &TextViewRenderObject, x: i32, y: i32) -> Option<TextPosition> {
    let point = Point::new(x as f32, y as f32);
    render_object
        .layout
        .hit_test_clamped(point)
        .map(|position| render_object.text_document.clamp_position(position))
}

fn word_selection(render_object: &TextViewRenderObject, byte: usize) -> TextSelection {
    let text = render_object.text_document.as_str();
    if text.is_empty() {
        return TextSelection::collapsed(0);
    }

    let word = word_at(&text, clamp_byte_boundary(&text, byte.min(text.len())));
    TextSelection {
        anchor: TextPosition::new(word.start),
        caret: TextPosition::new(word.end),
    }
}

fn line_selection(render_object: &TextViewRenderObject, byte: usize) -> TextSelection {
    let logical_line = render_object.layout.line_index_at_byte(byte);
    let Some(range) = render_object.text_document.line_range(logical_line) else {
        return TextSelection::collapsed(byte);
    };
    TextSelection {
        anchor: TextPosition::new(range.start),
        caret: TextPosition::new(line_end_without_newline(
            &render_object.text_document.as_str(),
            range,
        )),
    }
}

fn insert_text(view: &TextView, render_object: &mut TextViewRenderObject, text: &str) {
    let range = render_object
        .selection
        .normalized_range()
        .unwrap_or(render_object.selection.caret.byte..render_object.selection.caret.byte);
    apply_replace(view, render_object, range, text);
}

fn delete_selection(view: &TextView, render_object: &mut TextViewRenderObject) -> bool {
    let Some(range) = render_object.selection.normalized_range() else {
        return false;
    };
    apply_replace(view, render_object, range, "");
    true
}

fn delete_from_caret(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    back: bool,
    reach: Reach,
) {
    if delete_selection(view, render_object) {
        return;
    }
    let text = render_object.text_document.as_str();
    let caret = render_object.selection.caret.byte.min(text.len());
    let mut end = boundary(render_object, &text, caret, back, reach);
    if end == caret {
        // At the end of a line, the line break is next.
        end = boundary(render_object, &text, caret, back, Reach::Character);
    }
    drop(text);
    if end != caret {
        apply_replace(view, render_object, caret.min(end)..caret.max(end), "");
    }
}

/// Where a key goes to from a boundary in the text.
fn boundary(
    render_object: &TextViewRenderObject,
    text: &str,
    byte: usize,
    back: bool,
    reach: Reach,
) -> usize {
    match (reach, back) {
        (Reach::Character, true) => previous_grapheme_boundary(text, byte).unwrap_or(0),
        (Reach::Character, false) => next_grapheme_boundary(text, byte).unwrap_or(text.len()),
        (Reach::Word, true) => word_start(text, byte),
        (Reach::Word, false) => word_end(text, byte),
        (Reach::Line, _) => line_boundary(render_object, byte, back),
    }
}

/// Take the last edit back, or make it again.
fn take_back(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    revert: Revert,
    key: char,
    modifiers: crate::event::KeyModifiers,
) -> bool {
    // An application that has a shortcut for this has a history of its own.
    if !view.takes_edits_back()
        || crate::event::shortcut_is_registered(KeyCode::Char(key), modifiers, true)
    {
        return false;
    }
    let object = &mut *render_object;
    let Some((document, selection)) =
        (object.history).revert(revert, &object.text_document, object.selection)
    else {
        return false;
    };
    object.clear_preedit();
    let delta = difference(&object.text_document, &document);
    finish_edit(view, object, document, selection, &delta);
    true
}

fn delete_surrounding_text(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    before_bytes: u32,
    after_bytes: u32,
) -> bool {
    let text = render_object.text_document.as_str();
    let caret = render_object.selection.caret.byte.min(text.len());
    let start = clamp_byte_boundary(&text, caret.saturating_sub(before_bytes as usize));
    let end = clamp_byte_boundary(&text, caret.saturating_add(after_bytes as usize));
    if start == end {
        return false;
    }
    apply_replace(view, render_object, start..end, "");
    true
}

fn apply_replace(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    range: Range<usize>,
    text: &str,
) {
    let (new_document, delta) = render_object.text_document.replace(range.clone(), text);
    let caret = delta.replaced_range.start + text.len();
    if view.takes_edits_back() {
        let object = &mut *render_object;
        (object.history).record(&object.text_document, object.selection, &delta);
    }
    finish_edit(
        view,
        render_object,
        new_document,
        TextSelection::collapsed(caret),
        &delta,
    );
}

fn finish_edit(
    view: &TextView,
    render_object: &mut TextViewRenderObject,
    new_document: super::TextDocument,
    selection: TextSelection,
    delta: &super::EditDelta,
) {
    render_object.text_document = new_document.clone();
    render_object.inlay_hints.clear();
    render_object.selection = selection;
    render_object.desired_x = None;
    render_object.compute_layout();
    ensure_caret_visible(view, render_object);

    if let Some(text_state) = view.text_state() {
        text_state.set(new_document.as_str().into_owned());
    }
    if let Some(document_state) = view.document_state() {
        document_state.set(new_document);
    }
    view.selection_state().set(render_object.selection);
    if let Some(callback) = view.on_text_change.as_ref() {
        callback(delta);
    }
}

fn move_caret(
    render_object: &mut TextViewRenderObject,
    movement: CaretMove,
    extend_selection: bool,
) {
    let text = render_object.text_document.as_str();
    let current = render_object.selection.caret.byte.min(text.len());
    let next = match movement {
        CaretMove::Sideways(back, reach) => boundary(render_object, &text, current, back, reach),
        CaretMove::Up => vertical_position(render_object, -1),
        CaretMove::Down => vertical_position(render_object, 1),
        CaretMove::PageUp => page_position(render_object, -1),
        CaretMove::PageDown => page_position(render_object, 1),
        CaretMove::LineStart => line_boundary(render_object, current, true),
        CaretMove::LineEnd => line_boundary(render_object, current, false),
        CaretMove::DocumentStart => 0,
        CaretMove::DocumentEnd => text.len(),
    };
    set_caret(render_object, next, extend_selection);
    if matches!(movement, CaretMove::Sideways(..)) {
        update_desired_x(render_object);
    }
}

fn select_all(render_object: &mut TextViewRenderObject) {
    render_object.selection = TextSelection {
        anchor: TextPosition::new(0),
        caret: TextPosition::new(render_object.text_document.len()),
    };
    render_object.desired_x = None;
}

fn copy_selection(view: &TextView, render_object: &TextViewRenderObject) -> bool {
    let Some(callback) = view.on_copy.as_ref() else {
        return false;
    };
    let Some(range) = render_object.selection.normalized_range() else {
        return false;
    };
    let text = render_object.text_document.as_str();
    callback(Cow::Owned(text[range].to_string()));
    true
}

fn set_caret(render_object: &mut TextViewRenderObject, byte: usize, extend_selection: bool) {
    let position = render_object
        .text_document
        .clamp_position(TextPosition::new(byte));
    if extend_selection {
        render_object.selection.caret = position;
    } else {
        render_object.selection = TextSelection {
            anchor: position,
            caret: position,
        };
    }
}

fn vertical_position(render_object: &mut TextViewRenderObject, delta_lines: isize) -> usize {
    let current_byte = render_object.selection.caret.byte;
    let current_index = visual_line_index(render_object, current_byte);
    let target_index = current_index
        .saturating_add_signed(delta_lines)
        .min(render_object.layout.visual_lines.len().saturating_sub(1));
    byte_at_visual_line_x(render_object, target_index)
}

fn page_position(render_object: &mut TextViewRenderObject, direction: isize) -> usize {
    let visible_count =
        (libm::ceilf(render_object.layout.viewport_height / render_object.layout.line_height)
            .max(1.0)) as isize;
    vertical_position(render_object, direction.saturating_mul(visible_count))
}

fn byte_at_visual_line_x(render_object: &mut TextViewRenderObject, target_index: usize) -> usize {
    let current_rect = render_object.cursor_rect();
    let desired_x = render_object.desired_x.unwrap_or(current_rect.origin.x);
    render_object.desired_x = Some(desired_x);
    let x = desired_x.max(render_object.layout.text_origin_x);
    render_object
        .layout
        .byte_at_line_x(target_index, x)
        .unwrap_or_else(|| {
            render_object
                .layout
                .visual_lines
                .get(target_index)
                .map(|line| line.text_range.end)
                .unwrap_or(render_object.selection.caret.byte)
        })
}

fn line_boundary(
    render_object: &TextViewRenderObject,
    current_byte: usize,
    line_start: bool,
) -> usize {
    let logical_line = render_object.layout.line_index_at_byte(current_byte);
    let Some(range) = render_object.text_document.line_range(logical_line) else {
        return current_byte;
    };
    if line_start {
        range.start
    } else {
        line_end_without_newline(&render_object.text_document.as_str(), range)
    }
}

fn visual_line_index(render_object: &TextViewRenderObject, byte: usize) -> usize {
    render_object
        .layout
        .visual_lines
        .partition_point(|line| line.text_range.end < byte)
        .min(render_object.layout.visual_lines.len().saturating_sub(1))
}

fn update_desired_x(render_object: &mut TextViewRenderObject) {
    render_object.desired_x = Some(render_object.cursor_rect().origin.x);
}

fn previous_grapheme_boundary(text: &str, byte: usize) -> Option<usize> {
    let byte = clamp_byte_boundary(text, byte);
    text[..byte]
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .next_back()
}

fn next_grapheme_boundary(text: &str, byte: usize) -> Option<usize> {
    let byte = clamp_byte_boundary(text, byte);
    text[byte..]
        .grapheme_indices(true)
        .map(|(offset, grapheme)| byte + offset + grapheme.len())
        .next()
}

fn line_end_without_newline(text: &str, range: Range<usize>) -> usize {
    let line = &text[range.clone()];
    if line.ends_with("\r\n") {
        range.end.saturating_sub(2)
    } else if line.ends_with('\n') {
        range.end.saturating_sub(1)
    } else {
        range.end
    }
}

fn clamp_byte_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}
